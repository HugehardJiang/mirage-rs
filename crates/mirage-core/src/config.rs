use crate::error::{MirageError, Result};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ClientConfig {
    #[serde(default)]
    pub local: LocalConfig,
    pub remote: RemoteConfig,
    pub auth: ClientAuthConfig,
    #[serde(default)]
    pub features: FeatureConfig,
    #[serde(default = "default_timeout_secs")]
    pub connect_timeout_secs: u64,
    #[serde(default = "default_timeout_secs")]
    pub idle_timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalConfig {
    #[serde(default = "default_socks5")]
    pub socks5: String,
    #[serde(default = "default_http_connect")]
    pub http: String,
    #[serde(default = "default_http_connect_enabled")]
    pub http_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RemoteConfig {
    pub server: String,
    pub port: u16,
    pub server_name: String,
    pub path: String,
    #[serde(default = "default_transport")]
    pub transport: String,
    #[serde(default)]
    pub fallback: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ClientAuthConfig {
    pub client_id: String,
    pub auth_key_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    pub listen: ListenConfig,
    pub tls: TlsConfig,
    pub mirage: MiragePathConfig,
    pub auth: ServerAuthConfig,
    pub fallback: FallbackConfig,
    #[serde(default)]
    pub features: FeatureConfig,
    #[serde(default = "default_timeout_secs")]
    pub connect_timeout_secs: u64,
    #[serde(default = "default_timeout_secs")]
    pub idle_timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListenConfig {
    pub addr: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TlsConfig {
    pub cert: String,
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MiragePathConfig {
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerAuthConfig {
    pub auth_key_base64: String,
    #[serde(default = "default_replay_cache_seconds")]
    pub replay_cache_seconds: u64,
    #[serde(default = "default_timestamp_skew_seconds")]
    pub timestamp_skew_seconds: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FallbackConfig {
    #[serde(default = "default_fallback_mode")]
    pub mode: String,
    #[serde(default = "default_static_title")]
    pub static_title: String,
    #[serde(default = "default_static_body")]
    pub static_body: String,
    #[serde(default)]
    pub reverse_proxy: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FeatureConfig {
    #[serde(default)]
    pub udp_over_stream: bool,
    #[serde(default)]
    pub adaptive_padding: bool,
}

fn default_socks5() -> String {
    "127.0.0.1:1080".into()
}

fn default_http_connect() -> String {
    "127.0.0.1:8080".into()
}

fn default_http_connect_enabled() -> bool {
    true
}

fn default_transport() -> String {
    "h2".into()
}

fn default_timeout_secs() -> u64 {
    30
}

fn default_replay_cache_seconds() -> u64 {
    300
}

fn default_timestamp_skew_seconds() -> u64 {
    120
}

fn default_fallback_mode() -> String {
    "static".into()
}

fn default_static_title() -> String {
    "Welcome".into()
}

fn default_static_body() -> String {
    "OK".into()
}

impl Default for LocalConfig {
    fn default() -> Self {
        Self {
            socks5: default_socks5(),
            http: default_http_connect(),
            http_enabled: default_http_connect_enabled(),
        }
    }
}

impl ClientConfig {
    pub fn example() -> Self {
        Self {
            local: LocalConfig::default(),
            remote: RemoteConfig {
                server: "example.com".into(),
                port: 443,
                server_name: "www.example.com".into(),
                path: "/._m/OPAQUE".into(),
                transport: default_transport(),
                fallback: vec!["ws".into()],
            },
            auth: ClientAuthConfig {
                client_id: "client-001".into(),
                auth_key_base64: "CHANGE_ME_BASE64_32_BYTES".into(),
            },
            features: FeatureConfig::default(),
            connect_timeout_secs: default_timeout_secs(),
            idle_timeout_secs: default_timeout_secs(),
        }
    }

    pub fn from_file(path: impl AsRef<Path>) -> Result<Self> {
        let data = fs::read_to_string(path)?;
        toml::from_str(&data).map_err(|err| MirageError::Config(err.to_string()))
    }

    pub fn to_toml_string(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|err| MirageError::Config(err.to_string()))
    }

    pub fn write_to_file(&self, path: impl AsRef<Path>) -> Result<()> {
        fs::write(path, self.to_toml_string()?)?;
        Ok(())
    }
}

impl ServerConfig {
    pub fn example() -> Self {
        Self {
            listen: ListenConfig {
                addr: "0.0.0.0:443".into(),
            },
            tls: TlsConfig {
                cert: "/path/fullchain.pem".into(),
                key: "/path/privkey.pem".into(),
            },
            mirage: MiragePathConfig {
                path: "/._m/OPAQUE".into(),
            },
            auth: ServerAuthConfig {
                auth_key_base64: "CHANGE_ME_BASE64_32_BYTES".into(),
                replay_cache_seconds: default_replay_cache_seconds(),
                timestamp_skew_seconds: default_timestamp_skew_seconds(),
            },
            fallback: FallbackConfig {
                mode: default_fallback_mode(),
                static_title: default_static_title(),
                static_body: default_static_body(),
                reverse_proxy: None,
            },
            features: FeatureConfig::default(),
            connect_timeout_secs: default_timeout_secs(),
            idle_timeout_secs: default_timeout_secs(),
        }
    }

    pub fn from_file(path: impl AsRef<Path>) -> Result<Self> {
        let data = fs::read_to_string(path)?;
        toml::from_str(&data).map_err(|err| MirageError::Config(err.to_string()))
    }

    pub fn to_toml_string(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|err| MirageError::Config(err.to_string()))
    }

    pub fn write_to_file(&self, path: impl AsRef<Path>) -> Result<()> {
        fs::write(path, self.to_toml_string()?)?;
        Ok(())
    }
}
