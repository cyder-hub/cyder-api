use serde::{Deserialize, Serialize};

use crate::enums::{ReportedCostProfile, UpstreamProfileType};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpstreamSource {
    pub id: i64,
    pub revision: i64,
    pub provider_id: i64,
    pub profile_type: UpstreamProfileType,
    pub reported_cost_profile: ReportedCostProfile,
    pub base_url: String,
    pub use_proxy: bool,
    pub chat_completions_enabled: Option<bool>,
    pub chat_completions_path_override: Option<String>,
    pub embeddings_enabled: Option<bool>,
    pub embeddings_path_override: Option<String>,
    pub rerank_enabled: Option<bool>,
    pub rerank_path_override: Option<String>,
    pub is_enabled: bool,
    pub is_default: bool,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[cfg(any(test, feature = "test-support"))]
impl UpstreamSource {
    pub fn test_defaults(profile_type: UpstreamProfileType) -> Self {
        let (chat_completions_enabled, embeddings_enabled, rerank_enabled) = match profile_type {
            UpstreamProfileType::Openai | UpstreamProfileType::GeminiOpenai => {
                (Some(true), Some(true), Some(false))
            }
            UpstreamProfileType::OpenaiCompatible => (Some(true), Some(false), Some(false)),
            _ => (None, None, None),
        };
        Self {
            profile_type,
            reported_cost_profile: ReportedCostProfile::None,
            base_url: "https://example.test/v1".to_string(),
            chat_completions_enabled,
            embeddings_enabled,
            rerank_enabled,
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            ..Self::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openai_compatible_source_remains_an_ordinary_profile_recipe() {
        let source = UpstreamSource {
            profile_type: UpstreamProfileType::OpenaiCompatible,
            base_url: "http://localhost:11434/v1".to_string(),
            chat_completions_enabled: Some(true),
            ..UpstreamSource::default()
        };

        assert_eq!(source.profile_type, UpstreamProfileType::OpenaiCompatible);
        assert_eq!(source.base_url, "http://localhost:11434/v1");
        assert_eq!(source.chat_completions_enabled, Some(true));
    }
}
