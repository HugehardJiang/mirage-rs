use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use bytes::Bytes;
use clap::{Parser, Subcommand};
use http_body_util::{BodyExt, Full};
use hyper::{
    body::Incoming, header::CONTENT_TYPE, service::service_fn, Method, Request, Response,
    StatusCode,
};
use hyper_util::{rt::TokioExecutor, rt::TokioIo, server::conn::auto};
use mirage_core::{
    config::{ClientConfig, ServerConfig},
    uri::parse_sip002_uri,
};
use rand::RngCore;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    convert::Infallible,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::{fs, net::TcpListener};

#[derive(Debug, Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    GenKey,
    GenPath,
    ParseUri {
        uri: String,
    },
    Check {
        #[arg(short, long)]
        config: String,
    },
    Init {
        #[arg(long, default_value = "./mirage-data")]
        dir: PathBuf,
        #[arg(long, default_value = "example.com")]
        server: String,
        #[arg(long, default_value = "www.example.com")]
        server_name: String,
        #[arg(long, default_value_t = 443)]
        port: u16,
    },
    Webui {
        #[arg(long, default_value = "127.0.0.1:9080")]
        listen: SocketAddr,
        #[arg(long)]
        config_dir: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct GenerateRequest {
    mode: String,
    server: String,
    port: u16,
    server_name: String,
    path: String,
    client_id: String,
    auth_key_base64: String,
    tls_cert: String,
    tls_key: String,
    fallback_title: String,
    fallback_body: String,
}

#[derive(Debug, Serialize)]
struct GenerateResponse {
    client_toml: String,
    server_toml: String,
}

#[derive(Debug, Serialize)]
struct WebUiStateResponse {
    config_dir: String,
    client_path: String,
    server_path: String,
    cert_dir: String,
    form: GenerateRequest,
    client_toml: String,
    server_toml: String,
}

#[derive(Debug, Deserialize)]
struct SaveTlsRequest {
    cert_pem: String,
    key_pem: String,
    cert_path: Option<String>,
    key_path: Option<String>,
}

#[derive(Debug, Serialize)]
struct SaveTlsResponse {
    cert_path: String,
    key_path: String,
}

#[derive(Clone)]
struct WebUiPaths {
    config_dir: PathBuf,
    client_path: PathBuf,
    server_path: PathBuf,
    cert_dir: PathBuf,
}

type BoxBody = http_body_util::combinators::BoxBody<Bytes, Infallible>;

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::GenKey => println!("{}", gen_key()),
        Command::GenPath => println!("{}", gen_path()),
        Command::ParseUri { uri } => {
            let parsed = parse_sip002_uri(&uri)?;
            println!("{}", parsed.into_client_config().to_toml_string()?);
        }
        Command::Check { config } => {
            let cfg = ClientConfig::from_file(config)?;
            println!(
                "ok: {}:{} via {}",
                cfg.remote.server, cfg.remote.port, cfg.remote.transport
            );
        }
        Command::Init {
            dir,
            server,
            server_name,
            port,
        } => init_workspace(&dir, &server, &server_name, port).await?,
        Command::Webui { listen, config_dir } => {
            run_webui(listen, resolve_webui_paths(config_dir)?).await?
        }
    }
    Ok(())
}

fn gen_key() -> String {
    let mut key = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut key);
    STANDARD.encode(key)
}

fn gen_path() -> String {
    let mut random = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut random);
    format!("/._m/{}", hex::encode(random))
}

fn default_config_dir() -> Result<PathBuf> {
    let home = std::env::var_os("HOME").ok_or_else(|| anyhow!("HOME is not set"))?;
    Ok(PathBuf::from(home).join(".config").join("mirage-rs"))
}

fn resolve_webui_paths(config_dir: Option<PathBuf>) -> Result<WebUiPaths> {
    let config_dir = config_dir.unwrap_or(default_config_dir()?);
    Ok(WebUiPaths {
        client_path: config_dir.join("client.toml"),
        server_path: config_dir.join("server.toml"),
        cert_dir: config_dir.join("certs"),
        config_dir,
    })
}

