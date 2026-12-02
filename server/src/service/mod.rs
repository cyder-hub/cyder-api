pub(crate) mod account_balance;
pub mod admin;
pub mod app_state;
pub(crate) mod artifact;
pub(crate) mod auth;
pub(crate) mod auxiliary_http;
pub(crate) mod billing_context;
pub(crate) mod bootstrap;
pub mod cache;
pub mod catalog;
pub(crate) mod channel_adapter;
pub(crate) mod channel_planner;
pub mod cost_analysis;
pub mod credit_replenishment;
pub mod fx_rate;
pub mod http_server;
pub mod id_generator;
pub mod image_admission;
pub mod infra;
pub(crate) mod lifecycle;
pub mod metrics;
pub mod model_availability;
pub mod model_diagnostics;
pub(crate) mod model_discovery;
pub(crate) mod operation_audit;
pub(crate) mod performance_log;
pub(crate) mod price_simulation;
pub(crate) mod provider_balance;
pub mod provider_credential;
pub(crate) mod provider_http;
pub(crate) mod public_model_name;
pub(crate) mod query_read;
pub(crate) mod rating_context;
pub mod redis;
pub(crate) mod request_evidence;
pub mod request_patch;
pub mod runtime;
pub mod secret_encryption;
pub(crate) mod self_account;
pub(crate) mod sensitive_content;
pub(crate) mod upstream_response;
pub(crate) mod user_keys;
pub(crate) mod user_model_access;
pub mod vertex;

#[cfg(feature = "test-support")]
pub mod artifact_test_support {
    pub async fn fixed_minio_artifact_end_to_end() {
        super::artifact::s3::minio_conformance::run_fixed_minio_artifact_end_to_end().await;
    }
}
