use bincode::{Decode, Encode};
use serde::{Deserialize, Serialize};

use crate::schema::enum_def::{RequestPatchOperation, RequestPatchPlacement};

/// Immutable Source-bound Variant snapshot carried by the shared catalog.
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CatalogRequestPatchVariant {
    pub id: i64,
    pub source_id: i64,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub enabled: bool,
    pub expose_in_models: bool,
    pub rules: Vec<CatalogRequestPatchRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub enum RequestPatchVariantOrigin {
    SourceBase,
    ModelBase,
    SourceSuffix,
    ModelSuffix,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RequestPatchSource {
    Variant {
        variant_id: i64,
        origin: RequestPatchVariantOrigin,
    },
}

impl RequestPatchSource {
    pub fn rule_id(&self) -> Option<i64> {
        match self {
            Self::Variant { .. } => None,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Variant { variant_id, origin } => {
                format!("request patch Variant {variant_id} ({origin:?})")
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub enum RequestPatchExplainStatus {
    Effective,
    Overridden,
    Conflicted,
    Masked,
    Dormant,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub enum RequestPatchTargetRelation {
    Equal,
    LowerAncestorOfHigher,
    LowerDescendantOfHigher,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CatalogRequestPatchRule {
    pub id: i64,
    pub variant_id: i64,
    pub placement: RequestPatchPlacement,
    pub target: String,
    pub operation: RequestPatchOperation,
    pub value_json: Option<String>,
    pub description: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct ResolvedRequestPatch {
    pub placement: RequestPatchPlacement,
    pub target: String,
    pub operation: RequestPatchOperation,
    pub value_json: Option<String>,
    pub source_variant_id: i64,
    pub source_rule_id: i64,
    pub source_origin: RequestPatchVariantOrigin,
    pub overridden_rule_ids: Vec<i64>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct RuntimeResolvedRequestPatch {
    pub placement: RequestPatchPlacement,
    pub target: String,
    pub operation: RequestPatchOperation,
    pub value_json: Option<String>,
    pub source: RequestPatchSource,
    pub source_rule_id: Option<i64>,
    pub source_origin: Option<RequestPatchVariantOrigin>,
    pub overridden_rule_ids: Vec<i64>,
    pub overridden_sources: Vec<RequestPatchSource>,
    pub description: Option<String>,
}

impl RuntimeResolvedRequestPatch {
    pub fn source_label(&self) -> String {
        self.source.label()
    }
}

impl From<ResolvedRequestPatch> for RuntimeResolvedRequestPatch {
    fn from(rule: ResolvedRequestPatch) -> Self {
        let source = RequestPatchSource::Variant {
            variant_id: rule.source_variant_id,
            origin: rule.source_origin.clone(),
        };
        let overridden_sources = Vec::new();

        Self {
            placement: rule.placement,
            target: rule.target,
            operation: rule.operation,
            value_json: rule.value_json,
            source_rule_id: Some(rule.source_rule_id),
            source_origin: Some(rule.source_origin),
            source,
            overridden_rule_ids: rule.overridden_rule_ids,
            overridden_sources,
            description: rule.description,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct RuntimeRequestPatchConflict {
    pub placement: RequestPatchPlacement,
    pub lower_priority_source: RequestPatchSource,
    pub lower_priority_rule_id: i64,
    pub higher_priority_source: RequestPatchSource,
    pub higher_priority_rule_id: i64,
    pub lower_priority_target: String,
    pub higher_priority_target: String,
    pub target_relation: RequestPatchTargetRelation,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct RequestPatchConflict {
    pub lower_priority_variant_id: i64,
    pub lower_priority_rule_id: i64,
    pub higher_priority_variant_id: i64,
    pub higher_priority_rule_id: i64,
    pub lower_priority_origin: RequestPatchVariantOrigin,
    pub higher_priority_origin: RequestPatchVariantOrigin,
    pub placement: RequestPatchPlacement,
    pub lower_priority_target: String,
    pub higher_priority_target: String,
    pub target_relation: RequestPatchTargetRelation,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct RequestPatchExplainEntry {
    pub rule: CatalogRequestPatchRule,
    pub origin: RequestPatchVariantOrigin,
    pub status: RequestPatchExplainStatus,
    pub effective_rule_id: Option<i64>,
    pub conflict_with_rule_ids: Vec<i64>,
    pub message: Option<String>,
}
