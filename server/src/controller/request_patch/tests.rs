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

#[test]
fn patch_http_inputs_are_direct_commands_and_explain_accepts_only_eight_contracts() {
    let input: RequestPatchVariantInput = serde_json::from_value(serde_json::json!({
        "provider_id":1,"request_contract":"CHAT_COMPLETIONS","enabled":true,
        "expose_in_models":false,"rules":[{"placement":"BODY","target":"/temperature",
        "operation":"SET","value_json":0.7}]
    }))
    .unwrap();
    assert!(input.model_id.is_none());
    assert!(input.suffix.is_none());
    assert_eq!(
        input.rules[0].value_json,
        Some(Some(serde_json::json!(0.7)))
    );
    for contract in [
        "CHAT_COMPLETIONS",
        "RESPONSES",
        "ANTHROPIC_MESSAGES",
        "GEMINI_GENERATE_CONTENT",
        "IMAGES_GENERATIONS",
        "IMAGES_EDITS",
        "SILICONFLOW_IMAGES",
        "OPENROUTER_IMAGES",
    ] {
        assert!(
            serde_urlencoded::from_str::<RequestPatchExplainQuery>(&format!(
                "request_contract={contract}"
            ))
            .is_ok()
        );
    }
    for query in [
        "request_contract=OPENAI_EMBEDDINGS",
        "request_contract=COMPATIBLE_RERANK",
        "request_contract=GEMINI_COUNT_TOKENS",
        "request_contract=XAI_IMAGES_GENERATIONS",
        "request_contract=XAI_IMAGES_EDITS",
        "request_contract=RESPONSES&historical_snapshot=true",
        "request_contract=RESPONSES&fingerprint=obsolete",
    ] {
        assert!(
            serde_urlencoded::from_str::<RequestPatchExplainQuery>(query).is_err(),
            "{query}"
        );
    }
}
