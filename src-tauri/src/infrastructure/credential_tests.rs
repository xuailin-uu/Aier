use std::{collections::HashMap, hash::Hash, sync::Arc};

use chrono::Utc;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};

// Only the latest draft per fixed provider can be used. Never retain a plaintext
// credential or trust a success flag supplied by the WebView.
#[derive(Clone)]
pub(crate) struct CredentialTests<K>(Arc<Mutex<HashMap<K, Receipt>>>);

pub(crate) struct Receipt {
    fingerprint: [u8; 32],
    pub tested_at: String,
    pub latency_ms: i64,
}

impl<K: Eq + Hash> CredentialTests<K> {
    pub fn new() -> Self {
        Self(Arc::default())
    }

    pub fn contains(&self, key: K) -> bool {
        self.0.lock().contains_key(&key)
    }

    pub fn clear(&self, key: K) {
        self.0.lock().remove(&key);
    }

    pub fn success(&self, key: K, input: &[u8], latency_ms: u64) {
        self.0.lock().insert(
            key,
            Receipt {
                fingerprint: Sha256::digest(input).into(),
                tested_at: Utc::now().to_rfc3339(),
                latency_ms: i64::try_from(latency_ms).unwrap_or(i64::MAX),
            },
        );
    }

    pub fn take(&self, key: K, input: &[u8]) -> Option<Receipt> {
        self.0
            .lock()
            .remove(&key)
            .filter(|test| test.fingerprint == <[u8; 32]>::from(Sha256::digest(input)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_success_is_provider_specific_and_single_use() {
        let drafts = CredentialTests::new();
        drafts.success(1, b"tested", 5);
        assert!(drafts.take(2, b"tested").is_none());
        assert!(drafts.take(1, b"changed").is_none());
        assert!(drafts.take(1, b"tested").is_none());
        drafts.success(1, b"tested", 5);
        assert_eq!(drafts.take(1, b"tested").unwrap().latency_ms, 5);
        assert!(drafts.take(1, b"tested").is_none());
    }
}
