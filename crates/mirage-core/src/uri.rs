use crate::{
    config::{ClientAuthConfig, ClientConfig, FeatureConfig, LocalConfig, RemoteConfig},
    error::{MirageError, Result},
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use percent_encoding::percent_decode_str;
use serde::Serialize;
use std::{collections::BTreeMap, fmt};
use url::Url;

#[derive(Clone, Serialize)]
pub struct ParsedMirageUri {
    pub method: String,
    pub auth_key_base64: String,
    pub server: String,
    pub port: u16,
    pub tag: Option<String>,
    pub plugin: PluginOptions,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct PluginOptions {
    pub transport: Option<String>,
    pub fallback: Vec<String>,
    pub path: Option<String>,
    pub server_name: Option<String>,
    pub udp: Option<String>,
    pub pad: Option<String>,
    pub client_id: Option<String>,
    pub auth_key: Option<String>,
    pub warnings: Vec<String>,
    pub raw: BTreeMap<String, String>,
}

impl fmt::Debug for ParsedMirageUri {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParsedMirageUri")
            .field("method", &self.method)
            .field("auth_key_base64", &"<redacted>")
            .field("server", &self.server)
            .field("port", &self.port)
            .field("tag", &self.tag)
            .field("plugin", &self.plugin)
            .finish()
    }
}

pub fn parse_sip002_uri(input: &str) -> Result<ParsedMirageUri> {
    let url = Url::parse(input).map_err(|err| MirageError::Uri(err.to_string()))?;
    if url.scheme() != "ss" {
        return Err(MirageError::Uri("scheme must be ss".into()));
    }

    let userinfo = if let Some(password) = url.password() {
        format!("{}:{password}", url.username())
    } else {
        url.username().to_string()
    };
    let userinfo = percent_decode_str(&userinfo)
        .decode_utf8()
        .map_err(|err| MirageError::Uri(err.to_string()))?;
    let decoded_userinfo = if userinfo.contains(':') {
        userinfo.to_string()
    } else {
        let raw = STANDARD
            .decode(userinfo.as_bytes())
            .map_err(|err| MirageError::Uri(err.to_string()))?;
        String::from_utf8(raw).map_err(|err| MirageError::Uri(err.to_string()))?
    };

    let mut parts = decoded_userinfo.splitn(2, ':');
    let method = parts
        .next()
        .ok_or_else(|| MirageError::Uri("missing method".into()))?
        .to_string();
    let auth_key_base64 = parts
        .next()
        .ok_or_else(|| MirageError::Uri("missing password".into()))?
        .to_string();

    let plugin = parse_plugin(url.query_pairs().find_map(|(k, v)| {
        if k == "plugin" {
            Some(v.to_string())
        } else {
            None
        }
    }))?;

    Ok(ParsedMirageUri {
        method,
        auth_key_base64,
        server: url
            .host_str()
            .ok_or_else(|| MirageError::Uri("missing host".into()))?
            .to_string(),
        port: url.port().unwrap_or(443),
        tag: url.fragment().map(|f| f.to_string()),
        plugin,
    })
}

fn parse_plugin(plugin: Option<String>) -> Result<PluginOptions> {
    let mut opts = PluginOptions::default();
    let Some(plugin) = plugin else {
        return Ok(opts);
    };
    let decoded = percent_decode_str(&plugin)
        .decode_utf8()
        .map_err(|err| MirageError::Uri(err.to_string()))?;
    let mut items = decoded.split(';');
    let _plugin_name = items.next().unwrap_or_default();
    for item in items {
        if item.trim().is_empty() {
            continue;
        }
        let (key, value) = item.split_once('=').unwrap_or((item, ""));
        opts.raw.insert(key.to_string(), value.to_string());
        match key {
            "transport" => opts.transport = Some(value.to_string()),
            "fallback" => {
                opts.fallback = value
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .collect()
            }
            "path" => opts.path = Some(value.to_string()),
            "serverName" => opts.server_name = Some(value.to_string()),
            "udp" => opts.udp = Some(value.to_string()),
            "pad" => opts.pad = Some(value.to_string()),
            "clientId" => opts.client_id = Some(value.to_string()),
            "authKey" => opts.auth_key = Some(value.to_string()),
            unknown => opts
                .warnings
                .push(format!("ignored unknown plugin parameter: {unknown}")),
        }
    }
    Ok(opts)
}

impl ParsedMirageUri {
    pub fn into_client_config(self) -> ClientConfig {
        let auth_key = self
            .plugin
            .auth_key
            .clone()
            .unwrap_or_else(|| self.auth_key_base64.clone());
        ClientConfig {
            local: LocalConfig::default(),
            remote: RemoteConfig {
                server: self.server,
                port: self.port,
                server_name: self
                    .plugin
                    .server_name
                    .unwrap_or_else(|| "localhost".into()),
                path: self.plugin.path.unwrap_or_else(|| "/._m/OPAQUE".into()),
                transport: self.plugin.transport.unwrap_or_else(|| "h2".into()),
                fallback: self.plugin.fallback,
            },
            auth: ClientAuthConfig {
                client_id: self.plugin.client_id.unwrap_or_else(|| "client-001".into()),
                auth_key_base64: auth_key,
            },
            features: FeatureConfig {
                udp_over_stream: self.plugin.udp.as_deref() == Some("stream"),
                adaptive_padding: self.plugin.pad.as_deref() == Some("adaptive"),
            },
            connect_timeout_secs: 30,
            idle_timeout_secs: 30,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_basic_uri() {
        let parsed =
            parse_sip002_uri("ss://2022-blake3-aes-256-gcm:Zm9vYmFy@example.com:443/#Mirage")
                .expect("parse");
        assert_eq!(parsed.method, "2022-blake3-aes-256-gcm");
        assert_eq!(parsed.server, "example.com");
        assert_eq!(parsed.port, 443);
        assert_eq!(parsed.tag.as_deref(), Some("Mirage"));
    }

    #[test]
    fn parse_plugin_options() {
        let parsed = parse_sip002_uri("ss://2022-blake3-aes-256-gcm:Zm9v@example.com:443/?plugin=mirage-client%3Btransport%3Dh2%3Bfallback%3Dws%3Bpath%3D%2F._m%2FOPAQUE%3BserverName%3Dwww.example.com%3Budp%3Dstream%3Bpad%3Dadaptive%3BclientId%3Dabc")
            .expect("parse");
        assert_eq!(parsed.plugin.transport.as_deref(), Some("h2"));
        assert_eq!(parsed.plugin.fallback, vec!["ws"]);
        assert_eq!(parsed.plugin.path.as_deref(), Some("/._m/OPAQUE"));
        assert_eq!(
            parsed.plugin.server_name.as_deref(),
            Some("www.example.com")
        );
        assert_eq!(parsed.plugin.udp.as_deref(), Some("stream"));
        assert_eq!(parsed.plugin.pad.as_deref(), Some("adaptive"));
        assert_eq!(parsed.plugin.client_id.as_deref(), Some("abc"));
    }

    #[test]
    fn parse_percent_encoding() {
        let parsed = parse_sip002_uri("ss://2022-blake3-aes-256-gcm:Zm9v@example.com:443/?plugin=mirage-client%3Bpath%3D%2F._m%2FOPAQUE")
            .expect("parse");
        assert_eq!(parsed.plugin.path.as_deref(), Some("/._m/OPAQUE"));
    }

    #[test]
    fn ignore_unknown_params() {
        let parsed = parse_sip002_uri(
            "ss://2022-blake3-aes-256-gcm:Zm9v@example.com:443/?plugin=mirage-client%3Bfoo%3Dbar",
        )
        .expect("parse");
        assert_eq!(parsed.plugin.warnings.len(), 1);
    }

    #[test]
    fn debug_redacts_secret() {
        let parsed = parse_sip002_uri("ss://2022-blake3-aes-256-gcm:SUPERSECRET@example.com:443/")
            .expect("parse");
        let debug = format!("{parsed:?}");
        assert!(!debug.contains("SUPERSECRET"));
    }
}
