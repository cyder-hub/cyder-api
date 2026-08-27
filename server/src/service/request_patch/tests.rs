use super::*;
use crate::schema::enum_def::{RequestPatchOperation, RequestPatchPlacement};

#[test]
fn preview_cache_conversion_rejects_responses_stateless_targets() {
    for target in [
        "/store",
        "/previous_response_id/value",
        "/conversation/id",
        "/background",
    ] {
        let input = RequestPatchVariantInput {
            source_id: 10,
            model_id: None,
            suffix: Some("stateless".to_string()),
            enabled: true,
            expose_in_models: true,
            rules: vec![crate::domain::request_patch::RequestPatchRuleInput {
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