async fn init_workspace(dir: &Path, server: &str, server_name: &str, port: u16) -> Result<()> {
    fs::create_dir_all(dir).await?;
    fs::create_dir_all(dir.join("certs")).await?;
    let key = gen_key();
    let path = gen_path();

    let client_path = dir.join("client.toml");
    let server_path = dir.join("server.toml");

    if fs::try_exists(&client_path).await? && fs::try_exists(&server_path).await? {
        println!("config already exists, keeping current files");
        println!("client  -> {}", client_path.display());
        println!("server  -> {}", server_path.display());
        return Ok(());
    }

    let mut client = ClientConfig::example();
    client.remote.server = server.into();
    client.remote.port = port;
    client.remote.server_name = server_name.into();
    client.remote.path = path.clone();
    client.auth.auth_key_base64 = key.clone();

    let mut server_cfg = ServerConfig::example();
    server_cfg.mirage.path = path;
    server_cfg.auth.auth_key_base64 = key;
    server_cfg.tls.cert = dir.join("certs/server.crt").display().to_string();
    server_cfg.tls.key = dir.join("certs/server.key").display().to_string();

    if !fs::try_exists(&client_path).await? {
        client.write_to_file(&client_path)?;
    }
    if !fs::try_exists(&server_path).await? {
        server_cfg.write_to_file(&server_path)?;
    }

    let readme = dir.join("NEXT_STEPS.txt");
    fs::write(
        &readme,
        format!(
            "Mirage init complete.\n\nClient config: {}\nServer config: {}\n\nRecommended next step:\n  mirage-cli webui --config-dir {}\n",
            client_path.display(),
            server_path.display(),
            dir.display()
        ),
    )
    .await?;

    println!("initialized {}", dir.display());
    println!("client  -> {}", client_path.display());
    println!("server  -> {}", server_path.display());
    println!("notes   -> {}", readme.display());
    Ok(())
}

async fn run_webui(listen: SocketAddr, paths: WebUiPaths) -> Result<()> {
    fs::create_dir_all(&paths.config_dir).await?;
    fs::create_dir_all(&paths.cert_dir).await?;
    let state = Arc::new(paths);
    let listener = TcpListener::bind(listen).await?;
    println!("Mirage WebUI listening on http://{listen}");
    println!("Managing config dir: {}", state.config_dir.display());
    loop {
        let (stream, _) = listener.accept().await?;
        let state = state.clone();
        tokio::spawn(async move {
            let service = service_fn(move |req| route(req, state.clone()));
            let io = TokioIo::new(stream);
            if let Err(err) = auto::Builder::new(TokioExecutor::new())
                .serve_connection(io, service)
                .await
            {
                eprintln!("webui connection ended: {err}");
            }
        });
    }
}

async fn route(
    req: Request<Incoming>,
    paths: Arc<WebUiPaths>,
) -> std::result::Result<Response<BoxBody>, Infallible> {
    let response = match (req.method(), req.uri().path()) {
        (&Method::GET, "/") => html_response(INDEX_HTML),
        (&Method::GET, "/api/state") => match load_webui_state(&paths).await {
            Ok(state) => json_response(serde_json::to_value(state).unwrap_or_default()),
            Err(err) => error_response(StatusCode::BAD_REQUEST, &err.to_string()),
        },
        (&Method::GET, "/api/gen-key") => json_response(serde_json::json!({ "key": gen_key() })),
        (&Method::GET, "/api/gen-path") => json_response(serde_json::json!({ "path": gen_path() })),
        (&Method::POST, "/api/generate") => match parse_json::<GenerateRequest>(req).await {
            Ok(input) => match render_configs(&input) {
                Ok(resp) => json_response(serde_json::to_value(resp).unwrap_or_default()),
                Err(err) => error_response(StatusCode::BAD_REQUEST, &err.to_string()),
            },
            Err(err) => error_response(StatusCode::BAD_REQUEST, &err.to_string()),
        },
        (&Method::POST, "/api/save-configs") => match parse_json::<GenerateRequest>(req).await {
            Ok(input) => match save_configs(&paths, &input).await {
                Ok(resp) => json_response(serde_json::to_value(resp).unwrap_or_default()),
                Err(err) => error_response(StatusCode::BAD_REQUEST, &err.to_string()),
            },
            Err(err) => error_response(StatusCode::BAD_REQUEST, &err.to_string()),
        },
        (&Method::POST, "/api/tls/save") => match parse_json::<SaveTlsRequest>(req).await {
            Ok(input) => match save_tls_material(&paths, input).await {
                Ok(resp) => json_response(serde_json::to_value(resp).unwrap_or_default()),
                Err(err) => error_response(StatusCode::BAD_REQUEST, &err.to_string()),
            },
            Err(err) => error_response(StatusCode::BAD_REQUEST, &err.to_string()),
        },
        _ => error_response(StatusCode::NOT_FOUND, "not found"),
    };
    Ok(response)
}

