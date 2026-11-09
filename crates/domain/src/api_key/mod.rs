//! Current downstream credential identity and authentication.
mod entity;
pub use entity::{
    ApiKey, ApiKeyAuthenticationState, classify_api_key_authentication,
    classify_api_key_authentication_snapshot, hash_api_key,
};
