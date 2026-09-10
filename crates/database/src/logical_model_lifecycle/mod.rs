use std::collections::{BTreeMap, BTreeSet};

use chrono::Utc;
use cyder_domain::{
    enums::ModelKind,
    logical_model::{
        CreateLogicalModelInput, LogicalModel, LogicalModelValidationError,
        LogicalPublicNameImpactOperation, LogicalPublicNameImpactRoot,
        LogicalPublicNameImpactRootKind, LogicalPublicNameRegistry,
        lifecycle::{
            LIFECYCLE_CONTRACT_VERSION, LifecycleAclRuleState, LifecycleApiKeyState,
            LifecycleApplyReceipt, LifecycleDependentKind, LifecycleDependentState,
            LifecycleFingerprintError, LifecycleLogicalModelState, LifecycleOperation,
            LifecyclePhysicalModelState, LifecycleProviderState, LifecycleRoot, LifecycleRootKind,
            LifecycleStateFingerprint, LifecycleStateProjectionV2, LifecycleStateProjectionV2Input,
            LifecycleTargetTransition, LifecycleValidationError, QuickPublishPlan,
            plan_quick_publish,
        },
        normalize_logical_model_name,
    },
    model::Model,
};
use diesel::prelude::*;
use serde::Serialize;
use thiserror::Error;

use crate::{
    error::PersistenceError,
    logical_public_name::{
        LogicalPublicNameDatabaseSnapshot, LogicalPublicNameRepositoryError,
        ensure_public_name_available, load_logical_public_name_snapshot_async,
        validate_final_state, validate_projected_final_state,
    },
    runtime::{DatabaseRuntime, DatabaseWorkload},
    schema::db_enum::{DbAction, DbBillingMode, DbModelKind, DbRuleScope},
};

#[derive(Queryable, Debug, Clone)]
struct ProviderRow {
    id: i64,
    provider_key: String,
    name: String,
    is_enabled: bool,
    deleted_at: Option<i64>,
    updated_at: i64,
    default_source_id: Option<i64>,
}

#[derive(Queryable, Debug, Clone)]
struct ModelRow {
    id: i64,
    provider_id: i64,
    current_version_id: i64,
    model_name: String,
    upstream_model_name: String,
    model_kind: DbModelKind,
    source_selection_mode: String,
    billing_mode: DbBillingMode,
    current_rate_card_id: Option<i64>,
    revision: i64,
    is_enabled: bool,
    direct_access_enabled: bool,
    deleted_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Queryable, Debug, Clone)]
struct LogicalRow {
    id: i64,
    current_version_id: i64,
    version_no: i64,
    name: String,
    description: Option<String>,
    model_kind: DbModelKind,
    target_model_id: i64,
    is_enabled: bool,
    revision: i64,
    deleted_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
}

#[derive(Queryable, Debug, Clone)]
struct ApiKeyRow {
    id: i64,
    current_version_id: i64,
    name: String,
    is_enabled: bool,
    revision: i64,
    deleted_at: Option<i64>,
    updated_at: i64,
}

#[derive(Queryable, Debug, Clone)]
struct AclRow {
    api_key_id: i64,
    logical_model_id: Option<i64>,
    is_enabled: bool,
}

#[derive(Queryable, Debug, Clone)]
struct SourceRow {
    id: i64,
    provider_id: i64,
    is_enabled: bool,
    deleted_at: Option<i64>,
    updated_at: i64,
}

#[derive(Queryable, Debug, Clone)]
struct ProviderCredentialRow {
    id: i64,
    provider_id: i64,
    is_enabled: bool,
    deleted_at: Option<i64>,
    updated_at: i64,
}

#[derive(Queryable, Debug, Clone)]
struct PatchRow {
    id: i64,
    source_id: i64,
    model_id: Option<i64>,
    is_enabled: bool,
    revision: i64,
    deleted_at: Option<i64>,
    updated_at: i64,
}

#[derive(Debug, Clone)]
struct CurrentState {
    providers: Vec<ProviderRow>,
    models: Vec<ModelRow>,
    logical_models: Vec<LogicalRow>,
    api_keys: Vec<ApiKeyRow>,
    acl_rules: Vec<AclRow>,
    sources: Vec<SourceRow>,
    provider_credentials: Vec<ProviderCredentialRow>,
    patches: Vec<PatchRow>,
}

