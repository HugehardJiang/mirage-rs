use crate::error::{MirageError, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use subtle::ConstantTimeEq;
use tokio::sync::Mutex;
use zeroize::Zeroizing;

pub trait Authenticator: Send + Sync {
    fn build_header(&self, method: &str, path: &str, client_id: &str) -> Result<String>;
    fn verify_header<'a>(
        &'a self,
        method: &'a str,
        path: &'a str,
        header: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<String>> + Send + 'a>>;
}

#[derive(Clone)]
pub struct MirageAuthenticator {
    auth_key: Arc<Zeroizing<Vec<u8>>>,
    replay_cache: Arc<Mutex<HashMap<String, u64>>>,
    replay_window: Duration,
    timestamp_skew: Duration,
}

impl MirageAuthenticator {
    pub fn new(
        auth_key_base64: &str,
        replay_window: Duration,
        timestamp_skew: Duration,
    ) -> Result<Self> {
        let auth_key = match STANDARD.decode(auth_key_base64) {
            Ok(decoded) => decoded,
            Err(_) => auth_key_base64.as_bytes().to_vec(),
        };
        if auth_key.is_empty() {
            return Err(MirageError::Auth);
        }
        Ok(Self {
            auth_key: Arc::new(Zeroizing::new(auth_key)),
            replay_cache: Arc::new(Mutex::new(HashMap::new())),
            replay_window,
            timestamp_skew,
        })
    }

    fn now_secs() -> Result<u64> {
        Ok(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| MirageError::Auth)?
            .as_secs())
    }

    fn keyed_hash_key(&self) -> [u8; 32] {
        let mut key = [0u8; 32];
        if self.auth_key.len() >= 32 {
            key.copy_from_slice(&self.auth_key[..32]);
        } else {
            key.copy_from_slice(blake3::hash(&self.auth_key).as_bytes());
        }
        key
    }

    fn compute_mac(
        &self,
        method: &str,
        path: &str,
        timestamp: u64,
        nonce: &str,
        client_id: &str,
    ) -> [u8; 32] {
        let mut material = Vec::new();
        material.extend_from_slice(method.as_bytes());
        material.extend_from_slice(path.as_bytes());
        material.extend_from_slice(timestamp.to_string().as_bytes());
        material.extend_from_slice(nonce.as_bytes());
        material.extend_from_slice(client_id.as_bytes());
        *blake3::keyed_hash(&self.keyed_hash_key(), &material).as_bytes()
    }
}

impl Authenticator for MirageAuthenticator {
    fn build_header(&self, method: &str, path: &str, client_id: &str) -> Result<String> {
        let timestamp = Self::now_secs()?;
        let nonce = format!("{:016x}", rand::random::<u64>());
        let mac = self.compute_mac(method, path, timestamp, &nonce, client_id);
        Ok(format!(
            "Mirage v1:{timestamp}:{nonce}:{}:{client_id}",
            STANDARD.encode(mac)
        ))
    }

    fn verify_header<'a>(
        &'a self,
        method: &'a str,
        path: &'a str,
        header: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<String>> + Send + 'a>> {
        Box::pin(async move {
            let prefix = "Mirage v1:";
            let raw = header.strip_prefix(prefix).ok_or(MirageError::Auth)?;
            let mut parts = raw.splitn(4, ':');
            let timestamp: u64 = parts
                .next()
                .ok_or(MirageError::Auth)?
                .parse()
                .map_err(|_| MirageError::Auth)?;
            let nonce = parts.next().ok_or(MirageError::Auth)?;
            let mac = parts.next().ok_or(MirageError::Auth)?;
            let client_id = parts.next().ok_or(MirageError::Auth)?;
            let now = Self::now_secs()?;
            let skew = now.abs_diff(timestamp);
            if skew > self.timestamp_skew.as_secs() {
                return Err(MirageError::Auth);
            }

            let expected = self.compute_mac(method, path, timestamp, nonce, client_id);
            let provided = STANDARD.decode(mac).map_err(|_| MirageError::Auth)?;
            if provided.len() != expected.len() || expected.ct_eq(&provided).unwrap_u8() != 1 {
                return Err(MirageError::Auth);
            }

            let mut cache = self.replay_cache.lock().await;
            cache.retain(|_, seen_at| now.saturating_sub(*seen_at) <= self.replay_window.as_secs());
            if cache.contains_key(nonce) {
                return Err(MirageError::Replay);
            }
            cache.insert(nonce.to_string(), now);
            Ok(client_id.to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_auth() -> MirageAuthenticator {
        MirageAuthenticator::new(
            &STANDARD.encode([7u8; 32]),
            Duration::from_secs(300),
            Duration::from_secs(120),
        )
        .expect("auth")
    }

    #[tokio::test]
    async fn valid_mac_passes() {
        let auth = test_auth();
        let header = auth
            .build_header("POST", "/._m/OPAQUE", "c1")
            .expect("header");
        let client_id = auth
            .verify_header("POST", "/._m/OPAQUE", &header)
            .await
            .expect("verify");
        assert_eq!(client_id, "c1");
    }

    #[tokio::test]
    async fn invalid_mac_rejected() {
        let auth = test_auth();
        let header = "Mirage v1:1:abcd:deadbeef:c1";
        assert!(auth
            .verify_header("POST", "/._m/OPAQUE", header)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn expired_timestamp_rejected() {
        let auth = test_auth();
        let now = MirageAuthenticator::now_secs().expect("now");
        let timestamp = now - 1000;
        let nonce = "abcd";
        let mac = auth.compute_mac("POST", "/._m/OPAQUE", timestamp, nonce, "c1");
        let header = format!("Mirage v1:{timestamp}:{nonce}:{}:c1", STANDARD.encode(mac));
        assert!(auth
            .verify_header("POST", "/._m/OPAQUE", &header)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn replay_rejected() {
        let auth = test_auth();
        let header = auth
            .build_header("POST", "/._m/OPAQUE", "c1")
            .expect("header");
        auth.verify_header("POST", "/._m/OPAQUE", &header)
            .await
            .expect("first");
        assert!(matches!(
            auth.verify_header("POST", "/._m/OPAQUE", &header).await,
            Err(MirageError::Replay)
        ));
    }

    #[test]
    fn constant_time_compare_works() {
        let a = [1u8; 32];
        let b = [1u8; 32];
        assert_eq!(a.ct_eq(&b).unwrap_u8(), 1);
    }
}
