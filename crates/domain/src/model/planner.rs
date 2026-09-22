use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    channel::ChannelApiIdentity,
    enums::RequestOperation,
    logical_model::capability::VersionedCapabilityLogicalModel,
    model_diagnostics::{DiagnosticCaseId, diagnostic_case},
    request_evidence::{DiagnosticApiSelectionProof, DiagnosticSelectionException},
};

use super::{
    LogicalCapabilityPolicy, ModelCapability, ModelCapabilitySet, VersionedCapabilityModel,
    evaluate_logical_capabilities,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityProviderSnapshot {
    pub id: i64,
    pub version_id: i64,
    pub provider_key: String,
    pub is_enabled: bool,
    pub enabled_apis: BTreeSet<ChannelApiIdentity>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityCatalogSnapshot {
    pub providers: Vec<CapabilityProviderSnapshot>,
    pub models: Vec<VersionedCapabilityModel>,
    pub logical_models: Vec<VersionedCapabilityLogicalModel>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestedCapabilityModel {
    Direct {
        provider_key: String,
        public_name: String,
    },
    Logical {
        public_name: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostedImageToolRequest {
    None,
    Default,
    ExplicitPhysicalName(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityExecutionRequest {
    pub requested: RequestedCapabilityModel,
    pub operation: RequestOperation,
    pub api: ChannelApiIdentity,
    pub hosted_image_tool: HostedImageToolRequest,
    /// True when the final materialized conversation request can produce images.
    pub image_output_intent: bool,
    pub allowed_physical_model_ids: BTreeSet<i64>,
    pub allowed_logical_model_ids: BTreeSet<i64>,
}

/// Trusted Manager diagnostics target a saved physical model by immutable ID
/// and version. Logical ACLs are intentionally absent: both the primary model
/// and an optional hosted tool must pass the consuming API key's physical ACL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticCapabilityExecutionRequest {
    pub proof: DiagnosticApiSelectionProof,
    pub hosted_image_tool: HostedImageToolRequest,
    pub image_output_intent: bool,
    pub allowed_physical_model_ids: BTreeSet<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FrozenCapabilityModel {
    pub model_id: i64,
    pub model_version_id: i64,
    pub provider_id: i64,
    pub public_name: String,
    pub upstream_model_name: String,
    pub capabilities: ModelCapabilitySet,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FrozenLogicalModel {
    pub logical_model_id: i64,
    pub logical_model_version_id: i64,
    pub public_name: String,
    pub capability_policy: LogicalCapabilityPolicy,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CapabilityExecutionPlan {
    pub provider_id: i64,
    pub provider_version_id: i64,
    pub api: ChannelApiIdentity,
    pub operation: RequestOperation,
    pub logical: Option<FrozenLogicalModel>,
    pub primary: FrozenCapabilityModel,
    pub hosted_image_tool: Option<FrozenCapabilityModel>,
    pub requires_image_resources: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CapabilityDirectoryEntry {
    pub namespace: CapabilityDirectoryNamespace,
    pub public_name: String,
    pub provider_id: i64,
    pub model_id: i64,
    pub effective_capabilities: ModelCapabilitySet,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CapabilityDirectoryNamespace {
    Physical,
    Logical,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CapabilityPlanningError {
    #[error("requested model is unavailable")]
    ModelUnavailable,
    #[error("requested operation is not implemented by the selected Channel API")]
    ApiOperationUnavailable,
    #[error("requested model does not expose the operation capability")]
    CapabilityUnavailable,
    #[error("API key ACL does not permit the model")]
    AccessDenied,
    #[error("hosted image tool name must be an exact physical name in the same Provider")]
    InvalidHostedToolName,
    #[error("hosted image tool is unavailable")]
    HostedToolUnavailable,
    #[error("catalog ownership or version graph is inconsistent")]
    CatalogInvariant,
}

impl CapabilityCatalogSnapshot {
    pub fn plan(
        &self,
        request: &CapabilityExecutionRequest,
    ) -> Result<CapabilityExecutionPlan, CapabilityPlanningError> {
        let (provider, primary, logical, effective) = self.resolve_primary(&request.requested)?;
        if !provider.is_enabled || !provider.enabled_apis.contains(&request.api) {
            return Err(CapabilityPlanningError::ApiOperationUnavailable);
        }
        let api = request
            .api
            .definition()
            .map_err(|_| CapabilityPlanningError::ApiOperationUnavailable)?;
        if !api.implements_operation(request.operation) {
            return Err(CapabilityPlanningError::ApiOperationUnavailable);
        }
        let capability = ModelCapability::for_operation(request.operation)
            .ok_or(CapabilityPlanningError::CapabilityUnavailable)?;
        if !effective.contains(capability) {
            return Err(CapabilityPlanningError::CapabilityUnavailable);
        }
        match &request.requested {
            RequestedCapabilityModel::Direct { .. }
                if !request
                    .allowed_physical_model_ids
                    .contains(&primary.root.id) =>
            {
                return Err(CapabilityPlanningError::AccessDenied);
            }
            RequestedCapabilityModel::Logical { .. }
                if logical.as_ref().is_none_or(|value| {
                    !request
                        .allowed_logical_model_ids
                        .contains(&value.logical_model_id)
                }) =>
            {
                return Err(CapabilityPlanningError::AccessDenied);
            }
            _ => {}
        }
        if (request.image_output_intent
            || !matches!(request.hosted_image_tool, HostedImageToolRequest::None))
            && !effective.contains(ModelCapability::ConversationImageOutput)
        {
            return Err(CapabilityPlanningError::CapabilityUnavailable);
        }
        let hosted_image_tool =
            self.resolve_tool(provider.id, primary, &request.hosted_image_tool)?;
        if hosted_image_tool
            .is_some_and(|tool| !request.allowed_physical_model_ids.contains(&tool.root.id))
        {
            return Err(CapabilityPlanningError::AccessDenied);
        }
        Ok(CapabilityExecutionPlan {
            provider_id: provider.id,
            provider_version_id: provider.version_id,
            api: request.api,
            operation: request.operation,
            logical,
            primary: freeze(primary),
            hosted_image_tool: hosted_image_tool.map(freeze),
            requires_image_resources: matches!(
                request.operation,
                RequestOperation::ImageGeneration | RequestOperation::ImageEdit
            ) || request.image_output_intent
                || !matches!(request.hosted_image_tool, HostedImageToolRequest::None),
        })
    }

    pub fn plan_diagnostic_physical(
        &self,
        request: &DiagnosticCapabilityExecutionRequest,
    ) -> Result<CapabilityExecutionPlan, CapabilityPlanningError> {
        let identity = request.proof.identity();
        let provider = self
            .providers
            .iter()
            .find(|value| {
                value.id == identity.provider_id()
                    && value.version_id == identity.provider_version_id()
            })
            .ok_or(CapabilityPlanningError::ModelUnavailable)?;
        let primary = self
            .models
            .iter()
            .find(|value| {
                value.root.id == identity.model_id()
                    && value.current.id == identity.model_version_id()
                    && value.root.provider_id == provider.id
                    && value.root.deleted_at.is_none()
            })
            .ok_or(CapabilityPlanningError::ModelUnavailable)?;
        primary
            .validate()
            .map_err(|_| CapabilityPlanningError::CatalogInvariant)?;
        if provider.is_enabled != request.proof.provider_enabled()
            || primary.current.is_enabled != request.proof.model_enabled()
            || primary.current.direct_access_enabled != request.proof.direct_access_enabled()
        {
            return Err(CapabilityPlanningError::CatalogInvariant);
        }
        if !provider.is_enabled
            && !request
                .proof
                .allows(DiagnosticSelectionException::DisabledProvider)
        {
            return Err(CapabilityPlanningError::ApiOperationUnavailable);
        }
        if !primary.current.is_enabled
            && !request
                .proof
                .allows(DiagnosticSelectionException::DisabledModel)
        {
            return Err(CapabilityPlanningError::ModelUnavailable);
        }
        if !primary.current.direct_access_enabled
            && !request
                .proof
                .allows(DiagnosticSelectionException::DirectAccessDisabled)
        {
            return Err(CapabilityPlanningError::ModelUnavailable);
        }
        if !provider.enabled_apis.contains(&identity.api())
            && !request
                .proof
                .allows(DiagnosticSelectionException::DisabledApi)
        {
            return Err(CapabilityPlanningError::ApiOperationUnavailable);
        }
        let api = identity
            .api()
            .definition()
            .map_err(|_| CapabilityPlanningError::ApiOperationUnavailable)?;
        if !api.implements_operation(request.proof.operation())
            || (request.proof.is_stream() && !api.supports_streaming)
        {
            return Err(CapabilityPlanningError::ApiOperationUnavailable);
        }
        let case = diagnostic_case(request.proof.case_id());
        let capability_available = if case.id == DiagnosticCaseId::HostedImageTool {
            primary
                .current
                .capabilities
                .contains(ModelCapability::Conversation)
                && primary
                    .current
                    .capabilities
                    .contains(ModelCapability::ConversationImageOutput)
        } else {
            primary
                .current
                .capabilities
                .contains(case.required_capability)
        };
        if !capability_available {
            return Err(CapabilityPlanningError::CapabilityUnavailable);
        }
        if !request
            .allowed_physical_model_ids
            .contains(&primary.root.id)
        {
            return Err(CapabilityPlanningError::AccessDenied);
        }
        if (request.image_output_intent
            || !matches!(request.hosted_image_tool, HostedImageToolRequest::None))
            && !primary
                .current
                .capabilities
                .contains(ModelCapability::ConversationImageOutput)
        {
            return Err(CapabilityPlanningError::CapabilityUnavailable);
        }
        let hosted_image_tool =
            self.resolve_tool(provider.id, primary, &request.hosted_image_tool)?;
        if hosted_image_tool
            .is_some_and(|tool| !request.allowed_physical_model_ids.contains(&tool.root.id))
        {
            return Err(CapabilityPlanningError::AccessDenied);
        }
        Ok(CapabilityExecutionPlan {
            provider_id: provider.id,
            provider_version_id: provider.version_id,
            api: identity.api(),
            operation: request.proof.operation(),
            logical: None,
            primary: freeze(primary),
            hosted_image_tool: hosted_image_tool.map(freeze),
            requires_image_resources: matches!(
                request.proof.operation(),
                RequestOperation::ImageGeneration | RequestOperation::ImageEdit
            ) || request.image_output_intent
                || !matches!(request.hosted_image_tool, HostedImageToolRequest::None),
        })
    }

    pub fn directory(
        &self,
        api: ChannelApiIdentity,
        allowed_physical_model_ids: &BTreeSet<i64>,
        allowed_logical_model_ids: &BTreeSet<i64>,
    ) -> Vec<CapabilityDirectoryEntry> {
        let Ok(api_definition) = api.definition() else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        for model in &self.models {
            let Some(provider) = self
                .providers
                .iter()
                .find(|value| value.id == model.root.provider_id)
            else {
                continue;
            };
            if provider.is_enabled
                && provider.enabled_apis.contains(&api)
                && model.root.deleted_at.is_none()
                && model.current.is_enabled
                && model.current.direct_access_enabled
                && allowed_physical_model_ids.contains(&model.root.id)
            {
                let effective =
                    executable_capabilities(&model.current.capabilities, api_definition);
                if !effective.is_empty() {
                    entries.push(CapabilityDirectoryEntry {
                        namespace: CapabilityDirectoryNamespace::Physical,
                        public_name: format!(
                            "{}/{}",
                            provider.provider_key, model.current.public_name
                        ),
                        provider_id: provider.id,
                        model_id: model.root.id,
                        effective_capabilities: effective,
                    });
                }
            }
        }
        for logical in &self.logical_models {
            let Some(target) = self
                .models
                .iter()
                .find(|value| value.root.id == logical.current.target_model_id)
            else {
                continue;
            };
            let Some(provider) = self
                .providers
                .iter()
                .find(|value| value.id == target.root.provider_id)
            else {
                continue;
            };
            if logical.root.deleted_at.is_none()
                && logical.current.is_enabled
                && provider.is_enabled
                && provider.enabled_apis.contains(&api)
                && allowed_logical_model_ids.contains(&logical.root.id)
            {
                let logical_caps = evaluate_logical_capabilities(
                    &target.current.capabilities,
                    &logical.current.capability_policy,
                )
                .effective_capabilities;
                let effective = executable_capabilities(&logical_caps, api_definition);
                if !effective.is_empty() {
                    entries.push(CapabilityDirectoryEntry {
                        namespace: CapabilityDirectoryNamespace::Logical,
                        public_name: logical.current.public_name.clone(),
                        provider_id: provider.id,
                        model_id: target.root.id,
                        effective_capabilities: effective,
                    });
                }
            }
        }
        entries.sort_by(|left, right| left.public_name.cmp(&right.public_name));
        entries
    }

    fn resolve_primary(
        &self,
        requested: &RequestedCapabilityModel,
    ) -> Result<
        (
            &CapabilityProviderSnapshot,
            &VersionedCapabilityModel,
            Option<FrozenLogicalModel>,
            ModelCapabilitySet,
        ),
        CapabilityPlanningError,
    > {
        match requested {
            RequestedCapabilityModel::Direct {
                provider_key,
                public_name,
            } => {
                let provider = self
                    .providers
                    .iter()
                    .find(|value| value.provider_key == *provider_key)
                    .ok_or(CapabilityPlanningError::ModelUnavailable)?;
                let model = self
                    .models
                    .iter()
                    .find(|value| {
                        value.root.provider_id == provider.id
                            && value.current.public_name == *public_name
                            && value.root.deleted_at.is_none()
                            && value.current.is_enabled
                            && value.current.direct_access_enabled
                    })
                    .ok_or(CapabilityPlanningError::ModelUnavailable)?;
                model
                    .validate()
                    .map_err(|_| CapabilityPlanningError::CatalogInvariant)?;
                Ok((provider, model, None, model.current.capabilities.clone()))
            }
            RequestedCapabilityModel::Logical { public_name } => {
                let logical = self
                    .logical_models
                    .iter()
                    .find(|value| {
                        value.current.public_name == *public_name
                            && value.root.deleted_at.is_none()
                            && value.current.is_enabled
                    })
                    .ok_or(CapabilityPlanningError::ModelUnavailable)?;
                let target = self
                    .models
                    .iter()
                    .find(|value| {
                        value.root.id == logical.current.target_model_id
                            && value.root.deleted_at.is_none()
                            && value.current.is_enabled
                    })
                    .ok_or(CapabilityPlanningError::ModelUnavailable)?;
                logical
                    .validate(target)
                    .map_err(|_| CapabilityPlanningError::CatalogInvariant)?;
                let provider = self
                    .providers
                    .iter()
                    .find(|value| value.id == target.root.provider_id)
                    .ok_or(CapabilityPlanningError::CatalogInvariant)?;
                let effective = logical
                    .evaluate_capabilities(target)
                    .map_err(|_| CapabilityPlanningError::CatalogInvariant)?
                    .effective_capabilities;
                Ok((
                    provider,
                    target,
                    Some(FrozenLogicalModel {
                        logical_model_id: logical.root.id,
                        logical_model_version_id: logical.current.id,
                        public_name: logical.current.public_name.clone(),
                        capability_policy: logical.current.capability_policy.clone(),
                    }),
                    effective,
                ))
            }
        }
    }

    fn resolve_tool(
        &self,
        provider_id: i64,
        primary: &VersionedCapabilityModel,
        request: &HostedImageToolRequest,
    ) -> Result<Option<&VersionedCapabilityModel>, CapabilityPlanningError> {
        let requested_id = match request {
            HostedImageToolRequest::None => return Ok(None),
            HostedImageToolRequest::Default => primary.current.default_image_tool_model_id,
            HostedImageToolRequest::ExplicitPhysicalName(name) => {
                if name.contains('/')
                    || name.contains('@')
                    || name.trim() != name
                    || name.is_empty()
                {
                    return Err(CapabilityPlanningError::InvalidHostedToolName);
                }
                return self
                    .models
                    .iter()
                    .find(|value| {
                        value.root.provider_id == provider_id
                            && value.current.public_name == *name
                            && value.root.deleted_at.is_none()
                            && value.current.is_enabled
                            && value.can_participate_as_hosted_image_tool()
                    })
                    .map(Some)
                    .ok_or(CapabilityPlanningError::HostedToolUnavailable);
            }
        };
        let Some(requested_id) = requested_id else {
            return Err(CapabilityPlanningError::HostedToolUnavailable);
        };
        self.models
            .iter()
            .find(|value| {
                value.root.id == requested_id
                    && value.root.provider_id == provider_id
                    && value.root.deleted_at.is_none()
                    && value.current.is_enabled
                    && value.can_participate_as_hosted_image_tool()
            })
            .map(Some)
            .ok_or(CapabilityPlanningError::HostedToolUnavailable)
    }
}

fn executable_capabilities(
    capabilities: &ModelCapabilitySet,
    api: &crate::channel::ChannelApiDefinition,
) -> ModelCapabilitySet {
    ModelCapabilitySet::try_from_vec(
        capabilities
            .iter()
            .filter(|capability| {
                RequestOperation::EXECUTION_ALL.iter().any(|operation| {
                    ModelCapability::for_operation(*operation) == Some(*capability)
                        && api.implements_operation(*operation)
                })
            })
            .collect(),
    )
    .expect("filtered capability set stays unique and bounded")
}

fn freeze(model: &VersionedCapabilityModel) -> FrozenCapabilityModel {
    FrozenCapabilityModel {
        model_id: model.root.id,
        model_version_id: model.current.id,
        provider_id: model.root.provider_id,
        public_name: model.current.public_name.clone(),
        upstream_model_name: model.current.upstream_model_name.clone(),
        capabilities: model.current.capabilities.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        channel::{
            CHANNEL_RULES_VERSION, ChannelApiId, ChannelType, FrozenChannelApiIdentity,
            FrozenChannelApiIdentityInput, GenerationApiPolicy,
        },
        logical_model::capability::{CapabilityLogicalModelRoot, CapabilityLogicalModelVersion},
        model::{CapabilityModelRoot, CapabilityModelVersion},
        model_diagnostics::{DiagnosticCaseId, DiagnosticEntryKind},
        request_evidence::{DiagnosticApiSelectionProof, FrozenGenerationApiPolicy},
    };

    fn model(
        id: i64,
        provider_id: i64,
        name: &str,
        capabilities: &[ModelCapability],
        direct: bool,
    ) -> VersionedCapabilityModel {
        VersionedCapabilityModel {
            root: CapabilityModelRoot {
                id,
                provider_id,
                current_version_id: id + 100,
                current_public_name: name.into(),
                revision: 0,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: CapabilityModelVersion {
                id: id + 100,
                model_id: id,
                provider_id,
                version_no: 1,
                public_name: name.into(),
                upstream_model_name: format!("upstream-{name}"),
                is_enabled: true,
                direct_access_enabled: direct,
                capabilities: ModelCapabilitySet::try_from_vec(capabilities.to_vec()).unwrap(),
                default_image_tool_model_id: None,
                created_at: 1,
            },
        }
    }

    fn catalog() -> CapabilityCatalogSnapshot {
        let api = ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::GenerateContent,
        };
        let mut primary = model(
            10,
            1,
            "main",
            &[
                ModelCapability::Conversation,
                ModelCapability::ConversationImageOutput,
                ModelCapability::ImageGeneration,
            ],
            true,
        );
        primary.current.default_image_tool_model_id = Some(20);
        let tool = model(20, 1, "tool", &[ModelCapability::HostedImageTool], false);
        let foreign = model(30, 2, "tool", &[ModelCapability::HostedImageTool], false);
        let logical = VersionedCapabilityLogicalModel {
            root: CapabilityLogicalModelRoot {
                id: 40,
                current_version_id: 140,
                current_public_name: "logical".into(),
                description: None,
                revision: 0,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: CapabilityLogicalModelVersion {
                id: 140,
                logical_model_id: 40,
                version_no: 1,
                public_name: "logical".into(),
                target_model_id: 10,
                is_enabled: true,
                capability_policy: LogicalCapabilityPolicy::FollowTarget,
                created_at: 1,
            },
        };
        CapabilityCatalogSnapshot {
            providers: vec![
                CapabilityProviderSnapshot {
                    id: 1,
                    version_id: 101,
                    provider_key: "p".into(),
                    is_enabled: true,
                    enabled_apis: [api].into(),
                },
                CapabilityProviderSnapshot {
                    id: 2,
                    version_id: 102,
                    provider_key: "other".into(),
                    is_enabled: true,
                    enabled_apis: [api].into(),
                },
            ],
            models: vec![primary, tool, foreign],
            logical_models: vec![logical],
        }
    }

    #[test]
    fn logical_and_direct_plans_freeze_versions_and_independently_acl_the_tool() {
        let catalog = catalog();
        let api = ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::GenerateContent,
        };
        let request = CapabilityExecutionRequest {
            requested: RequestedCapabilityModel::Logical {
                public_name: "logical".into(),
            },
            operation: RequestOperation::ImageGeneration,
            api,
            hosted_image_tool: HostedImageToolRequest::Default,
            image_output_intent: false,
            allowed_physical_model_ids: [20].into(),
            allowed_logical_model_ids: [40].into(),
        };
        let plan = catalog.plan(&request).unwrap();
        assert!(plan.requires_image_resources);
        assert_eq!(
            (plan.primary.model_id, plan.primary.model_version_id),
            (10, 110)
        );
        assert_eq!(
            plan.hosted_image_tool
                .as_ref()
                .map(|value| (value.model_id, value.model_version_id)),
            Some((20, 120))
        );
        let mut denied = request;
        denied.allowed_physical_model_ids.remove(&20);
        assert_eq!(
            catalog.plan(&denied),
            Err(CapabilityPlanningError::AccessDenied)
        );
    }

    #[test]
    fn explicit_tool_is_exact_same_provider_physical_and_need_not_be_direct() {
        let catalog = catalog();
        let api = ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::GenerateContent,
        };
        let base = |name| CapabilityExecutionRequest {
            requested: RequestedCapabilityModel::Direct {
                provider_key: "p".into(),
                public_name: "main".into(),
            },
            operation: RequestOperation::Conversation,
            api,
            hosted_image_tool: HostedImageToolRequest::ExplicitPhysicalName(name),
            image_output_intent: true,
            allowed_physical_model_ids: [10, 20, 30].into(),
            allowed_logical_model_ids: BTreeSet::new(),
        };
        assert_eq!(
            catalog
                .plan(&base("tool".into()))
                .unwrap()
                .hosted_image_tool
                .unwrap()
                .model_id,
            20
        );
        assert_eq!(
            catalog.plan(&base("other/tool".into())),
            Err(CapabilityPlanningError::InvalidHostedToolName)
        );
        assert_eq!(
            catalog.plan(&base("tool@suffix".into())),
            Err(CapabilityPlanningError::InvalidHostedToolName)
        );
        assert_eq!(
            catalog.plan(&base("logical".into())),
            Err(CapabilityPlanningError::HostedToolUnavailable)
        );
    }

    #[test]
    fn cliproxyapi_native_images_and_hosted_tool_require_explicit_capability_owner_and_acl() {
        let mut catalog = catalog();
        let gemini_api = ChannelApiIdentity {
            channel_type: ChannelType::Cliproxyapi,
            api_id: ChannelApiId::GenerateContent,
        };
        let responses_api = ChannelApiIdentity {
            channel_type: ChannelType::Cliproxyapi,
            api_id: ChannelApiId::Responses,
        };
        catalog.providers[0].enabled_apis = [gemini_api, responses_api].into();

        let native = CapabilityExecutionRequest {
            requested: RequestedCapabilityModel::Direct {
                provider_key: "p".into(),
                public_name: "main".into(),
            },
            operation: RequestOperation::Conversation,
            api: gemini_api,
            hosted_image_tool: HostedImageToolRequest::None,
            image_output_intent: true,
            allowed_physical_model_ids: [10].into(),
            allowed_logical_model_ids: BTreeSet::new(),
        };
        assert!(catalog.plan(&native).unwrap().requires_image_resources);
        catalog.models[0].current.capabilities =
            ModelCapabilitySet::from_array([ModelCapability::Conversation]);
        assert_eq!(
            catalog.plan(&native),
            Err(CapabilityPlanningError::CapabilityUnavailable)
        );

        catalog.models[0].current.capabilities = ModelCapabilitySet::from_array([
            ModelCapability::Conversation,
            ModelCapability::ConversationImageOutput,
        ]);
        let hosted = CapabilityExecutionRequest {
            api: responses_api,
            hosted_image_tool: HostedImageToolRequest::Default,
            image_output_intent: false,
            allowed_physical_model_ids: [10, 20].into(),
            ..native.clone()
        };
        let plan = catalog.plan(&hosted).unwrap();
        let tool = plan.hosted_image_tool.unwrap();
        assert_eq!(
            (tool.provider_id, tool.model_id, tool.model_version_id),
            (1, 20, 120)
        );
        assert_eq!(tool.upstream_model_name, "upstream-tool");

        let mut denied = hosted.clone();
        denied.allowed_physical_model_ids.remove(&20);
        assert_eq!(
            catalog.plan(&denied),
            Err(CapabilityPlanningError::AccessDenied)
        );
        catalog.models[0].current.default_image_tool_model_id = Some(30);
        assert_eq!(
            catalog.plan(&hosted),
            Err(CapabilityPlanningError::HostedToolUnavailable)
        );
        catalog.models[0].current.default_image_tool_model_id = None;
        assert_eq!(
            catalog.plan(&hosted),
            Err(CapabilityPlanningError::HostedToolUnavailable)
        );
    }

    #[test]
    fn directory_and_planner_use_api_operation_sets_and_follow_target_changes() {
        let mut catalog = catalog();
        let api = ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::GenerateContent,
        };
        let names = catalog
            .directory(api, &[10, 20].into(), &[40].into())
            .into_iter()
            .map(|value| value.public_name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["logical", "p/main"]);
        let logical = &mut catalog.logical_models[0];
        logical.current.capability_policy =
            LogicalCapabilityPolicy::AllowOnly(ModelCapabilitySet::from_array([
                ModelCapability::Conversation,
            ]));
        let request = CapabilityExecutionRequest {
            requested: RequestedCapabilityModel::Logical {
                public_name: "logical".into(),
            },
            operation: RequestOperation::ImageGeneration,
            api,
            hosted_image_tool: HostedImageToolRequest::None,
            image_output_intent: false,
            allowed_physical_model_ids: BTreeSet::new(),
            allowed_logical_model_ids: [40].into(),
        };
        assert_eq!(
            catalog.plan(&request),
            Err(CapabilityPlanningError::CapabilityUnavailable)
        );

        catalog.logical_models[0].current.capability_policy = LogicalCapabilityPolicy::FollowTarget;
        catalog.models[0].current.capabilities =
            ModelCapabilitySet::from_array([ModelCapability::Conversation]);
        assert_eq!(
            catalog.plan(&request),
            Err(CapabilityPlanningError::CapabilityUnavailable)
        );

        catalog.models[0].current.capabilities = ModelCapabilitySet::from_array([
            ModelCapability::Conversation,
            ModelCapability::ImageGeneration,
        ]);
        catalog.providers[0].enabled_apis.clear();
        assert_eq!(
            catalog.plan(&request),
            Err(CapabilityPlanningError::ApiOperationUnavailable)
        );
        assert!(
            catalog
                .directory(api, &[10, 20].into(), &[40].into())
                .is_empty()
        );
    }

    #[test]
    fn diagnostic_physical_plan_bypasses_direct_visibility_but_checks_both_physical_acls() {
        let mut catalog = catalog();
        catalog.models[0].current.direct_access_enabled = false;
        let api = ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::GenerateContent,
        };
        let identity = FrozenChannelApiIdentity::try_new_current(FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 101,
            model_id: 10,
            model_version_id: 110,
            api,
            request_contract: api.definition().unwrap().request_contract,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .unwrap();
        let proof = DiagnosticApiSelectionProof::capture(
            DiagnosticEntryKind::ModelAdvanced,
            DiagnosticCaseId::HostedImageTool,
            identity,
            RequestOperation::Conversation,
            false,
            30,
            true,
            true,
            true,
            false,
            FrozenGenerationApiPolicy::capture(
                1,
                101,
                ChannelType::Gemini,
                GenerationApiPolicy::initial(ChannelType::Gemini),
            )
            .unwrap(),
        )
        .unwrap();
        let request = DiagnosticCapabilityExecutionRequest {
            proof,
            hosted_image_tool: HostedImageToolRequest::Default,
            image_output_intent: true,
            allowed_physical_model_ids: [10, 20].into(),
        };
        let plan = catalog.plan_diagnostic_physical(&request).unwrap();
        assert_eq!(plan.primary.model_id, 10);
        assert_eq!(plan.hosted_image_tool.unwrap().model_id, 20);

        let mut primary_denied = request.clone();
        primary_denied.allowed_physical_model_ids.remove(&10);
        assert_eq!(
            catalog.plan_diagnostic_physical(&primary_denied),
            Err(CapabilityPlanningError::AccessDenied)
        );
        let mut tool_denied = request;
        tool_denied.allowed_physical_model_ids.remove(&20);
        assert_eq!(
            catalog.plan_diagnostic_physical(&tool_denied),
            Err(CapabilityPlanningError::AccessDenied)
        );
    }
}
