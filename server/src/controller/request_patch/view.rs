use cyder_domain::request_patch::RequestPatchEvaluation;
use serde_json::Value;

pub(super) fn explain_evaluation(evaluation: &RequestPatchEvaluation) -> serde_json::Result<Value> {
    let mut value = serde_json::to_value(evaluation)?;
    if let Some(entries) = value.get_mut("explain").and_then(Value::as_array_mut) {
        for entry in entries {
            if let Some(rule) = entry.get_mut("rule").and_then(Value::as_object_mut) {
                rule.remove("created_at");
                rule.remove("updated_at");
            }
        }
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::{
        channel::{ApiRequestContractId, ChannelType},
        enums::{RequestPatchOperation, RequestPatchPlacement},
        request_patch::{CatalogRequestPatchRule, CatalogRequestPatchVariant},
    };

    #[test]
    fn explain_omits_only_rule_timestamps_and_keeps_text_values_and_internal_ordering_facts() {
        let literal = r#"{"created_at":42,"updated_at":43}"#;
        let variants = [CatalogRequestPatchVariant {
            id: 1,
            version_id: 11,
            provider_id: 10,
            request_contract: ApiRequestContractId::ChatCompletions,
            model_id: None,
            suffix: None,
            enabled: true,
            expose_in_models: false,
            rules: vec![CatalogRequestPatchRule {
                variant_id: 1,
                version_id: 11,
                ordinal: 1,
                placement: RequestPatchPlacement::Body,
                target: "/metadata".into(),
                operation: RequestPatchOperation::Set,
                value_json: Some(literal.into()),
                description: None,
                created_at: 100,
                updated_at: 200,
            }],
        }];
        let evaluation = cyder_domain::request_patch::evaluate_request_patch_variants_for_channel(
            &variants,
            10,
            ChannelType::Openai,
            ApiRequestContractId::ChatCompletions,
            None,
            None,
        );
        assert!(evaluation.executable);
        let projected = explain_evaluation(&evaluation).unwrap();
        let rule = &projected["explain"][0]["rule"];
        assert!(rule.get("created_at").is_none());
        assert!(rule.get("updated_at").is_none());
        assert_eq!(rule["value_json"], literal);
        assert_eq!(rule["variant_id"], 1);
        assert_eq!(rule["version_id"], 11);
        assert_eq!(rule["ordinal"], 1);
        assert_eq!(evaluation.explain[0].rule.created_at, 100);
        assert_eq!(evaluation.explain[0].rule.updated_at, 200);
        assert_eq!(projected["effective_rules"].as_array().unwrap().len(), 1);
    }
}