impl ModelRow {
    fn as_model(&self) -> Model {
        Model {
            id: self.id,
            provider_id: self.provider_id,
            current_version_id: self.current_version_id,
            revision: self.revision,
            model_name: self.model_name.clone(),
            real_model_name: Some(self.upstream_model_name.clone()),
            model_kind: self.model_kind.clone().into(),
            source_selection_mode: self.source_selection_mode.clone(),
            billing_mode: self.billing_mode.clone().into(),
            deleted_at: self.deleted_at,
            is_enabled: self.is_enabled,
            is_direct_access_enabled: self.direct_access_enabled,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

impl LogicalRow {
    fn as_logical_model(&self) -> LogicalModel {
        LogicalModel {
            id: self.id,
            name: self.name.clone(),
            description: self.description.clone(),
            model_kind: self.model_kind.clone().into(),
            target_model_id: self.target_model_id,
            is_enabled: self.is_enabled,
            revision: self.revision,
            deleted_at: self.deleted_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LifecyclePreview {
    pub projection: LifecycleStateProjectionV2,
    pub state_fingerprint: LifecycleStateFingerprint,
}

impl LifecyclePreview {
    fn try_new(input: LifecycleStateProjectionV2Input) -> Result<Self, LifecycleRepositoryError> {
        let projection = LifecycleStateProjectionV2::try_new(input)?;
        let state_fingerprint = projection.fingerprint()?;
        Ok(Self {
            projection,
            state_fingerprint,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QuickPublishRepositoryOutcome {
    Created {
        logical_model: LogicalModel,
    },
    Unchanged {
        logical_model: LogicalModel,
    },
    SwitchRequiresConfirmation {
        logical_model: LogicalModel,
        preview: LifecyclePreview,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LifecycleApplyResult {
    pub receipt: LifecycleApplyReceipt,
    pub changed: bool,
    pub logical_model: Option<LogicalModel>,
}

#[derive(Debug, Error)]
pub enum LifecycleRepositoryError {
    #[error(transparent)]
    Validation(#[from] LifecycleValidationError),
    #[error(transparent)]
    LogicalValidation(#[from] LogicalModelValidationError),
    #[error(transparent)]
    Fingerprint(#[from] LifecycleFingerprintError),
    #[error("{kind:?} {id} was not found or was deleted")]
    NotFound { kind: LifecycleRootKind, id: i64 },
    #[error("Logical Model name '{name}' is already active")]
    NameConflict { name: String },
    #[error(
        "Logical Model {logical_model_id} revision conflict; expected {expected}, actual {actual}"
    )]
    RevisionConflict {
        logical_model_id: i64,
        expected: i64,
        actual: i64,
    },
    #[error("lifecycle state changed after preview for {operation:?} {root:?}")]
    LifecycleStateConflict {
        operation: LifecycleOperation,
        root: LifecycleRoot,
    },
    #[error("lifecycle persistence invariant failed: {reason}")]
    Invariant { reason: String },
    #[error("lifecycle database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    PublicName(#[from] LogicalPublicNameRepositoryError),
}

impl From<diesel::result::Error> for LifecycleRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        Self::Database {
            operation: "transaction",
            source,
        }
    }
}

fn db_error(operation: &'static str, source: diesel::result::Error) -> LifecycleRepositoryError {
    LifecycleRepositoryError::Database { operation, source }
}

fn root_error(
    operation: LifecycleOperation,
    kind: LifecycleRootKind,
    id: i64,
    conflict: bool,
) -> LifecycleRepositoryError {
    if conflict {
        LifecycleRepositoryError::LifecycleStateConflict {
            operation,
            root: LifecycleRoot { kind, id },
        }
    } else {
        LifecycleRepositoryError::NotFound { kind, id }
    }
}

fn ensure_preview_matches(
    actual: &LifecyclePreview,
    contract_version: u16,
    expected: LifecycleStateFingerprint,
) -> Result<(), LifecycleRepositoryError> {
    if contract_version != LIFECYCLE_CONTRACT_VERSION {
        return Err(LifecycleFingerprintError::UnsupportedContractVersion {
            actual: contract_version,
        }
        .into());
    }
    if actual.state_fingerprint != expected {
        return Err(LifecycleRepositoryError::LifecycleStateConflict {
            operation: actual.projection.operation(),
            root: actual.projection.root().clone(),
        });
    }
    Ok(())
}

fn lifecycle_receipt(
    operation: LifecycleOperation,
    root: LifecycleRoot,
    projection: &LifecycleStateProjectionV2,
    resulting_logical_revision: Option<i64>,
    committed_at: i64,
) -> Result<LifecycleApplyReceipt, LifecycleRepositoryError> {
    Ok(LifecycleApplyReceipt::try_new(LifecycleApplyReceipt {
        operation,
        root,
        affected_provider_ids: projection.providers().iter().map(|row| row.id).collect(),
        affected_model_ids: projection
            .physical_models()
            .iter()
            .map(|row| row.id)
            .collect(),
        affected_logical_model_ids: projection
            .logical_models()
            .iter()
            .map(|row| row.id)
            .collect(),
        affected_acl_rule_ids: projection.acl_rules().iter().map(|row| row.id).collect(),
        affected_api_key_ids: projection.api_keys().iter().map(|row| row.id).collect(),
        resulting_logical_revision,
        committed_at,
    })?)
}

fn public_name_root(logical_model_id: i64) -> LogicalPublicNameImpactRoot {
    LogicalPublicNameImpactRoot {
        kind: LogicalPublicNameImpactRootKind::LogicalModel,
        id: logical_model_id,
        affected_logical_model_ids: vec![logical_model_id],
        affected_source_ids: Vec::new(),
        affected_variant_ids: Vec::new(),
    }
}

fn build_public_name_impact(
    operation: LifecycleOperation,
    root: &LifecycleRoot,
    transition: Option<&LifecycleTargetTransition>,
    before: &LogicalPublicNameDatabaseSnapshot,
) -> Result<cyder_domain::logical_model::LogicalPublicNameImpactV1, LifecycleRepositoryError> {
    let impact_operation = match operation {
        LifecycleOperation::TargetSwitch => LogicalPublicNameImpactOperation::TargetSwitch,
        LifecycleOperation::DeleteLogicalModel => LogicalPublicNameImpactOperation::LogicalDelete,
        LifecycleOperation::DeleteModel => LogicalPublicNameImpactOperation::ModelDelete,
        LifecycleOperation::DeleteProvider => LogicalPublicNameImpactOperation::ProviderDelete,
        LifecycleOperation::QuickPublish => {
            return Err(LifecycleRepositoryError::Invariant {
                reason: "QuickPublish does not use a destructive impact".to_string(),
            });
        }
    };
    let kind = match root.kind {
        LifecycleRootKind::LogicalModel => LogicalPublicNameImpactRootKind::LogicalModel,
        LifecycleRootKind::Model => LogicalPublicNameImpactRootKind::Model,
        LifecycleRootKind::Provider => LogicalPublicNameImpactRootKind::Provider,
    };
    let mut after = before.clone();
    match operation {
        LifecycleOperation::TargetSwitch => {
            let transition = transition.ok_or_else(|| LifecycleRepositoryError::Invariant {
                reason: "target transition is missing".to_string(),
            })?;
            let logical = after
                .state
                .logical_models
                .iter_mut()
                .find(|row| row.logical_model_id == transition.logical_model_id)
                .ok_or_else(|| LifecycleRepositoryError::Invariant {
                    reason: "target transition Logical Model is missing".to_string(),
                })?;
            logical.target_model_id = transition.requested_target_model_id;
        }
        LifecycleOperation::DeleteLogicalModel => {
            if let Some(logical) = after
                .state
                .logical_models
                .iter_mut()
                .find(|row| row.logical_model_id == root.id)
            {
                logical.deleted = true;
            }
        }
        LifecycleOperation::DeleteModel => {
            for logical in &mut after.state.logical_models {
                if logical.target_model_id == root.id {
                    logical.deleted = true;
                }
            }
        }
        LifecycleOperation::DeleteProvider => {
            let model_ids = after
                .state
                .target_models
                .iter()
                .filter(|row| row.provider_id == root.id)
                .map(|row| row.model_id)
                .collect::<BTreeSet<_>>();
            for logical in &mut after.state.logical_models {
                if model_ids.contains(&logical.target_model_id) {
                    logical.deleted = true;
                }
            }
            for source in &mut after.state.sources {
                if source.provider_id == root.id {
                    source.deleted = true;
                }
            }
        }
        LifecycleOperation::QuickPublish => unreachable!(),
    }
    after.registry = LogicalPublicNameRegistry::build(&after.state);

    let before_families = before
        .registry
        .families
        .iter()
        .map(|family| (family.logical_model_id, family))
        .collect::<BTreeMap<_, _>>();
    let after_families = after
        .registry
        .families
        .iter()
        .map(|family| (family.logical_model_id, family))
        .collect::<BTreeMap<_, _>>();
    let mut logical_ids = BTreeSet::new();
    if root.kind == LifecycleRootKind::LogicalModel {
        logical_ids.insert(root.id);
    }
    for id in before_families
        .keys()
        .chain(after_families.keys())
        .copied()
        .collect::<BTreeSet<_>>()
    {
        if before_families.get(&id) != after_families.get(&id) {
            logical_ids.insert(id);
        }
    }
    let mut source_ids = BTreeSet::new();
    let mut variant_ids = BTreeSet::new();
    for family in before
        .registry
        .families
        .iter()
        .chain(after.registry.families.iter())
        .filter(|family| logical_ids.contains(&family.logical_model_id))
    {
        source_ids.extend(family.declared_source_ids.iter().copied());
        for provenance in family.entries.iter().flat_map(|entry| &entry.provenance) {
            source_ids.insert(provenance.source_id);
            variant_ids.insert(provenance.variant_id);
        }
    }
    before
        .build_impact(
            impact_operation,
            LogicalPublicNameImpactRoot {
                kind,
                id: root.id,
                affected_logical_model_ids: logical_ids.into_iter().collect(),
                affected_source_ids: source_ids.into_iter().collect(),
                affected_variant_ids: variant_ids.into_iter().collect(),
            },
            &after,
        )
        .map_err(|error| LifecycleRepositoryError::Invariant {
            reason: format!("failed to build lifecycle public-name impact: {error}"),
        })
}

fn build_preview(
    state: &CurrentState,
    public_names: &LogicalPublicNameDatabaseSnapshot,
    operation: LifecycleOperation,
    root: LifecycleRoot,
    transition: Option<LifecycleTargetTransition>,
    conflict_on_missing: bool,
) -> Result<LifecyclePreview, LifecycleRepositoryError> {
    let (provider_ids, model_ids, logical_ids): (BTreeSet<i64>, BTreeSet<i64>, BTreeSet<i64>) =
        match operation {
            LifecycleOperation::TargetSwitch => {
                let transition =
                    transition
                        .as_ref()
                        .ok_or_else(|| LifecycleRepositoryError::Invariant {
                            reason: "target transition is missing".to_string(),
                        })?;
                let logical = state
                    .logical_models
                    .iter()
                    .find(|row| row.id == root.id)
                    .ok_or_else(|| {
                        root_error(operation, root.kind, root.id, conflict_on_missing)
                    })?;
                if logical.revision != transition.expected_revision {
                    if conflict_on_missing {
                        return Err(root_error(operation, root.kind, root.id, true));
                    }
                    return Err(LifecycleRepositoryError::RevisionConflict {
                        logical_model_id: root.id,
                        expected: transition.expected_revision,
                        actual: logical.revision,
                    });
                }
                if logical.target_model_id != transition.current_target_model_id {
                    return Err(root_error(
                        operation,
                        root.kind,
                        root.id,
                        conflict_on_missing,
                    ));
                }
                let requested = state
                    .models
                    .iter()
                    .find(|row| row.id == transition.requested_target_model_id)
                    .ok_or_else(|| {
                        root_error(
                            operation,
                            LifecycleRootKind::Model,
                            transition.requested_target_model_id,
                            conflict_on_missing,
                        )
                    })?;
                let current = state
                    .models
                    .iter()
                    .find(|row| row.id == logical.target_model_id)
                    .ok_or_else(|| LifecycleRepositoryError::Invariant {
                        reason: "Logical Model current target is missing".to_string(),
                    })?;
                let logical_kind: ModelKind = logical.model_kind.clone().into();
                let requested_kind: ModelKind = requested.model_kind.clone().into();
                if logical_kind != requested_kind {
                    return Err(LogicalModelValidationError::TargetModelKindMismatch.into());
                }
                (
                    [current.provider_id, requested.provider_id]
                        .into_iter()
                        .collect(),
                    [current.id, requested.id].into_iter().collect(),
                    [logical.id].into_iter().collect(),
                )
            }
            LifecycleOperation::DeleteLogicalModel => {
                let logical = state
                    .logical_models
                    .iter()
                    .find(|row| row.id == root.id)
                    .ok_or_else(|| {
                        root_error(operation, root.kind, root.id, conflict_on_missing)
                    })?;
                let model = state
                    .models
                    .iter()
                    .find(|row| row.id == logical.target_model_id)
                    .ok_or_else(|| LifecycleRepositoryError::Invariant {
                        reason: "Logical Model current target is missing".to_string(),
                    })?;
                (
                    [model.provider_id].into_iter().collect(),
                    [model.id].into_iter().collect(),
                    [logical.id].into_iter().collect(),
                )
            }
            LifecycleOperation::DeleteModel => {
                let model = state
                    .models
                    .iter()
                    .find(|row| row.id == root.id)
                    .ok_or_else(|| {
                        root_error(operation, root.kind, root.id, conflict_on_missing)
                    })?;
                (
                    [model.provider_id].into_iter().collect(),
                    [model.id].into_iter().collect(),
                    state
                        .logical_models
                        .iter()
                        .filter(|row| row.target_model_id == model.id)
                        .map(|row| row.id)
                        .collect(),
                )
            }
            LifecycleOperation::DeleteProvider => {
                state
                    .providers
                    .iter()
                    .find(|row| row.id == root.id)
                    .ok_or_else(|| {
                        root_error(operation, root.kind, root.id, conflict_on_missing)
                    })?;
                let models = state
                    .models
                    .iter()
                    .filter(|row| row.provider_id == root.id)
                    .map(|row| row.id)
                    .collect::<BTreeSet<_>>();
                (
                    [root.id].into_iter().collect(),
                    models.clone(),
                    state
                        .logical_models
                        .iter()
                        .filter(|row| models.contains(&row.target_model_id))
                        .map(|row| row.id)
                        .collect(),
                )
            }
            LifecycleOperation::QuickPublish => {
                return Err(LifecycleRepositoryError::Invariant {
                    reason: "QuickPublish has no destructive preview".to_string(),
                });
            }
        };

    let providers = state
        .providers
        .iter()
        .filter(|row| provider_ids.contains(&row.id))
        .map(|row| LifecycleProviderState {
            id: row.id,
            provider_key: row.provider_key.clone(),
            provider_name: row.name.clone(),
            is_enabled: row.is_enabled,
            updated_at: row.updated_at,
            deleted_at: row.deleted_at,
        })
        .collect::<Vec<_>>();
    if providers.len() != provider_ids.len() {
        return Err(root_error(
            operation,
            root.kind,
            root.id,
            conflict_on_missing,
        ));
    }
    let models = state
        .models
        .iter()
        .filter(|row| model_ids.contains(&row.id))
        .map(|row| LifecyclePhysicalModelState {
            id: row.id,
            provider_id: row.provider_id,
            model_name: row.model_name.clone(),
            model_kind: row.model_kind.clone().into(),
            is_enabled: row.is_enabled,
            is_direct_access_enabled: row.direct_access_enabled,
            updated_at: row.updated_at,
            deleted_at: row.deleted_at,
        })
        .collect::<Vec<_>>();
    let logical_models = state
        .logical_models
        .iter()
        .filter(|row| logical_ids.contains(&row.id))
        .map(|row| LifecycleLogicalModelState {
            id: row.id,
            name: row.name.clone(),
            model_kind: row.model_kind.clone().into(),
            target_model_id: row.target_model_id,
            is_enabled: row.is_enabled,
            revision: row.revision,
            updated_at: row.updated_at,
            deleted_at: row.deleted_at,
        })
        .collect::<Vec<_>>();
    let selected_acl = state
        .acl_rules
        .iter()
        .filter(|row| {
            row.logical_model_id
                .is_some_and(|logical_id| logical_ids.contains(&logical_id))
        })
        .collect::<Vec<_>>();
    let api_key_ids = selected_acl
        .iter()
        .map(|row| row.api_key_id)
        .collect::<BTreeSet<_>>();
    let api_keys = state
        .api_keys
        .iter()
        .filter(|row| api_key_ids.contains(&row.id))
        .map(|row| LifecycleApiKeyState {
            id: row.id,
            name: row.name.clone(),
            is_enabled: row.is_enabled,
            updated_at: row.updated_at,
            deleted_at: row.deleted_at,
        })
        .collect::<Vec<_>>();
    let acl_rules = selected_acl
        .into_iter()
        .enumerate()
        .map(|(index, row)| {
            Ok(LifecycleAclRuleState {
                id: i64::try_from(index)
                    .ok()
                    .and_then(|value| value.checked_add(1))
                    .ok_or_else(|| LifecycleRepositoryError::Invariant {
                        reason: "too many lifecycle ACL rules".to_string(),
                    })?,
                api_key_id: row.api_key_id,
                logical_model_id: row.logical_model_id.ok_or_else(|| {
                    LifecycleRepositoryError::Invariant {
                        reason: "logical ACL rule has no target".to_string(),
                    }
                })?,
                is_enabled: row.is_enabled,
                updated_at: state
                    .api_keys
                    .iter()
                    .find(|key| key.id == row.api_key_id)
                    .map(|key| key.updated_at)
                    .ok_or_else(|| LifecycleRepositoryError::Invariant {
                        reason: "logical ACL references a missing API Key".to_string(),
                    })?,
                deleted_at: None,
            })
        })
        .collect::<Result<Vec<_>, LifecycleRepositoryError>>()?;

    let mut dependents = Vec::new();
    for model in state
        .models
        .iter()
        .filter(|row| model_ids.contains(&row.id))
    {
        if let Some(rate_card_id) = model.current_rate_card_id {
            dependents.push(LifecycleDependentState {
                kind: LifecycleDependentKind::ModelRateCardReference,
                id: model.id,
                owner_id: model.id,
                related_id: Some(rate_card_id),
                revision: Some(model.revision),
                is_enabled: None,
                updated_at: model.updated_at,
                deleted_at: None,
            });
        }
    }
    if operation == LifecycleOperation::DeleteProvider {
        let source_ids = state
            .sources
            .iter()
            .filter(|row| row.provider_id == root.id)
            .map(|row| row.id)
            .collect::<BTreeSet<_>>();
        let default_source_id = state
            .providers
            .iter()
            .find(|row| row.id == root.id)
            .and_then(|row| row.default_source_id);
        dependents.extend(
            state
                .sources
                .iter()
                .filter(|row| row.provider_id == root.id)
                .map(|row| LifecycleDependentState {
                    kind: LifecycleDependentKind::ProviderSource,
                    id: row.id,
                    owner_id: row.provider_id,
                    related_id: None,
                    revision: Some(i64::from(default_source_id == Some(row.id))),
                    is_enabled: Some(row.is_enabled),
                    updated_at: row.updated_at,
                    deleted_at: row.deleted_at,
                }),
        );
        dependents.extend(
            state
                .provider_credentials
                .iter()
                .filter(|row| row.provider_id == root.id)
                .map(|row| LifecycleDependentState {
                    kind: LifecycleDependentKind::ProviderCredential,
                    id: row.id,
                    owner_id: row.provider_id,
                    related_id: None,
                    revision: None,
                    is_enabled: Some(row.is_enabled),
                    updated_at: row.updated_at,
                    deleted_at: row.deleted_at,
                }),
        );
        dependents.extend(
            state
                .patches
                .iter()
                .filter(|row| source_ids.contains(&row.source_id))
                .map(|row| LifecycleDependentState {
                    kind: LifecycleDependentKind::RequestPatchVariant,
                    id: row.id,
                    owner_id: row.source_id,
                    related_id: row.model_id,
                    revision: Some(row.revision),
                    is_enabled: Some(row.is_enabled),
                    updated_at: row.updated_at,
                    deleted_at: row.deleted_at,
                }),
        );
    }
    let impact = build_public_name_impact(operation, &root, transition.as_ref(), public_names)?;
    LifecyclePreview::try_new(LifecycleStateProjectionV2Input {
        operation,
        root,
        target_transition: transition,
        providers,
        physical_models: models,
        logical_models,
        api_keys,
        acl_rules,
        dependents,
        public_name_impact: impact,
    })
}

macro_rules! lifecycle_transaction {
    ($connection:ident as $conn:ident, $body:block) => {{
        match $connection {
            crate::runtime::RuntimeConnection::Postgres($conn) => {
                use crate::_postgres_schema::*;
                use diesel_async::AsyncConnection;
                $conn
                    .transaction(async move |$conn| {
                        macro_rules! lifecycle_load_locked {
                            ($query:expr, $row:ty, $operation:expr) => {{
                                diesel_async::RunQueryDsl::load::<$row>(
                                    $query.for_update(),
                                    &mut *$conn,
                                )
                                .await
                                .map_err(|source| db_error($operation, source))?
                            }};
                        }
                        $body
                    })
                    .await
            }
            crate::runtime::RuntimeConnection::Sqlite($conn) => {
                use crate::_sqlite_schema::*;
                use diesel_async::AsyncConnection;
                $conn
                    .transaction(async move |$conn| {
                        macro_rules! lifecycle_load_locked {
                            ($query:expr, $row:ty, $operation:expr) => {{
                                diesel_async::RunQueryDsl::load::<$row>($query, &mut *$conn)
                                    .await
                                    .map_err(|source| db_error($operation, source))?
                            }};
                        }
                        diesel_async::RunQueryDsl::execute(
                            diesel::update(provider::table.filter(provider::dsl::id.eq(i64::MIN)))
                                .set(provider::dsl::id.eq(i64::MIN)),
                            &mut *$conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("serialize SQLite lifecycle transaction", source)
                        })?;
                        $body
                    })
                    .await
            }
        }
    }};
}

macro_rules! load_current_state {
    ($conn:ident) => {{
        let providers = lifecycle_load_locked!(
            provider::table
                .inner_join(
                    provider_version::table
                        .on(provider_version::dsl::id.eq(provider::dsl::current_version_id),)
                )
                .filter(provider::dsl::deleted_at.is_null())
                .order(provider::dsl::id.asc())
                .select((
                    provider::dsl::id,
                    provider::dsl::provider_key,
                    provider_version::dsl::name,
                    provider_version::dsl::is_enabled,
                    provider::dsl::deleted_at,
                    provider::dsl::updated_at,
                    provider_version::dsl::default_source_id,
                )),
            ProviderRow,
            "load lifecycle Providers"
        );
        let models = lifecycle_load_locked!(
            model::table
                .inner_join(
                    model_version::table
                        .on(model_version::dsl::id.eq(model::dsl::current_version_id)),
                )
                .filter(model::dsl::deleted_at.is_null())
                .order(model::dsl::id.asc())
                .select((
                    model::dsl::id,
                    model::dsl::provider_id,
                    model::dsl::current_version_id,
                    model_version::dsl::public_name,
                    model_version::dsl::upstream_model_name,
                    model::dsl::model_kind,
                    model_version::dsl::source_selection_mode,
                    model::dsl::billing_mode,
                    model::dsl::current_rate_card_id,
                    model::dsl::revision,
                    model_version::dsl::is_enabled,
                    model_version::dsl::direct_access_enabled,
                    model::dsl::deleted_at,
                    model::dsl::created_at,
                    model::dsl::updated_at,
                )),
            ModelRow,
            "load lifecycle Models"
        );
        let logical_models =
            lifecycle_load_locked!(
                logical_model::table
                    .inner_join(logical_model_version::table.on(
                        logical_model_version::dsl::id.eq(logical_model::dsl::current_version_id),
                    ))
                    .filter(logical_model::dsl::deleted_at.is_null())
                    .order(logical_model::dsl::id.asc())
                    .select((
                        logical_model::dsl::id,
                        logical_model::dsl::current_version_id,
                        logical_model_version::dsl::version_no,
                        logical_model_version::dsl::public_name,
                        logical_model::dsl::description,
                        logical_model::dsl::model_kind,
                        logical_model_version::dsl::target_model_id,
                        logical_model_version::dsl::is_enabled,
                        logical_model::dsl::revision,
                        logical_model::dsl::deleted_at,
                        logical_model::dsl::created_at,
                        logical_model::dsl::updated_at,
                    )),
                LogicalRow,
                "load lifecycle Logical Models"
            );
        let api_keys = lifecycle_load_locked!(
            api_key::table
                .inner_join(
                    api_key_version::table
                        .on(api_key_version::dsl::id.eq(api_key::dsl::current_version_id)),
                )
                .filter(api_key::dsl::deleted_at.is_null())
                .order(api_key::dsl::id.asc())
                .select((
                    api_key::dsl::id,
                    api_key::dsl::current_version_id,
                    api_key_version::dsl::name,
                    api_key_version::dsl::is_enabled,
                    api_key::dsl::revision,
                    api_key::dsl::deleted_at,
                    api_key::dsl::updated_at,
                )),
            ApiKeyRow,
            "load lifecycle API Keys"
        );
        let acl_rules = lifecycle_load_locked!(
            api_key::table
                .inner_join(
                    api_key_version::table
                        .on(api_key_version::dsl::id.eq(api_key::dsl::current_version_id)),
                )
                .inner_join(api_key_version_acl_rule::table.on(
                    api_key_version_acl_rule::dsl::api_key_version_id.eq(api_key_version::dsl::id),
                ))
                .filter(api_key::dsl::deleted_at.is_null())
                .filter(api_key_version_acl_rule::dsl::logical_model_id.is_not_null())
                .order((
                    api_key::dsl::id.asc(),
                    api_key_version_acl_rule::dsl::rule_order.asc(),
                ))
                .select((
                    api_key::dsl::id,
                    api_key_version_acl_rule::dsl::logical_model_id,
                    api_key_version_acl_rule::dsl::is_enabled,
                )),
            AclRow,
            "load lifecycle ACL rules"
        );
        let sources = lifecycle_load_locked!(
            upstream_source::table
                .inner_join(upstream_source_version::table.on(
                    upstream_source_version::dsl::id.eq(upstream_source::dsl::current_version_id),
                ))
                .filter(upstream_source::dsl::deleted_at.is_null())
                .order(upstream_source::dsl::id.asc())
                .select((
                    upstream_source::dsl::id,
                    upstream_source::dsl::provider_id,
                    upstream_source_version::dsl::is_enabled,
                    upstream_source::dsl::deleted_at,
                    upstream_source::dsl::updated_at,
                )),
            SourceRow,
            "load lifecycle Sources"
        );
        let provider_credentials = lifecycle_load_locked!(
            provider_credential::table
                .filter(provider_credential::dsl::deleted_at.is_null())
                .order(provider_credential::dsl::id.asc())
                .select((
                    provider_credential::dsl::id,
                    provider_credential::dsl::provider_id,
                    provider_credential::dsl::is_enabled,
                    provider_credential::dsl::deleted_at,
                    provider_credential::dsl::updated_at,
                )),
            ProviderCredentialRow,
            "load lifecycle Provider Credentials"
        );
        let patches = lifecycle_load_locked!(
            request_patch_variant::table
                .inner_join(
                    request_patch_variant_version::table.on(request_patch_variant_version::dsl::id
                        .eq(request_patch_variant::dsl::current_version_id),)
                )
                .filter(request_patch_variant::dsl::deleted_at.is_null())
                .order(request_patch_variant::dsl::id.asc())
                .select((
                    request_patch_variant::dsl::id,
                    request_patch_variant::dsl::source_id,
                    request_patch_variant::dsl::model_id,
                    request_patch_variant_version::dsl::is_enabled,
                    request_patch_variant::dsl::revision,
                    request_patch_variant::dsl::deleted_at,
                    request_patch_variant::dsl::updated_at,
                )),
            PatchRow,
            "load lifecycle Request Patch Variants"
        );
        CurrentState {
            providers,
            models,
            logical_models,
            api_keys,
            acl_rules,
            sources,
            provider_credentials,
            patches,
        }
    }};
}

macro_rules! append_disabled_acl_versions {
    ($conn:ident, $state:expr, $logical_ids:expr, $id_generator:expr, $now:expr) => {{
        let logical_ids = $logical_ids;
        for key in &$state.api_keys {
            let current_rules = diesel_async::RunQueryDsl::load::<(
                i32,
                bool,
                DbAction,
                DbRuleScope,
                Option<i64>,
                Option<i64>,
                Option<i64>,
                Option<String>,
            )>(
                api_key_version_acl_rule::table
                    .filter(
                        api_key_version_acl_rule::dsl::api_key_version_id
                            .eq(key.current_version_id),
                    )
                    .order(api_key_version_acl_rule::dsl::rule_order.asc())
                    .select((
                        api_key_version_acl_rule::dsl::rule_order,
                        api_key_version_acl_rule::dsl::is_enabled,
                        api_key_version_acl_rule::dsl::effect,
                        api_key_version_acl_rule::dsl::target_kind,
                        api_key_version_acl_rule::dsl::provider_id,
                        api_key_version_acl_rule::dsl::model_id,
                        api_key_version_acl_rule::dsl::logical_model_id,
                        api_key_version_acl_rule::dsl::note,
                    )),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("load lifecycle API Key ACL", source))?;
            if !current_rules.iter().any(|row| {
                row.1
                    && row
                        .6
                        .is_some_and(|logical_id| logical_ids.contains(&logical_id))
            }) {
                continue;
            }
            let current = diesel_async::RunQueryDsl::first::<(
                i64,
                String,
                bool,
                Option<i64>,
                DbAction,
                Option<i32>,
                Option<i32>,
                Option<i64>,
                Option<i64>,
                Option<i64>,
            )>(
                api_key_version::table
                    .filter(api_key_version::dsl::id.eq(key.current_version_id))
                    .select((
                        api_key_version::dsl::version_no,
                        api_key_version::dsl::name,
                        api_key_version::dsl::is_enabled,
                        api_key_version::dsl::expires_at,
                        api_key_version::dsl::default_action,
                        api_key_version::dsl::rate_limit_rpm,
                        api_key_version::dsl::max_concurrent_requests,
                        api_key_version::dsl::quota_daily_requests,
                        api_key_version::dsl::quota_daily_tokens,
                        api_key_version::dsl::quota_monthly_tokens,
                    )),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("load lifecycle API Key policy", source))?;
            let version_no =
                current
                    .0
                    .checked_add(1)
                    .ok_or_else(|| LifecycleRepositoryError::Invariant {
                        reason: "API Key policy version overflow".to_string(),
                    })?;
            let revision =
                key.revision
                    .checked_add(1)
                    .ok_or_else(|| LifecycleRepositoryError::Invariant {
                        reason: "API Key revision overflow".to_string(),
                    })?;
            let version_id = $id_generator.generate_id();
            diesel_async::RunQueryDsl::execute(
                diesel::insert_into(api_key_version::table).values((
                    api_key_version::dsl::id.eq(version_id),
                    api_key_version::dsl::api_key_id.eq(key.id),
                    api_key_version::dsl::version_no.eq(version_no),
                    api_key_version::dsl::name.eq(&current.1),
                    api_key_version::dsl::is_enabled.eq(current.2),
                    api_key_version::dsl::expires_at.eq(current.3),
                    api_key_version::dsl::default_action.eq(current.4),
                    api_key_version::dsl::rate_limit_rpm.eq(current.5),
                    api_key_version::dsl::max_concurrent_requests.eq(current.6),
                    api_key_version::dsl::quota_daily_requests.eq(current.7),
                    api_key_version::dsl::quota_daily_tokens.eq(current.8),
                    api_key_version::dsl::quota_monthly_tokens.eq(current.9),
                    api_key_version::dsl::created_at.eq($now),
                )),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("append lifecycle API Key policy", source))?;
            for (order, enabled, effect, scope, provider_id, model_id, logical_id, note) in
                current_rules
            {
                diesel_async::RunQueryDsl::execute(
                    diesel::insert_into(api_key_version_acl_rule::table).values((
                        api_key_version_acl_rule::dsl::api_key_version_id.eq(version_id),
                        api_key_version_acl_rule::dsl::rule_order.eq(order),
                        api_key_version_acl_rule::dsl::is_enabled
                            .eq(enabled && !logical_id.is_some_and(|id| logical_ids.contains(&id))),
                        api_key_version_acl_rule::dsl::effect.eq(effect),
                        api_key_version_acl_rule::dsl::target_kind.eq(scope),
                        api_key_version_acl_rule::dsl::provider_id.eq(provider_id),
                        api_key_version_acl_rule::dsl::model_id.eq(model_id),
                        api_key_version_acl_rule::dsl::logical_model_id.eq(logical_id),
                        api_key_version_acl_rule::dsl::note.eq(note),
                    )),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("copy lifecycle API Key ACL", source))?;
            }
            let affected = diesel_async::RunQueryDsl::execute(
                diesel::update(
                    api_key::table
                        .filter(api_key::dsl::id.eq(key.id))
                        .filter(api_key::dsl::current_version_id.eq(key.current_version_id))
                        .filter(api_key::dsl::revision.eq(key.revision))
                        .filter(api_key::dsl::deleted_at.is_null()),
                )
                .set((
                    api_key::dsl::current_version_id.eq(version_id),
                    api_key::dsl::current_name.eq(&current.1),
                    api_key::dsl::revision.eq(revision),
                    api_key::dsl::updated_at.eq($now),
                )),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("switch lifecycle API Key policy", source))?;
            if affected != 1 {
                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                    operation: LifecycleOperation::DeleteLogicalModel,
                    root: LifecycleRoot {
                        kind: LifecycleRootKind::LogicalModel,
                        id: *logical_ids.iter().next().unwrap_or(&key.id),
                    },
                });
            }
        }
    }};
}

pub struct LogicalModelLifecycleRepository;

impl LogicalModelLifecycleRepository {
    pub async fn quick_publish(
        database: &DatabaseRuntime,
        target_model_id: i64,
        requested_name: Option<String>,
    ) -> Result<QuickPublishRepositoryOutcome, LifecycleRepositoryError> {
        Self::quick_publish_with_time(database, target_model_id, requested_name, None).await
    }

    #[cfg(test)]
    async fn quick_publish_at(
        database: &DatabaseRuntime,
        target_model_id: i64,
        requested_name: Option<String>,
        now: i64,
    ) -> Result<QuickPublishRepositoryOutcome, LifecycleRepositoryError> {
        Self::quick_publish_with_time(database, target_model_id, requested_name, Some(now)).await
    }

    async fn quick_publish_with_time(
        database: &DatabaseRuntime,
        target_model_id: i64,
        requested_name: Option<String>,
        forced_now: Option<i64>,
    ) -> Result<QuickPublishRepositoryOutcome, LifecycleRepositoryError> {
        let logical_model_id = database.id_generator().generate_id();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        let state = load_current_state!(conn);
                        let before = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        let target = state
                            .models
                            .iter()
                            .find(|row| row.id == target_model_id)
                            .ok_or(LifecycleRepositoryError::NotFound {
                                kind: LifecycleRootKind::Model,
                                id: target_model_id,
                            })?
                            .as_model();
                        let name = normalize_logical_model_name(
                            requested_name
                                .clone()
                                .unwrap_or_else(|| target.model_name.clone()),
                        )?;
                        if let Some(existing) = state
                            .logical_models
                            .iter()
                            .find(|row| row.name == name)
                            .map(LogicalRow::as_logical_model)
                        {
                            return match plan_quick_publish(Some(name), &target, Some(&existing))? {
                                QuickPublishPlan::Unchanged { .. } => {
                                    Ok(QuickPublishRepositoryOutcome::Unchanged {
                                        logical_model: existing,
                                    })
                                }
                                QuickPublishPlan::SwitchRequiresConfirmation {
                                    current_target_model_id,
                                    requested_target_model_id,
                                    expected_revision,
                                    ..
                                } => {
                                    let root = LifecycleRoot {
                                        kind: LifecycleRootKind::LogicalModel,
                                        id: existing.id,
                                    };
                                    let transition = LifecycleTargetTransition {
                                        logical_model_id: existing.id,
                                        current_target_model_id,
                                        requested_target_model_id,
                                        expected_revision,
                                    };
                                    let preview = build_preview(
                                        &state,
                                        &before,
                                        LifecycleOperation::TargetSwitch,
                                        root,
                                        Some(transition),
                                        false,
                                    )?;
                                    Ok(QuickPublishRepositoryOutcome::SwitchRequiresConfirmation {
                                        logical_model: existing,
                                        preview,
                                    })
                                }
                                QuickPublishPlan::Create { .. } => {
                                    Err(LifecycleRepositoryError::Invariant {
                                        reason: "existing quick-publish name planned creation"
                                            .to_string(),
                                    })
                                }
                            };
                        }
                        ensure_public_name_available(&before, &name, None)?;
                        let now =
                            forced_now.unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                        let logical = LogicalModel::try_create(
                            logical_model_id,
                            CreateLogicalModelInput {
                                name: name.clone(),
                                description: None,
                                target_model_id,
                                is_enabled: true,
                            },
                            &target,
                            now,
                        )?;
                        let inserted = diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(logical_model::table)
                                .values((
                                    logical_model::dsl::id.eq(logical.id),
                                    logical_model::dsl::current_version_id.eq(logical.id),
                                    logical_model::dsl::current_public_name.eq(&logical.name),
                                    logical_model::dsl::model_kind
                                        .eq(DbModelKind::from(logical.model_kind.clone())),
                                    logical_model::dsl::description.eq(&logical.description),
                                    logical_model::dsl::revision.eq(logical.revision),
                                    logical_model::dsl::deleted_at.eq(logical.deleted_at),
                                    logical_model::dsl::created_at.eq(logical.created_at),
                                    logical_model::dsl::updated_at.eq(logical.updated_at),
                                ))
                                .on_conflict_do_nothing(),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("create quick-published Logical Model", source)
                        })?;
                        if inserted != 1 {
                            return Err(LifecycleRepositoryError::NameConflict { name });
                        }
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(logical_model_version::table).values((
                                logical_model_version::dsl::id.eq(logical.id),
                                logical_model_version::dsl::logical_model_id.eq(logical.id),
                                logical_model_version::dsl::version_no.eq(1_i64),
                                logical_model_version::dsl::public_name.eq(&logical.name),
                                logical_model_version::dsl::target_model_id.eq(target_model_id),
                                logical_model_version::dsl::is_enabled.eq(true),
                                logical_model_version::dsl::created_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("create quick-published Version", source))?;
                        let after = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        validate_final_state(&public_name_root(logical.id), &before, &after)?;
                        Ok(QuickPublishRepositoryOutcome::Created {
                            logical_model: logical,
                        })
                    })
                })
            })
            .await
    }

    pub async fn preview_target_switch(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        target_model_id: i64,
        expected_revision: i64,
    ) -> Result<LifecyclePreview, LifecycleRepositoryError> {
        Self::preview_target_switch_with_semantics(
            database,
            logical_model_id,
            target_model_id,
            expected_revision,
            false,
        )
        .await
    }

    pub async fn preview_target_switch_for_apply(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        target_model_id: i64,
        expected_revision: i64,
    ) -> Result<LifecyclePreview, LifecycleRepositoryError> {
        Self::preview_target_switch_with_semantics(
            database,
            logical_model_id,
            target_model_id,
            expected_revision,
            true,
        )
        .await
    }

    async fn preview_target_switch_with_semantics(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        target_model_id: i64,
        expected_revision: i64,
        conflict: bool,
    ) -> Result<LifecyclePreview, LifecycleRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        let state = load_current_state!(conn);
                        let logical = state
                            .logical_models
                            .iter()
                            .find(|row| row.id == logical_model_id)
                            .ok_or_else(|| {
                                root_error(
                                    LifecycleOperation::TargetSwitch,
                                    LifecycleRootKind::LogicalModel,
                                    logical_model_id,
                                    conflict,
                                )
                            })?;
                        let before = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        build_preview(
                            &state,
                            &before,
                            LifecycleOperation::TargetSwitch,
                            LifecycleRoot {
                                kind: LifecycleRootKind::LogicalModel,
                                id: logical_model_id,
                            },
                            Some(LifecycleTargetTransition {
                                logical_model_id,
                                current_target_model_id: logical.target_model_id,
                                requested_target_model_id: target_model_id,
                                expected_revision,
                            }),
                            conflict,
                        )
                    })
                })
            })
            .await
    }

    pub async fn apply_target_switch(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        target_model_id: i64,
        expected_revision: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        Self::apply_target_switch_with_time(
            database,
            logical_model_id,
            target_model_id,
            expected_revision,
            contract_version,
            state_fingerprint,
            None,
        )
        .await
    }

    #[cfg(test)]
    async fn apply_target_switch_at(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        target_model_id: i64,
        expected_revision: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
        now: i64,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        Self::apply_target_switch_with_time(
            database,
            logical_model_id,
            target_model_id,
            expected_revision,
            contract_version,
            state_fingerprint,
            Some(now),
        )
        .await
    }

    async fn apply_target_switch_with_time(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        target_model_id: i64,
        expected_revision: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
        forced_now: Option<i64>,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        let new_version_id = database.id_generator().generate_id();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        let state = load_current_state!(conn);
                        let logical = state
                            .logical_models
                            .iter()
                            .find(|row| row.id == logical_model_id)
                            .ok_or_else(|| {
                                root_error(
                                    LifecycleOperation::TargetSwitch,
                                    LifecycleRootKind::LogicalModel,
                                    logical_model_id,
                                    true,
                                )
                            })?
                            .clone();
                        let before = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        let preview = build_preview(
                            &state,
                            &before,
                            LifecycleOperation::TargetSwitch,
                            LifecycleRoot {
                                kind: LifecycleRootKind::LogicalModel,
                                id: logical_model_id,
                            },
                            Some(LifecycleTargetTransition {
                                logical_model_id,
                                current_target_model_id: logical.target_model_id,
                                requested_target_model_id: target_model_id,
                                expected_revision,
                            }),
                            true,
                        )?;
                        ensure_preview_matches(&preview, contract_version, state_fingerprint)?;
                        let now =
                            forced_now.unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                        if logical.target_model_id == target_model_id {
                            let receipt = lifecycle_receipt(
                                LifecycleOperation::TargetSwitch,
                                preview.projection.root().clone(),
                                &preview.projection,
                                Some(logical.revision),
                                now,
                            )?;
                            return Ok(LifecycleApplyResult {
                                receipt,
                                changed: false,
                                logical_model: Some(logical.as_logical_model()),
                            });
                        }
                        let new_revision = logical
                            .revision
                            .checked_add(1)
                            .ok_or(LogicalModelValidationError::RevisionOverflow)?;
                        let version_no = logical
                            .version_no
                            .checked_add(1)
                            .ok_or(LogicalModelValidationError::RevisionOverflow)?;
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(logical_model_version::table).values((
                                logical_model_version::dsl::id.eq(new_version_id),
                                logical_model_version::dsl::logical_model_id.eq(logical_model_id),
                                logical_model_version::dsl::version_no.eq(version_no),
                                logical_model_version::dsl::public_name.eq(&logical.name),
                                logical_model_version::dsl::target_model_id.eq(target_model_id),
                                logical_model_version::dsl::is_enabled.eq(logical.is_enabled),
                                logical_model_version::dsl::created_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("append target-switch Version", source))?;
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                logical_model::table
                                    .filter(logical_model::dsl::id.eq(logical_model_id))
                                    .filter(logical_model::dsl::revision.eq(expected_revision))
                                    .filter(
                                        logical_model::dsl::current_version_id
                                            .eq(logical.current_version_id),
                                    )
                                    .filter(logical_model::dsl::deleted_at.is_null()),
                            )
                            .set((
                                logical_model::dsl::current_version_id.eq(new_version_id),
                                logical_model::dsl::current_public_name.eq(&logical.name),
                                logical_model::dsl::revision.eq(new_revision),
                                logical_model::dsl::updated_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("commit target switch", source))?;
                        if affected != 1 {
                            return Err(root_error(
                                LifecycleOperation::TargetSwitch,
                                LifecycleRootKind::LogicalModel,
                                logical_model_id,
                                true,
                            ));
                        }
                        let after = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        validate_projected_final_state(
                            preview.projection.public_name_impact(),
                            &after,
                        )?;
                        let mut result = logical.as_logical_model();
                        result.target_model_id = target_model_id;
                        result.revision = new_revision;
                        result.updated_at = now;
                        let receipt = lifecycle_receipt(
                            LifecycleOperation::TargetSwitch,
                            preview.projection.root().clone(),
                            &preview.projection,
                            Some(new_revision),
                            now,
                        )?;
                        Ok(LifecycleApplyResult {
                            receipt,
                            changed: true,
                            logical_model: Some(result),
                        })
                    })
                })
            })
            .await
    }

    pub async fn preview_delete_logical_model(
        database: &DatabaseRuntime,
        logical_model_id: i64,
    ) -> Result<LifecyclePreview, LifecycleRepositoryError> {
        Self::preview_delete(database, LifecycleRootKind::LogicalModel, logical_model_id).await
    }

    pub async fn preview_delete_model(
        database: &DatabaseRuntime,
        model_id: i64,
    ) -> Result<LifecyclePreview, LifecycleRepositoryError> {
        Self::preview_delete(database, LifecycleRootKind::Model, model_id).await
    }

    pub async fn preview_delete_provider(
        database: &DatabaseRuntime,
        provider_id: i64,
    ) -> Result<LifecyclePreview, LifecycleRepositoryError> {
        Self::preview_delete(database, LifecycleRootKind::Provider, provider_id).await
    }

    async fn preview_delete(
        database: &DatabaseRuntime,
        kind: LifecycleRootKind,
        id: i64,
    ) -> Result<LifecyclePreview, LifecycleRepositoryError> {
        let operation = match kind {
            LifecycleRootKind::LogicalModel => LifecycleOperation::DeleteLogicalModel,
            LifecycleRootKind::Model => LifecycleOperation::DeleteModel,
            LifecycleRootKind::Provider => LifecycleOperation::DeleteProvider,
        };
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        let state = load_current_state!(conn);
                        let before = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        build_preview(
                            &state,
                            &before,
                            operation,
                            LifecycleRoot { kind, id },
                            None,
                            false,
                        )
                    })
                })
            })
            .await
    }

    pub async fn apply_delete_logical_model(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        Self::apply_delete_with_time(
            database,
            LifecycleRootKind::LogicalModel,
            logical_model_id,
            contract_version,
            state_fingerprint,
            None,
        )
        .await
    }

    pub async fn apply_delete_model(
        database: &DatabaseRuntime,
        model_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        Self::apply_delete_with_time(
            database,
            LifecycleRootKind::Model,
            model_id,
            contract_version,
            state_fingerprint,
            None,
        )
        .await
    }

    pub async fn apply_delete_provider(
        database: &DatabaseRuntime,
        provider_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        Self::apply_delete_with_time(
            database,
            LifecycleRootKind::Provider,
            provider_id,
            contract_version,
            state_fingerprint,
            None,
        )
        .await
    }

    async fn apply_delete_with_time(
        database: &DatabaseRuntime,
        kind: LifecycleRootKind,
        id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
        forced_now: Option<i64>,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        let operation = match kind {
            LifecycleRootKind::LogicalModel => LifecycleOperation::DeleteLogicalModel,
            LifecycleRootKind::Model => LifecycleOperation::DeleteModel,
            LifecycleRootKind::Provider => LifecycleOperation::DeleteProvider,
        };
        let id_generator = database.id_generator().clone();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        let state = load_current_state!(conn);
                        let before = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        let preview = build_preview(
                            &state,
                            &before,
                            operation,
                            LifecycleRoot { kind, id },
                            None,
                            true,
                        )?;
                        ensure_preview_matches(&preview, contract_version, state_fingerprint)?;
                        for logical in preview.projection.logical_models() {
                            logical
                                .revision
                                .checked_add(1)
                                .ok_or(LogicalModelValidationError::RevisionOverflow)?;
                        }
                        let now =
                            forced_now.unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                        let logical_ids = preview
                            .projection
                            .logical_models()
                            .iter()
                            .map(|row| row.id)
                            .collect::<BTreeSet<_>>();
                        append_disabled_acl_versions!(conn, state, logical_ids, id_generator, now);
                        let logical_ids = preview
                            .projection
                            .logical_models()
                            .iter()
                            .map(|row| row.id)
                            .collect::<Vec<_>>();
                        if !logical_ids.is_empty() {
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    logical_model::table
                                        .filter(logical_model::dsl::id.eq_any(&logical_ids))
                                        .filter(logical_model::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    logical_model::dsl::deleted_at.eq(Some(now)),
                                    logical_model::dsl::revision
                                        .eq(logical_model::dsl::revision + 1_i64),
                                    logical_model::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("delete lifecycle Logical Models", source)
                            })?;
                            if affected != logical_ids.len() {
                                return Err(root_error(operation, kind, id, true));
                            }
                        }
                        let model_ids = if kind == LifecycleRootKind::Provider {
                            preview
                                .projection
                                .physical_models()
                                .iter()
                                .map(|row| row.id)
                                .collect::<Vec<_>>()
                        } else if kind == LifecycleRootKind::Model {
                            vec![id]
                        } else {
                            Vec::new()
                        };
                        if !model_ids.is_empty() {
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    model::table
                                        .filter(model::dsl::id.eq_any(&model_ids))
                                        .filter(model::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    model::dsl::deleted_at.eq(Some(now)),
                                    model::dsl::revision.eq(model::dsl::revision + 1_i64),
                                    model::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete lifecycle Models", source))?;
                            if affected != model_ids.len() {
                                return Err(root_error(operation, kind, id, true));
                            }
                        }
                        if kind == LifecycleRootKind::Provider {
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    provider::table
                                        .filter(provider::dsl::id.eq(id))
                                        .filter(provider::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    provider::dsl::deleted_at.eq(Some(now)),
                                    provider::dsl::revision.eq(provider::dsl::revision + 1_i64),
                                    provider::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete lifecycle Provider", source))?;
                            if affected != 1 {
                                return Err(root_error(operation, kind, id, true));
                            }
                            let source_ids = state
                                .sources
                                .iter()
                                .filter(|row| row.provider_id == id)
                                .map(|row| row.id)
                                .collect::<Vec<_>>();
                            if !source_ids.is_empty() {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        upstream_source::table
                                            .filter(upstream_source::dsl::id.eq_any(&source_ids))
                                            .filter(upstream_source::dsl::deleted_at.is_null()),
                                    )
                                    .set((
                                        upstream_source::dsl::deleted_at.eq(Some(now)),
                                        upstream_source::dsl::revision
                                            .eq(upstream_source::dsl::revision + 1_i64),
                                        upstream_source::dsl::updated_at.eq(now),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("delete lifecycle Sources", source))?;
                                diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        request_patch_variant::table
                                            .filter(
                                                request_patch_variant::dsl::source_id
                                                    .eq_any(&source_ids),
                                            )
                                            .filter(
                                                request_patch_variant::dsl::deleted_at.is_null(),
                                            ),
                                    )
                                    .set((
                                        request_patch_variant::dsl::deleted_at.eq(Some(now)),
                                        request_patch_variant::dsl::revision
                                            .eq(request_patch_variant::dsl::revision + 1_i64),
                                        request_patch_variant::dsl::updated_at.eq(now),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("delete lifecycle Request Patch Variants", source)
                                })?;
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    provider_credential::table
                                        .filter(provider_credential::dsl::provider_id.eq(id))
                                        .filter(provider_credential::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    provider_credential::dsl::is_enabled.eq(false),
                                    provider_credential::dsl::deleted_at.eq(Some(now)),
                                    provider_credential::dsl::secret_ciphertext
                                        .eq(Option::<Vec<u8>>::None),
                                    provider_credential::dsl::secret_nonce
                                        .eq(Option::<Vec<u8>>::None),
                                    provider_credential::dsl::secret_format_version
                                        .eq(Option::<i32>::None),
                                    provider_credential::dsl::secret_key_fingerprint
                                        .eq(Option::<String>::None),
                                    provider_credential::dsl::secret_hmac
                                        .eq(Option::<String>::None),
                                    provider_credential::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("delete lifecycle Provider Credentials", source)
                            })?;
                        }
                        let after = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        validate_projected_final_state(
                            preview.projection.public_name_impact(),
                            &after,
                        )?;
                        let receipt = lifecycle_receipt(
                            operation,
                            preview.projection.root().clone(),
                            &preview.projection,
                            None,
                            now,
                        )?;
                        Ok(LifecycleApplyResult {
                            receipt,
                            changed: true,
                            logical_model: None,
                        })
                    })
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests;
