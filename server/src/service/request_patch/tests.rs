use super::*;
use cyder_domain::{
    channel::ApiRequestContractId,
    enums::{RequestPatchOperation, RequestPatchPlacement},
};

#[test]
fn preview_cache_conversion_rejects_responses_stateless_targets() {
    for target in [
        "/store",
        "/previous_response_id/value",
        "/conversation/id",
        "/background",
    ] {
        let input = RequestPatchVariantInput {
            provider_id: 10,
            request_contract: ApiRequestContractId::Responses,
            model_id: None,
            suffix: Some("stateless".to_string()),
            enabled: true,
            expose_in_models: true,
            rules: vec![cyder_domain::request_patch::RequestPatchRuleInput {
                placement: RequestPatchPlacement::Body,
                target: target.to_string(),
                operation: RequestPatchOperation::Remove,
                value_json: None,
                description: None,
            }],
        };
        assert!(
            cache_variant_from_preview_input(&input, None).is_err(),
            "{target}"
        );
    }
}

#[test]
fn preview_cache_conversion_rejects_unsupported_observability_headers() {
    for target in cyder_domain::request_patch::UNSUPPORTED_OBSERVABILITY_HEADERS {
        for operation in [RequestPatchOperation::Set, RequestPatchOperation::Remove] {
            let input = RequestPatchVariantInput {
                provider_id: 10,
                request_contract: ApiRequestContractId::Responses,
                model_id: None,
                suffix: Some("observability-boundary".to_string()),
                enabled: true,
                expose_in_models: true,
                rules: vec![cyder_domain::request_patch::RequestPatchRuleInput {
                    placement: RequestPatchPlacement::Header,
                    target: target.to_ascii_uppercase(),
                    operation,
                    value_json: (operation == RequestPatchOperation::Set)
                        .then(|| Some(serde_json::json!("blocked"))),
                    description: None,
                }],
            };
            assert!(
                cache_variant_from_preview_input(&input, None).is_err(),
                "{operation:?} {target}"
            );
        }
    }
}
