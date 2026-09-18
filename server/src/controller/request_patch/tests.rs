use super::*;

#[test]
fn request_patch_payload_rejects_retired_source_identity() {
    let error = serde_json::from_value::<RequestPatchVariantInput>(serde_json::json!({
        "provider_id": 1,
        "source_id": 2,
        "request_contract": "RESPONSES",
        "model_id": null,
        "suffix": null,
        "enabled": true,
        "expose_in_models": false,
        "rules": []
    }))
    .unwrap_err();
    assert!(error.to_string().contains("unknown field"));
}

#[test]
fn explain_requires_explicit_request_contract_and_rejects_old_query_fields() {
    let parsed = serde_urlencoded::from_str::<RequestPatchExplainQuery>(
        "request_contract=RESPONSES&suffix=careful",
    )
    .unwrap();
    assert_eq!(parsed.request_contract, ApiRequestContractId::Responses);
    assert_eq!(parsed.suffix.as_deref(), Some("careful"));

    assert!(
        serde_urlencoded::from_str::<RequestPatchExplainQuery>("source_id=2&suffix=careful")
            .is_err()
    );
}
