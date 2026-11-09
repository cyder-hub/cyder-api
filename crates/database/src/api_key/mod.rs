//! Downstream Key credentials are subordinate to Users; this module owns no wallet or ACL.
use crate::StoredSecretEnvelope;
use cyder_domain::api_key::hash_api_key;
use rand::{Rng, distr::Alphanumeric, rng};

pub fn generate_api_key_secret() -> String {
    let random_part: String = rng()
        .sample_iter(&Alphanumeric)
        .take(48)
        .map(char::from)
        .collect();
    format!("cyder-{}", random_part)
}

pub struct ApiKeyIssuance {
    pub(crate) id: i64,
    pub(crate) api_key_hash: String,
    pub(crate) key_mask: String,
    pub(crate) encrypted_secret: Option<StoredSecretEnvelope>,
}

impl ApiKeyIssuance {
    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn new(id: i64, secret: &str, encrypted_secret: Option<StoredSecretEnvelope>) -> Self {
        Self {
            id,
            api_key_hash: hash_api_key(secret),
            key_mask: cyder_domain::credential_mask::credential_mask(secret),
            encrypted_secret,
        }
    }

    pub fn has_encrypted_secret(&self) -> bool {
        self.encrypted_secret.is_some()
    }
}

impl std::fmt::Debug for ApiKeyIssuance {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ApiKeyIssuance")
            .field("id", &self.id)
            .field("api_key_hash", &"<redacted>")
            .field("key_mask", &self.key_mask)
            .field(
                "encrypted_secret",
                &self.encrypted_secret.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

#[derive(Clone)]
pub struct ApiKeyRevealMetadata {
    pub id: i64,
    pub secret_tuple_complete: bool,
    pub secret_key_fingerprint: Option<String>,
}

impl std::fmt::Debug for ApiKeyRevealMetadata {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ApiKeyRevealMetadata")
            .field("id", &self.id)
            .field("secret_tuple_complete", &self.secret_tuple_complete)
            .field(
                "secret_key_fingerprint",
                &self.secret_key_fingerprint.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

pub struct ApiKeyStoredSecret {
    pub id: i64,
    pub credential_id: i64,
    pub revision: i64,
    pub name: String,
    pub key_mask: String,
    pub updated_at: i64,
    pub envelope: StoredSecretEnvelope,
}

impl std::fmt::Debug for ApiKeyStoredSecret {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ApiKeyStoredSecret")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("key_mask", &self.key_mask)
            .field("updated_at", &self.updated_at)
            .field("secret", &"<redacted>")
            .finish()
    }
}

mod repository;
pub use repository::ApiKeyRepository;