async fn parse_json<T: DeserializeOwned>(req: Request<Incoming>) -> Result<T> {
    let bytes = req
        .into_body()
        .collect()
        .await
        .context("read body failed")?
        .to_bytes();
    serde_json::from_slice(&bytes).context("invalid json payload")
}

fn render_configs(input: &GenerateRequest) -> Result<GenerateResponse> {
    let (client, server) = build_configs(input);
    Ok(GenerateResponse {
        client_toml: client.to_toml_string()?,
        server_toml: server.to_toml_string()?,
    })
}

fn build_configs(input: &GenerateRequest) -> (ClientConfig, ServerConfig) {
    let mut client = ClientConfig::example();
    client.remote.server = input.server.clone();
    client.remote.port = input.port;
    client.remote.server_name = input.server_name.clone();
    client.remote.path = input.path.clone();
    client.auth.client_id = input.client_id.clone();
    client.auth.auth_key_base64 = input.auth_key_base64.clone();
    client.remote.transport = "h2".into();
    client.remote.fallback = vec!["ws".into()];

    let mut server = ServerConfig::example();
    server.listen.addr = if input.mode == "server-local" {
        "127.0.0.1:443".into()
    } else {
        "0.0.0.0:443".into()
    };
    server.tls.cert = input.tls_cert.clone();
    server.tls.key = input.tls_key.clone();
    server.mirage.path = input.path.clone();
    server.auth.auth_key_base64 = input.auth_key_base64.clone();
    server.fallback.static_title = input.fallback_title.clone();
    server.fallback.static_body = input.fallback_body.clone();

    (client, server)
}

async fn save_configs(paths: &WebUiPaths, input: &GenerateRequest) -> Result<GenerateResponse> {
    fs::create_dir_all(&paths.config_dir).await?;
    let (client, server) = build_configs(input);
    client.write_to_file(&paths.client_path)?;
    server.write_to_file(&paths.server_path)?;
    render_configs(input)
}

async fn save_tls_material(paths: &WebUiPaths, input: SaveTlsRequest) -> Result<SaveTlsResponse> {
    if input.cert_pem.trim().is_empty() || input.key_pem.trim().is_empty() {
        return Err(anyhow!("certificate PEM and key PEM are required"));
    }
    fs::create_dir_all(&paths.cert_dir).await?;
    let cert_path = input
        .cert_path
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.cert_dir.join("server.crt"));
    let key_path = input
        .key_path
        .map(PathBuf::from)
        .unwrap_or_else(|| paths.cert_dir.join("server.key"));

    if let Some(parent) = cert_path.parent() {
        fs::create_dir_all(parent).await?;
    }
    if let Some(parent) = key_path.parent() {
        fs::create_dir_all(parent).await?;
    }
    fs::write(&cert_path, input.cert_pem).await?;
    fs::write(&key_path, input.key_pem).await?;

    Ok(SaveTlsResponse {
        cert_path: cert_path.display().to_string(),
        key_path: key_path.display().to_string(),
    })
}

