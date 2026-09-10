use serde::Serialize;

use {
    cyder_database::request_patch::{
        RequestPatchPreviewConflict as PersistedRequestPatchPreviewConflict,
        RequestPatchPublicNameMutationPreview as PersistedPublicNameMutationPreview,
        RequestPatchRule as PersistedRequestPatchRule,
        RequestPatchVariant as PersistedRequestPatchVariant,
        RequestPatchVariantAggregate as PersistedRequestPatchVariantAggregate,
        RequestPatchVariantPreview as PersistedRequestPatchVariantPreview,
    },
    cyder_domain::enums::{RequestPatchOperation, RequestPatchPlacement},
};

#[derive(Debug, Clone, Serialize)]
pub struct RequestPatchAdminVariant {
    pub id: i64,
    pub source_id: i64,
    pub model_id: Option<i64>,
    pub current_version_id: i64,
    pub current_suffix: Option<String>,
    pub revision: i64,
    pub is_enabled: bool,
    pub expose_in_models: bool,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestPatchAdminPublicNameMutationPreview {
    pub operation: cyder_database::request_patch::RequestPatchPublicNameMutationOperation,
    pub classification: cyder_domain::request_patch::RequestPatchPublicNameMutationClass,
    pub impact: cyder_domain::logical_model::LogicalPublicNameImpactV1,
    pub state_fingerprint: cyder_domain::logical_model::LogicalPublicNameImpactFingerprint,
}

impl From<PersistedPublicNameMutationPreview> for RequestPatchAdminPublicNameMutationPreview {
    fn from(preview: PersistedPublicNameMutationPreview) -> Self {
        Self {
            operation: preview.operation,
            classification: preview.classification,
            impact: preview.impact,
            state_fingerprint: preview.state_fingerprint,
        }
    }
}

impl From<PersistedRequestPatchVariant> for RequestPatchAdminVariant {
    fn from(variant: PersistedRequestPatchVariant) -> Self {
        Self {
            id: variant.id,
            source_id: variant.source_id,
            model_id: variant.model_id,
            current_version_id: variant.current_version_id,
            current_suffix: variant.current_suffix,
            revision: variant.revision,
            is_enabled: variant.is_enabled,
            expose_in_models: variant.expose_in_models,
            deleted_at: variant.deleted_at,
            created_at: variant.created_at,
            updated_at: variant.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestPatchAdminRule {
    pub version_id: i64,
    pub ordinal: u16,
    pub placement: RequestPatchPlacement,
    pub target: String,
    pub operation: RequestPatchOperation,
    pub value_json: Option<String>,
    pub description: Option<String>,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl From<PersistedRequestPatchRule> for RequestPatchAdminRule {
    fn from(rule: PersistedRequestPatchRule) -> Self {
        Self {
            version_id: rule.version_id,
            ordinal: rule.ordinal,
            placement: rule.placement,
            target: rule.target,
            operation: rule.operation,
            value_json: rule.value_json,
            description: rule.description,
            deleted_at: rule.deleted_at,
            created_at: rule.created_at,
            updated_at: rule.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestPatchAdminVariantAggregate {
    pub variant: RequestPatchAdminVariant,
    pub rules: Vec<RequestPatchAdminRule>,
}

impl From<PersistedRequestPatchVariantAggregate> for RequestPatchAdminVariantAggregate {
    fn from(aggregate: PersistedRequestPatchVariantAggregate) -> Self {
        Self {
            variant: aggregate.variant.into(),
            rules: aggregate.rules.into_iter().map(Into::into).collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestPatchAdminPreviewConflict {
    pub existing_variant_id: i64,
    pub existing_model_id: Option<i64>,
    pub existing_suffix: Option<String>,
    pub placement: RequestPatchPlacement,
    pub candidate_target: String,
    pub existing_target: String,
    pub reason: String,
}

impl From<PersistedRequestPatchPreviewConflict> for RequestPatchAdminPreviewConflict {
    fn from(conflict: PersistedRequestPatchPreviewConflict) -> Self {
        Self {
            existing_variant_id: conflict.existing_variant_id,
            existing_model_id: conflict.existing_model_id,
            existing_suffix: conflict.existing_suffix,
            placement: conflict.placement,
            candidate_target: conflict.candidate_target,
            existing_target: conflict.existing_target,
            reason: conflict.reason,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestPatchAdminVariantPreview {
    pub suffix: Option<String>,
    pub rule_count: usize,
    pub conflicts: Vec<RequestPatchAdminPreviewConflict>,
    pub affected_model_count: usize,
    pub valid: bool,
    pub failure_reason: Option<String>,
}

impl From<PersistedRequestPatchVariantPreview> for RequestPatchAdminVariantPreview {
    fn from(preview: PersistedRequestPatchVariantPreview) -> Self {
        Self {
            suffix: preview.suffix,
            rule_count: preview.rule_count,
            conflicts: preview.conflicts.into_iter().map(Into::into).collect(),
            affected_model_count: preview.affected_model_count,
            valid: preview.valid,
            failure_reason: preview.failure_reason,
        }
    }
}
