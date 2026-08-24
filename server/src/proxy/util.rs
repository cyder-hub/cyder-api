use serde_json::Value;

use crate::{
    schema::enum_def::UpstreamProtocol,
    service::cache::types::{CacheModel, CacheProvider, CacheUpstreamSource},
    service::upstream_profile::upstream_runtime_profile,
};

pub(super) fn top_level_json_field_count(value: &Value) -> usize {
    match value {
        Value::Object(map) => map.len(),
        Value::Array(items) => items.len(),
        Value::Null => 0,
        Value::Bool(_) | Value::Number(_) | Value::String(_) => 1,
    }
}

pub(super) fn json_top_level_field_count_from_bytes(body: impl AsRef<[u8]>) -> Option<usize> {
    serde_json::from_slice::<Value>(body.as_ref())
        .ok()
        .map(|value| top_level_json_field_count(&value))
}

pub(crate) fn determine_upstream_protocol(source: &CacheUpstreamSource) -> UpstreamProtocol {
    upstream_runtime_profile(&source.profile_type).upstream_protocol
}

// Formats a model string for logging purposes.
// Returns "provider/model" if model_name == real_model_name, otherwise "provider/model(real_model_name)".
pub(super) fn format_model_str(provider: &CacheProvider, model: &CacheModel) -> String {
    let real_model_name = model
        .real_model_name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&model.model_name);

    if model.model_name == real_model_name {
        format!("{}/{}", &provider.provider_key, &model.model_name)
    } else {
        format!(
            "{}/{}({})",
            &provider.provider_key, &model.model_name, real_model_name
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        determine_upstream_protocol, json_top_level_field_count_from_bytes,
        top_level_json_field_count,
    };
    use crate::schema::enum_def::{ProviderApiKeyMode, UpstreamProfileType};
    use crate::service::cache::types::{CacheProvider, CacheUpstreamSource};
    use serde_json::Value;

    #[test]
    fn determine_upstream_protocol_maps_gemini_openai_to_openai_wire_protocol() {
        let provider = CacheProvider {
            id: 1,
            provider_key: "provider".to_string(),
            name: "provider".to_string(),
            provider_api_key_mode: ProviderApiKeyMode::Queue,
            is_enabled: true,
            upstream_sources: vec![CacheUpstreamSource {
                id: 2,
                profile_type: UpstreamProfileType::GeminiOpenai,
                reported_cost_profile: crate::schema::enum_def::ReportedCostProfile::None,
                base_url: "https://example.com".to_string(),
                use_proxy: false,
                chat_completions_enabled: Some(true),
                chat_completions_path_override: None,
                embeddings_enabled: Some(true),
                embeddings_path_override: None,
                rerank_enabled: Some(false),
                rerank_path_override: None,
                is_enabled: true,
                is_default: true,
            }],
        };

        assert_eq!(
            determine_upstream_protocol(&provider.upstream_sources[0]),
            crate::schema::enum_def::UpstreamProtocol::Openai
        );
    }

    #[test]
    fn json_top_level_field_count_helpers_handle_objects_arrays_and_scalars() {
        assert_eq!(
            top_level_json_field_count(&serde_json::json!({"a": 1, "b": 2})),
            2
        );
        assert_eq!(
            top_level_json_field_count(&serde_json::json!(["a", "b"])),
            2
        );
        assert_eq!(top_level_json_field_count(&serde_json::json!("value")), 1);
        assert_eq!(top_level_json_field_count(&Value::Null), 0);
        assert_eq!(
            json_top_level_field_count_from_bytes(br#"{"stream":true,"model":"m"}"#),
            Some(2)
        );
    }
}
