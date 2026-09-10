use bincode::{Decode, Encode};
use serde::{Deserialize, Serialize};

use crate::enums::{RequestPatchOperation, RequestPatchPlacement};
use crate::logical_model::LogicalPublicNameImpactV1;

use super::versioned::RequestPatchRuleIdentity;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestPatchPublicNameMutationClass {
    FamilyUnchanged,
    PureAddition,
    Destructive,
}

pub fn classify_request_patch_public_name_mutation(
    impact: &LogicalPublicNameImpactV1,
) -> RequestPatchPublicNameMutationClass {
    if !impact.families_changed() {
        RequestPatchPublicNameMutationClass::FamilyUnchanged
    } else if impact.removed_entries().is_empty() {
        RequestPatchPublicNameMutationClass::PureAddition
    } else {
        RequestPatchPublicNameMutationClass::Destructive
    }
}

/// Immutable Source-bound Variant snapshot carried by the shared catalog.
#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct CatalogRequestPatchVariant {
    pub id: i64,
    pub version_id: i64,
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

/// Identity reservation selected for one Source/Model suffix pair.
///
/// This contract deliberately ignores rules, exposure, and runtime Source state.
/// It is shared by Request Patch evaluation and Logical public-name governance so
/// the Model tombstone rule has exactly one implementation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub enum RequestPatchSuffixIdentity {
    Absent,
    Source { variant_id: i64 },
    Model { variant_id: i64 },
    ModelTombstone { variant_id: i64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestPatchSuffixLayerIdentity {
    pub variant_id: i64,
    pub enabled: bool,
}

impl From<&CatalogRequestPatchVariant> for RequestPatchSuffixLayerIdentity {
    fn from(variant: &CatalogRequestPatchVariant) -> Self {
        Self {
            variant_id: variant.id,
            enabled: variant.enabled,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RequestPatchSource {
    Variant {
        variant_id: i64,
        version_id: i64,
        origin: RequestPatchVariantOrigin,
    },
}

impl RequestPatchSource {
    pub fn label(&self) -> String {
        match self {
            Self::Variant {
                variant_id,
                version_id,
                origin,
            } => {
                format!("request patch Variant {variant_id} Version {version_id} ({origin:?})")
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
    pub variant_id: i64,
    pub version_id: i64,
    pub ordinal: u16,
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
    pub source_version_id: i64,
    pub source_rule_ordinal: u16,
    pub source_origin: RequestPatchVariantOrigin,
    pub overridden_rules: Vec<RequestPatchRuleIdentity>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct RuntimeResolvedRequestPatch {
    pub placement: RequestPatchPlacement,
    pub target: String,
    pub operation: RequestPatchOperation,
    pub value_json: Option<String>,
    pub source: RequestPatchSource,
    pub source_rule_ordinal: Option<u16>,
    pub source_origin: Option<RequestPatchVariantOrigin>,
    pub overridden_rules: Vec<RequestPatchRuleIdentity>,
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
            version_id: rule.source_version_id,
            origin: rule.source_origin.clone(),
        };
        let overridden_sources = Vec::new();

        Self {
            placement: rule.placement,
            target: rule.target,
            operation: rule.operation,
            value_json: rule.value_json,
            source_rule_ordinal: Some(rule.source_rule_ordinal),
            source_origin: Some(rule.source_origin),
            source,
            overridden_rules: rule.overridden_rules,
            overridden_sources,
            description: rule.description,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct RuntimeRequestPatchConflict {
    pub placement: RequestPatchPlacement,
    pub lower_priority_source: RequestPatchSource,
    pub lower_priority_rule_ordinal: u16,
    pub higher_priority_source: RequestPatchSource,
    pub higher_priority_rule_ordinal: u16,
    pub lower_priority_target: String,
    pub higher_priority_target: String,
    pub target_relation: RequestPatchTargetRelation,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Encode, Decode, PartialEq, Eq)]
pub struct RequestPatchConflict {
    pub lower_priority_variant_id: i64,
    pub lower_priority_version_id: i64,
    pub lower_priority_rule_ordinal: u16,
    pub higher_priority_variant_id: i64,
    pub higher_priority_version_id: i64,
    pub higher_priority_rule_ordinal: u16,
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
    pub effective_rule: Option<RequestPatchRuleIdentity>,
    pub conflict_with_rules: Vec<RequestPatchRuleIdentity>,
    pub message: Option<String>,
}
