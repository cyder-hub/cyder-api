use super::*;
use cyder_domain::enums::{RequestPatchOperation, RequestPatchPlacement};
use cyder_domain::request_patch::{RequestPatchRuleInput, RequestPatchRulesPayload};

fn row() -> CurrentPatchRow {
    let payload = RequestPatchRulesPayload::from_inputs(
        ApiRequestContractId::Responses,
        &[RequestPatchRuleInput {
            placement: RequestPatchPlacement::Body,
            target: "/temperature".into(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(serde_json::json!(0.5))),
            description: None,
        }],
    )
    .unwrap();
    CurrentPatchRow {
        id: 10,
        provider_id: 1,
        request_contract: "RESPONSES".into(),
        model_id: Some(2),
        current_version_id: 11,
        current_suffix: Some("quiet".into()),
        revision: 0,
        deleted_at: None,
        created_at: 0,
        updated_at: 0,
        version_id: 11,
        variant_id: 10,
        suffix: Some("quiet".into()),
        is_enabled: false,
        expose_in_models: false,
        rules_payload: payload.canonical().into(),
        version_created_at: 0,
        model_provider_id: Some(1),
    }
}

#[test]
fn current_patch_decode_preserves_instance_contract_user_flags_and_canonical_rule_bytes() {
    let stored = row();
    let bytes = stored.rules_payload.clone();
    let aggregate = stored.decode().unwrap();
    assert_eq!(aggregate.root.provider_id, 1);
    assert_eq!(
        aggregate.root.request_contract,
        ApiRequestContractId::Responses
    );
    assert_eq!(aggregate.root.model_id, Some(2));
    assert!(!aggregate.current.is_enabled);
    assert!(!aggregate.current.expose_in_models);
    assert_eq!(aggregate.current.rules_payload, bytes);
    assert_eq!(aggregate.root.deleted_at, None);
}

#[test]
fn current_patch_decode_rejects_foreign_or_missing_model_and_version_ownership() {
    for mutation in 0..4 {
        let mut stored = row();
        match mutation {
            0 => stored.model_provider_id = Some(6),
            1 => stored.model_provider_id = None,
            2 => stored.variant_id = 9,
            3 => stored.current_version_id = 12,
            _ => unreachable!(),
        }
        assert!(matches!(
            stored.decode(),
            Err(RequestPatchVersionedReadError::Inconsistent)
        ));
    }
}

#[test]
fn current_patch_decode_rejects_utility_and_unknown_contracts() {
    for contract in [
        "GEMINI_COUNT_TOKENS",
        "OPENAI_EMBEDDINGS",
        "COMPATIBLE_RERANK",
        "UNKNOWN",
    ] {
        let mut stored = row();
        stored.request_contract = contract.into();
        assert!(matches!(
            stored.decode(),
            Err(RequestPatchVersionedReadError::Inconsistent)
        ));
    }
}

#[test]
fn current_patch_decode_checks_suffix_canonical_body_and_rules_without_echoing_body() {
    for mutation in 0..5 {
        let mut stored = row();
        match mutation {
            0 => stored.current_suffix = Some("different".into()),
            1 => stored.rules_payload = "{}".into(),
            2 => stored.rules_payload = " [] ".into(),
            3 => stored.rules_payload = "null".into(),
            4 => stored.rules_payload = "sentinel-private-body".into(),
            _ => unreachable!(),
        }
        let error = stored.decode().unwrap_err();
        assert!(!error.to_string().contains("sentinel-private-body"));
        assert!(matches!(
            error,
            RequestPatchVersionedReadError::Inconsistent
        ));
    }
}

#[test]
fn disabled_model_suffix_may_decode_canonical_empty_rules() {
    let mut stored = row();
    stored.rules_payload = "[]".into();
    let decoded = stored.decode().unwrap();
    assert!(!decoded.current.is_enabled);
    assert_eq!(decoded.current.rules_payload, "[]");
}