async fn load_webui_state(paths: &WebUiPaths) -> Result<WebUiStateResponse> {
    let client = if fs::try_exists(&paths.client_path).await? {
        ClientConfig::from_file(&paths.client_path)?
    } else {
        ClientConfig::example()
    };
    let server = if fs::try_exists(&paths.server_path).await? {
        ServerConfig::from_file(&paths.server_path)?
    } else {
        let mut cfg = ServerConfig::example();
        cfg.tls.cert = paths.cert_dir.join("server.crt").display().to_string();
        cfg.tls.key = paths.cert_dir.join("server.key").display().to_string();
        cfg
    };

    Ok(WebUiStateResponse {
        config_dir: paths.config_dir.display().to_string(),
        client_path: paths.client_path.display().to_string(),
        server_path: paths.server_path.display().to_string(),
        cert_dir: paths.cert_dir.display().to_string(),
        form: GenerateRequest {
            mode: if server.listen.addr.starts_with("127.0.0.1") {
                "server-local".into()
            } else {
                "server-public".into()
            },
            server: client.remote.server.clone(),
            port: client.remote.port,
            server_name: client.remote.server_name.clone(),
            path: client.remote.path.clone(),
            client_id: client.auth.client_id.clone(),
            auth_key_base64: client.auth.auth_key_base64.clone(),
            tls_cert: server.tls.cert.clone(),
            tls_key: server.tls.key.clone(),
            fallback_title: server.fallback.static_title.clone(),
            fallback_body: server.fallback.static_body.clone(),
        },
        client_toml: client.to_toml_string()?,
        server_toml: server.to_toml_string()?,
    })
}

fn html_response(html: &'static str) -> Response<BoxBody> {
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "text/html; charset=utf-8")
        .body(Full::new(Bytes::from_static(html.as_bytes())).boxed())
        .expect("response")
}

fn json_response(value: serde_json::Value) -> Response<BoxBody> {
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(value.to_string())).boxed())
        .expect("response")
}

fn error_response(status: StatusCode, message: &str) -> Response<BoxBody> {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json")
        .body(
            Full::new(Bytes::from(
                serde_json::json!({ "error": message }).to_string(),
            ))
            .boxed(),
        )
        .expect("response")
}

