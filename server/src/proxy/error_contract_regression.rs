use super::error::ProxyError;
use cyder_domain::enums::{ExecutionStage, ProxyErrorCode, ResponseVisibility};

#[test]
fn current_error_contract_keeps_capability_rejection_explicit() {
    let error = ProxyError::gateway(
        ProxyErrorCode::UnsupportedCapabilityError,
        ExecutionStage::Capability,
        ResponseVisibility::NotVisible,
        None,
        "image generation unavailable",
    );
    assert_eq!(error.code(), ProxyErrorCode::UnsupportedCapabilityError);
}
