use serde::{Deserialize, Serialize};

use crate::enums::{BillingMode, ModelKind};

/// Provider-scoped model identity used by administration and gateway execution.
///
/// Logical models, routing candidates, and fallback plans are intentionally not
/// part of this aggregate.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Model {
    pub id: i64,
    pub provider_id: i64,
    pub current_version_id: i64,
    pub revision: i64,
    #[serde(rename = "public_name")]
    pub model_name: String,
    #[serde(rename = "upstream_model_name")]
    pub real_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub source_selection_mode: String,
    pub billing_mode: BillingMode,
    pub deleted_at: Option<i64>,
    pub is_enabled: bool,
    #[serde(rename = "direct_access_enabled")]
    pub is_direct_access_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelSummaryItem {
    pub id: i64,
    pub provider_id: i64,
    pub current_version_id: i64,
    pub revision: i64,
    pub provider_key: String,
    pub provider_name: String,
    #[serde(rename = "public_name")]
    pub model_name: String,
    #[serde(rename = "upstream_model_name")]
    pub real_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub source_selection_mode: String,
    pub billing_mode: BillingMode,
    pub is_enabled: bool,
    #[serde(rename = "direct_access_enabled")]
    pub is_direct_access_enabled: bool,
}
