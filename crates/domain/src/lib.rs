//! Pure domain contracts shared by application, persistence, and gateway layers.

pub mod enums;
pub mod id;
pub mod image_resource;

pub mod api_key;
pub mod auth;
pub mod canonical;
pub mod channel;
pub mod cost;
pub mod credit;
pub mod fx;
pub mod logical_model;
pub mod model;
pub mod model_diagnostics;
pub mod operation_audit;
#[cfg(feature = "test-support")]
pub mod test_support {
    /// Frozen notification decoding for historical migration fixtures only.
    pub mod operations;
}
pub mod payload;
pub mod provider;
pub mod request_evidence;
pub mod request_patch;
pub mod sensitive_content;
pub mod statistics;
pub mod system_setting;
pub mod transform_diagnostics;
pub mod usage;
pub mod user;
pub mod user_group;
pub mod user_key_policy;

pub mod credential_mask;