const INDEX_HTML: &str = r#"<!doctype html>
<html lang="zh-CN">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <title>Mirage WebUI</title>
  <style>
    :root {
      --bg: #f5efe4;
      --panel: rgba(255,255,255,.9);
      --ink: #1f2a2e;
      --muted: #59666d;
      --line: rgba(31,42,46,.12);
      --accent: #0d8a72;
      --accent-2: #f0a33a;
      --accent-3: #ddeae4;
      --shadow: 0 18px 48px rgba(0,0,0,.12);
      --mono: "SFMono-Regular", "Menlo", monospace;
      --sans: "Avenir Next", "PingFang SC", "Noto Sans SC", sans-serif;
    }
    * { box-sizing: border-box; }
    body {
      margin: 0;
      font-family: var(--sans);
      color: var(--ink);
      background:
        radial-gradient(circle at top left, rgba(13,138,114,.22), transparent 32%),
        radial-gradient(circle at top right, rgba(240,163,58,.18), transparent 28%),
        linear-gradient(160deg, #f7f1e8, #efe2cc 54%, #f4efe8);
    }
    .wrap { width: min(1220px, calc(100% - 32px)); margin: 28px auto 56px; }
    .hero, .panel {
      background: var(--panel);
      border: 1px solid var(--line);
      border-radius: 24px;
      box-shadow: var(--shadow);
      backdrop-filter: blur(10px);
    }
    .hero { padding: 28px; }
    .panel { padding: 22px; }
    h1 {
      margin: 0 0 10px;
      font-size: clamp(34px, 6vw, 56px);
      line-height: .95;
      letter-spacing: -.04em;
    }
    h2 { margin: 0 0 14px; font-size: 20px; }
    .lead, .tips { color: var(--muted); }
    .tag, .pill {
      display: inline-block;
      padding: 5px 10px;
      border-radius: 999px;
      font-size: 12px;
    }
    .tag { background: rgba(13,138,114,.1); color: var(--accent); margin-bottom: 10px; }
    .pill { background: var(--accent-3); color: var(--ink); margin: 4px 8px 0 0; }
    .stack { display: grid; gap: 18px; margin-top: 18px; }
    .grid { display: grid; grid-template-columns: 1.05fr .95fr; gap: 18px; }
    .form-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 12px; }
    .full { grid-column: 1 / -1; }
    label { display: block; font-size: 13px; color: var(--muted); margin-bottom: 6px; }
    input, select, textarea, button { font: inherit; }
    input, select, textarea {
      width: 100%;
      border: 1px solid var(--line);
      border-radius: 14px;
      padding: 12px 14px;
      background: rgba(255,255,255,.95);
      color: var(--ink);
    }
    textarea {
      min-height: 220px;
      resize: vertical;
      font-family: var(--mono);
      font-size: 13px;
      line-height: 1.45;
    }
    .small textarea { min-height: 150px; }
    .actions { display: flex; gap: 10px; flex-wrap: wrap; margin-top: 14px; }
    button {
      border: 0;
      border-radius: 999px;
      padding: 12px 18px;
      cursor: pointer;
      transition: transform .14s ease, opacity .14s ease;
    }
    button:hover { transform: translateY(-1px); }
    .primary { background: var(--accent); color: white; }
    .secondary { background: #edf4f0; color: var(--ink); }
    .accent { background: var(--accent-2); color: #33230f; }
    .muted { background: #e8ecee; color: var(--ink); }
    .meta { display: grid; gap: 8px; font-size: 13px; color: var(--muted); }
    .status {
      margin-top: 12px;
      padding: 12px 14px;
      border-radius: 14px;
      background: rgba(13,138,114,.08);
      color: var(--ink);
      font-size: 14px;
      min-height: 44px;
    }
    @media (max-width: 980px) {
      .grid { grid-template-columns: 1fr; }
      .form-grid { grid-template-columns: 1fr; }
    }
  </style>
</head>
<body>
  <div class="wrap">
    <section class="hero">
      <div class="tag">Install first, configure visually</div>
      <h1>Mirage WebUI</h1>
      <p class="lead">这版管理台面向“先安装基础文件，再通过本地页面完成配置”。你可以在这里生成和保存客户端/服务端配置、写入 TLS 证书 PEM、设置证书路径，再把结果直接落到服务器配置目录。</p>
      <div id="meta" class="meta"></div>
    </section>

    <section class="stack">
      <div class="grid">
        <div class="panel">
          <h2>配置表单</h2>
          <div class="form-grid">
            <div>
              <label for="mode">服务监听模式</label>
              <select id="mode">
                <option value="server-public">公网服务器</option>
                <option value="server-local">本机调试</option>
              </select>
            </div>
            <div>
              <label for="server">远端服务器域名</label>
              <input id="server" value="example.com">
            </div>
            <div>
              <label for="port">端口</label>
              <input id="port" type="number" value="443">
            </div>
            <div>
              <label for="server_name">TLS SNI / server_name</label>
              <input id="server_name" value="www.example.com">
            </div>
            <div class="full">
              <label for="path">Secret path</label>
              <input id="path" value="/._m/OPAQUE">
            </div>
            <div>
              <label for="client_id">Client ID</label>
              <input id="client_id" value="client-001">
            </div>
            <div>
              <label for="auth_key_base64">Auth key (base64)</label>
              <input id="auth_key_base64" value="">
            </div>
            <div>
              <label for="tls_cert">TLS cert path</label>
              <input id="tls_cert" value="">
            </div>
            <div>
              <label for="tls_key">TLS key path</label>
              <input id="tls_key" value="">
            </div>
            <div>
              <label for="fallback_title">Fallback title</label>
              <input id="fallback_title" value="Welcome">
            </div>
            <div>
              <label for="fallback_body">Fallback body</label>
              <input id="fallback_body" value="OK">
            </div>
          </div>
          <div class="actions">
            <button class="accent" id="genKey">生成密钥</button>
            <button class="secondary" id="genPath">生成路径</button>
            <button class="muted" id="reloadState">读取当前配置</button>
            <button class="primary" id="generate">预览配置</button>
            <button class="primary" id="saveConfigs">保存配置到磁盘</button>
          </div>
          <p class="tips">推荐流程：先生成或填写参数，再处理 TLS PEM，然后点击“保存配置到磁盘”。</p>
          <div id="status" class="status">正在加载当前状态…</div>
        </div>

        <div class="stack">
          <div class="panel small">
            <h2>TLS 证书材料</h2>
            <div class="form-grid">
              <div class="full">
                <label for="cert_pem">Certificate PEM</label>
                <textarea id="cert_pem" spellcheck="false" placeholder="-----BEGIN CERTIFICATE-----"></textarea>
              </div>
              <div class="full">
                <label for="key_pem">Private Key PEM</label>
                <textarea id="key_pem" spellcheck="false" placeholder="-----BEGIN PRIVATE KEY-----"></textarea>
              </div>
            </div>
            <div class="actions">
              <button class="secondary" id="saveTls">保存 PEM 到服务器文件</button>
            </div>
            <p class="tips">这里适合粘贴已有证书和私钥。保存后会把证书文件写入本地配置目录或你指定的路径。</p>
          </div>
          <div class="panel">
            <h2>文件位置</h2>
            <div id="paths"></div>
          </div>
        </div>
      </div>

      <div class="grid">
        <div class="panel">
          <h2>client.toml</h2>
          <textarea id="client_out" spellcheck="false"></textarea>
        </div>
        <div class="panel">
          <h2>server.toml</h2>
          <textarea id="server_out" spellcheck="false"></textarea>
        </div>
      </div>
    </section>
  </div>

  <script>
    const $ = (id) => document.getElementById(id);
    const fields = [
      "mode","server","port","server_name","path","client_id","auth_key_base64",
      "tls_cert","tls_key","fallback_title","fallback_body"
    ];

    async function api(url, options = {}) {
      const resp = await fetch(url, options);
      const data = await resp.json();
      if (!resp.ok) throw new Error(data.error || "request failed");
      return data;
    }

    function setStatus(message, ok = true) {
      $("status").textContent = message;
      $("status").style.background = ok ? "rgba(13,138,114,.08)" : "rgba(194,80,80,.12)";
    }

    function payload() {
      const out = {};
      for (const field of fields) out[field] = $(field).value;
      out.port = Number(out.port || 443);
      return out;
    }

    function applyForm(form) {
      for (const field of fields) {
        if (form[field] !== undefined) $(field).value = form[field];
      }
    }

    function renderPaths(state) {
      $("meta").innerHTML = `
        <span class="pill">Config dir: ${state.config_dir}</span>
        <span class="pill">Client: ${state.client_path}</span>
        <span class="pill">Server: ${state.server_path}</span>
      `;
      $("paths").innerHTML = `
        <div class="meta">
          <div><strong>配置目录</strong>: ${state.config_dir}</div>
          <div><strong>客户端配置</strong>: ${state.client_path}</div>
          <div><strong>服务端配置</strong>: ${state.server_path}</div>
          <div><strong>证书目录</strong>: ${state.cert_dir}</div>
        </div>
      `;
    }

    async function loadState() {
      const state = await api("/api/state");
      applyForm(state.form);
      $("client_out").value = state.client_toml;
      $("server_out").value = state.server_toml;
      renderPaths(state);
      setStatus("已读取当前配置目录内容。");
    }

    $("genKey").onclick = async () => {
      const data = await api("/api/gen-key");
      $("auth_key_base64").value = data.key;
      setStatus("已生成新的 auth key。");
    };

    $("genPath").onclick = async () => {
      const data = await api("/api/gen-path");
      $("path").value = data.path;
      setStatus("已生成新的 secret path。");
    };

    $("reloadState").onclick = async () => {
      try {
        await loadState();
      } catch (err) {
        setStatus(err.message, false);
      }
    };

    $("generate").onclick = async () => {
      try {
        const data = await api("/api/generate", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(payload())
        });
        $("client_out").value = data.client_toml;
        $("server_out").value = data.server_toml;
        setStatus("已生成预览配置，尚未写入磁盘。");
      } catch (err) {
        setStatus(err.message, false);
      }
    };

    $("saveConfigs").onclick = async () => {
      try {
        const data = await api("/api/save-configs", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(payload())
        });
        $("client_out").value = data.client_toml;
        $("server_out").value = data.server_toml;
        setStatus("客户端和服务端配置已经保存到磁盘。");
      } catch (err) {
        setStatus(err.message, false);
      }
    };

    $("saveTls").onclick = async () => {
      try {
        const data = await api("/api/tls/save", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            cert_pem: $("cert_pem").value,
            key_pem: $("key_pem").value,
            cert_path: $("tls_cert").value,
            key_path: $("tls_key").value
          })
        });
        $("tls_cert").value = data.cert_path;
        $("tls_key").value = data.key_path;
        setStatus("TLS PEM 已写入服务器文件，请再点击“保存配置到磁盘”。");
      } catch (err) {
        setStatus(err.message, false);
      }
    };

    loadState().catch((err) => setStatus(err.message, false));
  </script>
</body>
</html>
"#;
