use serde::Serialize;
use thiserror::Error;

use crate::{
    service::{
        app_state::AppStoreError,
        cache::types::{CacheApiKey, CacheModelsCatalog},
        model_availability::{
            ModelAvailabilityApiKeyEvaluation, ModelAvailabilityApiKeyState,
            ModelAvailabilityInput, ModelAvailabilityInvariantError, evaluate_model_availability,
        },
    },
    utils::acl::AclDecisionOrigin,
};
use cyder_domain::{
    enums::{Action, ModelKind, RuleScope, UpstreamProfileType, UpstreamProtocol},
    logical_model::{
        AvailabilityCellConclusion, AvailabilityCellKey, AvailabilityStageDecision,
        LogicalPublicNameEntry, availability_cell_specs,
    },
    request_evidence::SourceSelectionReason,
};

use super::LogicalModelAdminService;

#[derive(Debug, Error)]
pub enum LogicalModelAvailabilityError {
    #[error("api_key_id must be a positive integer")]
    InvalidApiKeyId,
    #[error("Models Catalog is unavailable")]
    CatalogUnavailable(#[source] AppStoreError),
    #[error("Logical Model {logical_model_id} was not found")]
    LogicalModelNotFound { logical_model_id: i64 },
    #[error("API Key {api_key_id} was not found")]
    ApiKeyNotFound { api_key_id: i64 },
    #[error("Model Availability invariant failed")]
    Invariant(#[source] ModelAvailabilityInvariantError),
}

#[derive(Debug, Clone, Serialize)]
pub struct LogicalModelAvailabilityView {
    evaluated_at: i64,
    logical_model: AvailabilityLogicalModelSnapshot,
    target: AvailabilityTargetSnapshot,
    api_key: Option<AvailabilityApiKeySnapshot>,
    public_names: Vec<AvailabilityPublicNameView>,
}

#[derive(Debug, Clone, Serialize)]
struct AvailabilityLogicalModelSnapshot {
    id: i64,
    name: String,
    model_kind: ModelKind,
    target_model_id: i64,
    is_enabled: bool,
    revision: i64,
}

#[derive(Debug, Clone, Serialize)]
struct AvailabilityTargetSnapshot {
    target_model_id: i64,
    provider: Option<AvailabilityProviderSnapshot>,
    model: Option<AvailabilityPhysicalModelSnapshot>,
}

#[derive(Debug, Clone, Serialize)]
struct AvailabilityProviderSnapshot {
    id: i64,
    provider_key: String,
    name: String,
    is_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
struct AvailabilityPhysicalModelSnapshot {
    id: i64,
    provider_id: i64,
    public_name: String,
    upstream_model_name: Option<String>,
    model_kind: ModelKind,
    is_enabled: bool,
    direct_access_enabled: bool,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum AvailabilityApiKeyState {
    Active,
    Disabled,
    Expired,
}

#[derive(Debug, Clone, Serialize)]
struct AvailabilityApiKeySnapshot {
    id: i64,
    name: String,
    state: AvailabilityApiKeyState,
    is_enabled: bool,
    expires_at: Option<i64>,
    acl: AvailabilityAclSnapshot,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum AvailabilityAclOrigin {
    Rule,
    Default,
}

#[derive(Debug, Clone, Serialize)]
struct AvailabilityAclMatchedRule {
    id: i64,
    scope: RuleScope,
}

#[derive(Debug, Clone, Serialize)]
struct AvailabilityAclSnapshot {
    effect: Action,
    origin: AvailabilityAclOrigin,
    matched_rule: Option<AvailabilityAclMatchedRule>,
}

#[derive(Debug, Clone, Serialize)]
struct AvailabilityPublicNameView {
    public_name: String,
    base_name: String,
    suffix: Option<String>,
    cells: Vec<AvailabilityCellView>,
}

#[derive(Debug, Clone, Serialize)]
struct AvailabilityCellView {
    key: AvailabilityCellKey,
    conclusion: AvailabilityCellConclusion,
    trace: Vec<AvailabilityStageDecision>,
    primary_blocker: Option<AvailabilityStageDecision>,
    plan_executable: bool,
    directory_visible: bool,
    request_usable: Option<bool>,
    request_directory_visible: Option<bool>,
    selected_source: Option<AvailabilitySourceSnapshot>,
}

#[derive(Debug, Clone, Serialize)]
struct AvailabilitySourceSnapshot {
    id: i64,
    profile_type: UpstreamProfileType,
    upstream_protocol: UpstreamProtocol,
    selection_reason: AvailabilitySourceSelectionReason,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum AvailabilitySourceSelectionReason {
    ProtocolMatch,
    ProviderDefaultTransform,
    ModelDefaultTransform,
}

impl From<SourceSelectionReason> for AvailabilitySourceSelectionReason {
    fn from(reason: SourceSelectionReason) -> Self {
        match reason {
            SourceSelectionReason::ProtocolMatch => Self::ProtocolMatch,
            SourceSelectionReason::ProviderDefaultTransform => Self::ProviderDefaultTransform,
            SourceSelectionReason::ModelDefaultTransform => Self::ModelDefaultTransform,
        }
    }
}

impl LogicalModelAdminService {
    pub async fn availability(
        &self,
        logical_model_id: i64,
        api_key_id: Option<i64>,
    ) -> Result<LogicalModelAvailabilityView, LogicalModelAvailabilityError> {
        if api_key_id.is_some_and(|id| id <= 0) {
            return Err(LogicalModelAvailabilityError::InvalidApiKeyId);
        }

        let catalog_service = self.mutation_runner.catalog();
        let catalog = catalog_service
            .trusted_models_catalog_snapshot()
            .await
            .map_err(LogicalModelAvailabilityError::CatalogUnavailable)?;
        if !catalog
            .logical_models
            .iter()
            .any(|logical_model| logical_model.id == logical_model_id)
        {
            return Err(LogicalModelAvailabilityError::LogicalModelNotFound { logical_model_id });
        }
        let api_key = match api_key_id {
            Some(api_key_id) => Some(
                catalog_service
                    .trusted_availability_api_key_snapshot(api_key_id)
                    .await
                    .map_err(LogicalModelAvailabilityError::CatalogUnavailable)?
                    .ok_or(LogicalModelAvailabilityError::ApiKeyNotFound { api_key_id })?,
            ),
            None => None,
        };
        let now_ms = chrono::Utc::now().timestamp_millis().max(0);
        build_availability_view(&catalog, logical_model_id, api_key.as_deref(), now_ms).map_err(
            |error| {
                crate::error_event!(
                    "manager.model_availability_invariant",
                    logical_model_id = logical_model_id,
                    invariant = invariant_name(&error),
                );
                LogicalModelAvailabilityError::Invariant(error)
            },
        )
    }
}

fn build_availability_view(
    catalog: &CacheModelsCatalog,
    logical_model_id: i64,
    api_key: Option<&CacheApiKey>,
    now_ms: i64,
) -> Result<LogicalModelAvailabilityView, ModelAvailabilityInvariantError> {
    let logical_model = catalog
        .logical_models
        .iter()
        .find(|logical_model| logical_model.id == logical_model_id)
        .ok_or(ModelAvailabilityInvariantError::LogicalModelMissing)?;
    let mut public_names = catalog
        .logical_public_names
        .iter()
        .filter(|entry| entry.logical_model_id == logical_model_id)
        .collect::<Vec<_>>();
    public_names.sort_by(|left, right| {
        left.suffix
            .is_some()
            .cmp(&right.suffix.is_some())
            .then_with(|| left.public_name.cmp(&right.public_name))
    });
    if public_names.is_empty() {
        return Err(ModelAvailabilityInvariantError::PublicNameFamilyMismatch);
    }

    let mut api_key_snapshot = None;
    let mut public_name_views = Vec::with_capacity(public_names.len());
    for public_name in public_names {
        let mut cells = Vec::with_capacity(availability_cell_specs(logical_model.model_kind).len());
        for spec in availability_cell_specs(logical_model.model_kind) {
            let evaluation = evaluate_model_availability(ModelAvailabilityInput {
                catalog,
                public_name,
                cell: spec.key,
                api_key,
                now_ms,
            })?;
            if api_key_snapshot.is_none() {
                api_key_snapshot = evaluation
                    .api_key
                    .as_ref()
                    .zip(api_key)
                    .map(|(evaluation, source)| api_key_response(evaluation, source));
            }
            let selected_source = evaluation.target.as_ref().and_then(|target| {
                target
                    .source_selection
                    .as_ref()
                    .zip(target.upstream_protocol)
                    .map(
                        |(selection, upstream_protocol)| AvailabilitySourceSnapshot {
                            id: selection.source.id,
                            profile_type: selection.source.profile_type,
                            upstream_protocol,
                            selection_reason: selection.reason.into(),
                        },
                    )
            });
            let result = evaluation.cell;
            cells.push(AvailabilityCellView {
                key: result.key,
                conclusion: result.conclusion,
                trace: result.trace,
                primary_blocker: result.primary_blocker,
                plan_executable: result.plan_executable,
                directory_visible: result.directory_visible,
                request_usable: result.request_usable,
                request_directory_visible: result.request_directory_visible,
                selected_source,
            });
        }
        public_name_views.push(public_name_response(public_name, cells));
    }

    let target_model = catalog
        .models
        .iter()
        .find(|model| model.id == logical_model.target_model_id);
    let target_provider = target_model.and_then(|model| {
        catalog
            .providers
            .iter()
            .find(|provider| provider.id == model.provider_id)
    });
    Ok(LogicalModelAvailabilityView {
        evaluated_at: now_ms,
        logical_model: AvailabilityLogicalModelSnapshot {
            id: logical_model.id,
            name: logical_model.name.clone(),
            model_kind: logical_model.model_kind,
            target_model_id: logical_model.target_model_id,
            is_enabled: logical_model.is_enabled,
            revision: logical_model.revision,
        },
        target: AvailabilityTargetSnapshot {
            target_model_id: logical_model.target_model_id,
            provider: target_provider.map(|provider| AvailabilityProviderSnapshot {
                id: provider.id,
                provider_key: provider.provider_key.clone(),
                name: provider.name.clone(),
                is_enabled: provider.is_enabled,
            }),
            model: target_model.map(|model| AvailabilityPhysicalModelSnapshot {
                id: model.id,
                provider_id: model.provider_id,
                public_name: model.model_name.clone(),
                upstream_model_name: model.real_model_name.clone(),
                model_kind: model.model_kind,
                is_enabled: model.is_enabled,
                direct_access_enabled: model.is_direct_access_enabled,
            }),
        },
        api_key: api_key_snapshot,
        public_names: public_name_views,
    })
}

fn public_name_response(
    public_name: &LogicalPublicNameEntry,
    cells: Vec<AvailabilityCellView>,
) -> AvailabilityPublicNameView {
    AvailabilityPublicNameView {
        public_name: public_name.public_name.clone(),
        base_name: public_name.base_name.clone(),
        suffix: public_name.suffix.clone(),
        cells,
    }
}

fn api_key_response(
    evaluation: &ModelAvailabilityApiKeyEvaluation,
    source: &CacheApiKey,
) -> AvailabilityApiKeySnapshot {
    let (origin, matched_rule) = match &evaluation.acl_decision.origin {
        AclDecisionOrigin::Rule { rule_id, scope } => (
            AvailabilityAclOrigin::Rule,
            Some(AvailabilityAclMatchedRule {
                id: *rule_id,
                scope: scope.clone(),
            }),
        ),
        AclDecisionOrigin::Default => (AvailabilityAclOrigin::Default, None),
    };
    AvailabilityApiKeySnapshot {
        id: evaluation.api_key_id,
        name: evaluation.name.clone(),
        state: match evaluation.state {
            ModelAvailabilityApiKeyState::Active => AvailabilityApiKeyState::Active,
            ModelAvailabilityApiKeyState::Disabled => AvailabilityApiKeyState::Disabled,
            ModelAvailabilityApiKeyState::Expired => AvailabilityApiKeyState::Expired,
        },
        is_enabled: source.is_enabled,
        expires_at: source.expires_at,
        acl: AvailabilityAclSnapshot {
            effect: evaluation.acl_decision.effect.clone(),
            origin,
            matched_rule,
        },
    }
}

const fn invariant_name(error: &ModelAvailabilityInvariantError) -> &'static str {
    match error {
        ModelAvailabilityInvariantError::PublicNameNotInCatalog => "public_name_not_in_catalog",
        ModelAvailabilityInvariantError::LogicalModelMissing => "logical_model_missing",
        ModelAvailabilityInvariantError::PublicNameFamilyMismatch => "public_name_family_mismatch",
        ModelAvailabilityInvariantError::InvalidApiKeySnapshot => "invalid_api_key_snapshot",
    }
}
