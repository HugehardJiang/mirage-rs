use thiserror::Error;

pub type Result<T> = std::result::Result<T, MirageError>;

#[derive(Debug, Error)]
pub enum MirageError {
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("invalid uri: {0}")]
    Uri(String),
    #[error("invalid auth")]
    Auth,
    #[error("replay detected")]
    Replay,
    #[error("frame error: {0}")]
    Frame(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("http error: {0}")]
    Http(#[from] http::Error),
    #[error("hyper error: {0}")]
    Hyper(#[from] hyper::Error),
    #[error("tls error: {0}")]
    Tls(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("other error: {0}")]
    Other(String),
}
