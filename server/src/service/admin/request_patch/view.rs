use serde::Serialize;

use cyder_database::request_patch::{
    RequestPatchRule as PersistedRequestPatchRule,
    RequestPatchVariant as PersistedRequestPatchVariant,
    RequestPatchVariantAggregate as PersistedRequestPatchVariantAggregate,
};
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelParameterViolation, ChannelType},
    enums::{RequestPatchOperation, RequestPatchPlacement},
    request_patch::{CatalogRequestPatchVariant, RequestPatchApplicability},
};

#[derive(Debug, Clone, Serialize)]
pub struct RequestPatchAdminVariant {
    pub id: i64,
    pub provider_id: i64,
    pub request_contract: ApiRequestContractId,
    pub model_id: Option<i64>,
    pub current_version_id: i64,
    pub current_suffix: Option<String>,
    pub revision: i64,
    pub is_enabled: bool,
    pub expose_in_models: bool,
    pub applicability: RequestPatchApplicability,
    pub parameter_violations: Vec<ChannelParameterViolation>,
    pub deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RequestPatchAdminRule {
    pub version_id: i64,
    pub ordinal: u16,
    pub placement: RequestPatchPlacement,
    pub target: String,
    pub operation: RequestPatchOperation,
    /// Original normalized JSON text is returned unchanged; Manager does not
    /// reinterpret or translate rules when a Provider changes channel type.
    pub value_json: Option<String>,
    pub description: Option<String>,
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
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestPatchAdminVariantAggregate {
    pub variant: RequestPatchAdminVariant,
    pub rules: Vec<RequestPatchAdminRule>,
}

impl RequestPatchAdminVariantAggregate {
    pub(crate) fn from_persisted(
        aggregate: PersistedRequestPatchVariantAggregate,
        channel_type: ChannelType,
    ) -> Self {
        let catalog: CatalogRequestPatchVariant =
            crate::service::cache::types::catalog_request_patch_variant(aggregate.clone());
        let applicability = catalog.applicability(channel_type);
        let parameter_violations = catalog.parameter_violations(channel_type);
        let variant = aggregate.variant;
        Self {
            variant: RequestPatchAdminVariant::from_persisted(
                variant,
                applicability,
                parameter_violations,
            ),
            rules: aggregate.rules.into_iter().map(Into::into).collect(),
        }
    }
}

impl RequestPatchAdminVariant {
    fn from_persisted(
        variant: PersistedRequestPatchVariant,
        applicability: RequestPatchApplicability,
        parameter_violations: Vec<ChannelParameterViolation>,
    ) -> Self {
        Self {
            id: variant.id,
            provider_id: variant.provider_id,
            request_contract: variant.request_contract,
            model_id: variant.model_id,
            current_version_id: variant.current_version_id,
            current_suffix: variant.current_suffix,
            revision: variant.revision,
            is_enabled: variant.is_enabled,
            expose_in_models: variant.expose_in_models,
            applicability,
            parameter_violations,
            deleted_at: variant.deleted_at,
            created_at: variant.created_at,
            updated_at: variant.updated_at,
        }
    }
}
