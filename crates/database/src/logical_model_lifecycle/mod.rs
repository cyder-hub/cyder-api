use chrono::Utc;
use cyder_domain::{
    enums::ModelKind,
    logical_model::{
        LogicalModel, LogicalModelTargetSwitchPlan, LogicalModelValidationError,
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
    db_object_no_default,
    error::PersistenceError,
    logical_public_name::{
        LogicalPublicNameDatabaseSnapshot, LogicalPublicNameRepositoryError,
        ensure_public_name_available, load_logical_public_name_snapshot_async,
        validate_final_state, validate_projected_final_state,
    },
    runtime::{DatabaseRuntime, DatabaseWorkload},
};

db_object_no_default! {
    #[derive(Queryable, Selectable, Debug, Clone)]
    #[diesel(table_name = provider)]
    pub struct LifecycleProviderRow {
        pub(crate) id: i64,
        pub(crate) provider_key: String,
        pub(crate) name: String,
        pub(crate) is_enabled: bool,
        pub(crate) deleted_at: Option<i64>,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Debug, Clone)]
    #[diesel(table_name = model)]
    pub struct LifecycleModelRow {
        pub(crate) id: i64,
        pub(crate) provider_id: i64,
        pub(crate) model_name: String,
        #[diesel(deserialize_as = crate::schema::db_enum::DbModelKind)]
        pub(crate) model_kind: ModelKind,
        pub(crate) is_enabled: bool,
        pub(crate) is_direct_access_enabled: bool,
        pub(crate) deleted_at: Option<i64>,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Debug, Clone)]
    #[diesel(table_name = logical_model)]
    pub struct LifecycleLogicalModelRow {
        pub(crate) id: i64,
        pub(crate) name: String,
        pub(crate) description: Option<String>,
        #[diesel(deserialize_as = crate::schema::db_enum::DbModelKind)]
        #[diesel(serialize_as = crate::schema::db_enum::DbModelKind)]
        pub(crate) model_kind: ModelKind,
        pub(crate) target_model_id: i64,
        pub(crate) is_enabled: bool,
        pub(crate) revision: i64,
        pub(crate) deleted_at: Option<i64>,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Debug, Clone)]
    #[diesel(table_name = api_key)]
    pub struct LifecycleApiKeyRow {
        pub(crate) id: i64,
        pub(crate) name: String,
        pub(crate) is_enabled: bool,
        pub(crate) deleted_at: Option<i64>,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Debug, Clone)]
    #[diesel(table_name = api_key_acl_rule)]
    pub struct LifecycleAclRuleRow {
        pub(crate) id: i64,
        pub(crate) api_key_id: i64,
        pub(crate) logical_model_id: Option<i64>,
        pub(crate) is_enabled: bool,
        pub(crate) deleted_at: Option<i64>,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Debug, Clone)]
    #[diesel(table_name = upstream_source)]
    pub struct LifecycleSourceRow {
        pub(crate) id: i64,
        pub(crate) provider_id: i64,
        pub(crate) is_enabled: bool,
        pub(crate) is_default: bool,
        pub(crate) deleted_at: Option<i64>,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Debug, Clone)]
    #[diesel(table_name = provider_api_key)]
    pub struct LifecycleProviderApiKeyRow {
        pub(crate) id: i64,
        pub(crate) provider_id: i64,
        pub(crate) is_enabled: bool,
        pub(crate) deleted_at: Option<i64>,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Debug, Clone)]
    #[diesel(table_name = request_patch_variant)]
    pub struct LifecyclePatchVariantRow {
        pub(crate) id: i64,
        pub(crate) source_id: i64,
        pub(crate) model_id: Option<i64>,
        pub(crate) enabled: bool,
        pub(crate) expose_in_models: bool,
        pub(crate) deleted_at: Option<i64>,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Debug, Clone)]
    #[diesel(table_name = request_patch_rule)]
    pub struct LifecyclePatchRuleRow {
        pub(crate) id: i64,
        pub(crate) variant_id: i64,
        pub(crate) deleted_at: Option<i64>,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Debug, Clone)]
    #[diesel(table_name = model_rate_card_binding)]
    pub struct LifecycleRateCardBindingRow {
        pub(crate) model_id: i64,
        pub(crate) rate_card_id: i64,
        pub(crate) revision: i64,
        pub(crate) updated_at: i64,
    }
}

impl From<LifecycleProviderRow> for LifecycleProviderState {
    fn from(value: LifecycleProviderRow) -> Self {
        Self {
            id: value.id,
            provider_key: value.provider_key,
            provider_name: value.name,
            is_enabled: value.is_enabled,
            updated_at: value.updated_at,
            deleted_at: value.deleted_at,
        }
    }
}

impl From<LifecycleModelRow> for LifecyclePhysicalModelState {
    fn from(value: LifecycleModelRow) -> Self {
        Self {
            id: value.id,
            provider_id: value.provider_id,
            model_name: value.model_name,
            model_kind: value.model_kind,
            is_enabled: value.is_enabled,
            is_direct_access_enabled: value.is_direct_access_enabled,
            updated_at: value.updated_at,
            deleted_at: value.deleted_at,
        }
    }
}

impl From<LifecycleLogicalModelRow> for LifecycleLogicalModelState {
    fn from(value: LifecycleLogicalModelRow) -> Self {
        Self {
            id: value.id,
            name: value.name,
            model_kind: value.model_kind,
            target_model_id: value.target_model_id,
            is_enabled: value.is_enabled,
            revision: value.revision,
            updated_at: value.updated_at,
            deleted_at: value.deleted_at,
        }
    }
}

impl From<LifecycleLogicalModelRow> for LogicalModel {
    fn from(value: LifecycleLogicalModelRow) -> Self {
        Self {
            id: value.id,
            name: value.name,
            description: value.description,
            model_kind: value.model_kind,
            target_model_id: value.target_model_id,
            is_enabled: value.is_enabled,
            revision: value.revision,
            deleted_at: value.deleted_at,
            created_at: value.created_at,
            updated_at: value.updated_at,
        }
    }
}

impl From<&LifecycleLogicalModelRow> for LogicalModel {
    fn from(value: &LifecycleLogicalModelRow) -> Self {
        value.clone().into()
    }
}

impl From<&LogicalModel> for LifecycleLogicalModelRow {
    fn from(value: &LogicalModel) -> Self {
        Self {
            id: value.id,
            name: value.name.clone(),
            description: value.description.clone(),
            model_kind: value.model_kind,
            target_model_id: value.target_model_id,
            is_enabled: value.is_enabled,
            revision: value.revision,
            deleted_at: value.deleted_at,
            created_at: value.created_at,
            updated_at: value.updated_at,
        }
    }
}

impl From<LifecycleApiKeyRow> for LifecycleApiKeyState {
    fn from(value: LifecycleApiKeyRow) -> Self {
        Self {
            id: value.id,
            name: value.name,
            is_enabled: value.is_enabled,
            updated_at: value.updated_at,
            deleted_at: value.deleted_at,
        }
    }
}

impl TryFrom<LifecycleAclRuleRow> for LifecycleAclRuleState {
    type Error = LifecycleRepositoryError;

    fn try_from(value: LifecycleAclRuleRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: value.id,
            api_key_id: value.api_key_id,
            logical_model_id: value.logical_model_id.ok_or_else(|| {
                LifecycleRepositoryError::Invariant {
                    reason: format!(
                        "Logical lifecycle ACL rule {} has no logical_model_id",
                        value.id
                    ),
                }
            })?,
            is_enabled: value.is_enabled,
            updated_at: value.updated_at,
            deleted_at: value.deleted_at,
        })
    }
}

impl LifecycleModelRow {
    fn as_model(&self) -> Model {
        Model {
            id: self.id,
            provider_id: self.provider_id,
            model_name: self.model_name.clone(),
            real_model_name: None,
            model_kind: self.model_kind,
            source_selection_mode: String::new(),
            billing_mode: cyder_domain::enums::BillingMode::Free,
            deleted_at: self.deleted_at,
            is_enabled: self.is_enabled,
            is_direct_access_enabled: self.is_direct_access_enabled,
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

fn map_logical_validation(
    logical_model_id: i64,
    error: LogicalModelValidationError,
) -> LifecycleRepositoryError {
    match error {
        LogicalModelValidationError::RevisionConflict { expected, actual } => {
            LifecycleRepositoryError::RevisionConflict {
                logical_model_id,
                expected,
                actual,
            }
        }
        other => LifecycleRepositoryError::LogicalValidation(other),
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

fn missing_root_or_conflict(
    kind: LifecycleRootKind,
    id: i64,
    operation: LifecycleOperation,
    conflict_on_missing: bool,
) -> LifecycleRepositoryError {
    if conflict_on_missing {
        LifecycleRepositoryError::LifecycleStateConflict {
            operation,
            root: LifecycleRoot { kind, id },
        }
    } else {
        LifecycleRepositoryError::NotFound { kind, id }
    }
}

fn lifecycle_receipt(
    operation: LifecycleOperation,
    root: LifecycleRoot,
    projection: &LifecycleStateProjectionV2,
    resulting_logical_revision: Option<i64>,
    committed_at: i64,
) -> Result<LifecycleApplyReceipt, LifecycleRepositoryError> {
    LifecycleApplyReceipt::try_new(LifecycleApplyReceipt {
        operation,
        root,
        affected_provider_ids: projection
            .providers()
            .iter()
            .map(|value| value.id)
            .collect(),
        affected_model_ids: projection
            .physical_models()
            .iter()
            .map(|value| value.id)
            .collect(),
        affected_logical_model_ids: projection
            .logical_models()
            .iter()
            .map(|value| value.id)
            .collect(),
        affected_acl_rule_ids: projection
            .acl_rules()
            .iter()
            .map(|value| value.id)
            .collect(),
        affected_api_key_ids: projection.api_keys().iter().map(|value| value.id).collect(),
        resulting_logical_revision,
        committed_at,
    })
    .map_err(Into::into)
}

fn ensure_logical_revisions_can_advance(
    projection: &LifecycleStateProjectionV2,
) -> Result<(), LifecycleRepositoryError> {
    for logical in projection.logical_models() {
        logical
            .revision
            .checked_add(1)
            .ok_or(LogicalModelValidationError::RevisionOverflow)?;
    }
    Ok(())
}

fn logical_public_name_mutation_root(logical_model_id: i64) -> LogicalPublicNameImpactRoot {
    LogicalPublicNameImpactRoot {
        kind: LogicalPublicNameImpactRootKind::LogicalModel,
        id: logical_model_id,
        affected_logical_model_ids: vec![logical_model_id],
        affected_source_ids: Vec::new(),
        affected_variant_ids: Vec::new(),
    }
}

fn build_lifecycle_public_name_impact(
    operation: LifecycleOperation,
    root: &LifecycleRoot,
    target_transition: Option<&LifecycleTargetTransition>,
    before: &LogicalPublicNameDatabaseSnapshot,
) -> Result<cyder_domain::logical_model::LogicalPublicNameImpactV1, LifecycleRepositoryError> {
    let impact_operation = match operation {
        LifecycleOperation::TargetSwitch => LogicalPublicNameImpactOperation::TargetSwitch,
        LifecycleOperation::DeleteLogicalModel => LogicalPublicNameImpactOperation::LogicalDelete,
        LifecycleOperation::DeleteModel => LogicalPublicNameImpactOperation::ModelDelete,
        LifecycleOperation::DeleteProvider => LogicalPublicNameImpactOperation::ProviderDelete,
        LifecycleOperation::QuickPublish => {
            return Err(LifecycleRepositoryError::Invariant {
                reason: "QuickPublish create/no-op does not use a destructive lifecycle impact"
                    .to_string(),
            });
        }
    };
    let impact_root_kind = match root.kind {
        LifecycleRootKind::LogicalModel => LogicalPublicNameImpactRootKind::LogicalModel,
        LifecycleRootKind::Model => LogicalPublicNameImpactRootKind::Model,
        LifecycleRootKind::Provider => LogicalPublicNameImpactRootKind::Provider,
    };

    let mut after = before.clone();
    match operation {
        LifecycleOperation::TargetSwitch => {
            let transition =
                target_transition.ok_or_else(|| LifecycleRepositoryError::Invariant {
                    reason: "target switch public-name impact is missing its transition"
                        .to_string(),
                })?;
            let logical = after
                .state
                .logical_models
                .iter_mut()
                .find(|logical| logical.logical_model_id == transition.logical_model_id)
                .ok_or_else(|| LifecycleRepositoryError::Invariant {
                    reason: format!(
                        "target switch public-name state is missing Logical Model {}",
                        transition.logical_model_id
                    ),
                })?;
            logical.target_model_id = transition.requested_target_model_id;
        }
        LifecycleOperation::DeleteLogicalModel => {
            if let Some(logical) = after
                .state
                .logical_models
                .iter_mut()
                .find(|logical| logical.logical_model_id == root.id)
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
                .filter(|model| model.provider_id == root.id)
                .map(|model| model.model_id)
                .collect::<std::collections::BTreeSet<_>>();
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
        LifecycleOperation::QuickPublish => unreachable!("handled above"),
    }
    after.registry = LogicalPublicNameRegistry::build(&after.state);

    let mut affected_logical_model_ids = std::collections::BTreeSet::new();
    if root.kind == LifecycleRootKind::LogicalModel {
        affected_logical_model_ids.insert(root.id);
    }
    let before_families = before
        .registry
        .families
        .iter()
        .map(|family| (family.logical_model_id, family))
        .collect::<std::collections::BTreeMap<_, _>>();
    let after_families = after
        .registry
        .families
        .iter()
        .map(|family| (family.logical_model_id, family))
        .collect::<std::collections::BTreeMap<_, _>>();
    for logical_model_id in before_families
        .keys()
        .chain(after_families.keys())
        .copied()
        .collect::<std::collections::BTreeSet<_>>()
    {
        if before_families.get(&logical_model_id) != after_families.get(&logical_model_id) {
            affected_logical_model_ids.insert(logical_model_id);
        }
    }
    let mut affected_source_ids = std::collections::BTreeSet::new();
    let mut affected_variant_ids = std::collections::BTreeSet::new();
    for family in before
        .registry
        .families
        .iter()
        .chain(after.registry.families.iter())
        .filter(|family| affected_logical_model_ids.contains(&family.logical_model_id))
    {
        affected_source_ids.extend(family.declared_source_ids.iter().copied());
        for provenance in family
            .entries
            .iter()
            .flat_map(|entry| entry.provenance.iter())
        {
            affected_source_ids.insert(provenance.source_id);
            affected_variant_ids.insert(provenance.variant_id);
        }
    }

    before
        .build_impact(
            impact_operation,
            LogicalPublicNameImpactRoot {
                kind: impact_root_kind,
                id: root.id,
                affected_logical_model_ids: affected_logical_model_ids.into_iter().collect(),
                affected_source_ids: affected_source_ids.into_iter().collect(),
                affected_variant_ids: affected_variant_ids.into_iter().collect(),
            },
            &after,
        )
        .map_err(|error| LifecycleRepositoryError::Invariant {
            reason: format!("failed to build Lifecycle V2 public-name impact: {error}"),
        })
}

fn build_preview(
    operation: LifecycleOperation,
    root: LifecycleRoot,
    target_transition: Option<LifecycleTargetTransition>,
    providers: Vec<LifecycleProviderRow>,
    models: Vec<LifecycleModelRow>,
    logical_models: Vec<LifecycleLogicalModelRow>,
    api_keys: Vec<LifecycleApiKeyRow>,
    acl_rules: Vec<LifecycleAclRuleRow>,
    dependents: Vec<LifecycleDependentState>,
    public_name_impact: cyder_domain::logical_model::LogicalPublicNameImpactV1,
) -> Result<LifecyclePreview, LifecycleRepositoryError> {
    LifecyclePreview::try_new(LifecycleStateProjectionV2Input {
        operation,
        root,
        target_transition,
        providers: providers.into_iter().map(Into::into).collect(),
        physical_models: models.into_iter().map(Into::into).collect(),
        logical_models: logical_models.into_iter().map(Into::into).collect(),
        api_keys: api_keys.into_iter().map(Into::into).collect(),
        acl_rules: acl_rules
            .into_iter()
            .map(TryInto::try_into)
            .collect::<Result<Vec<_>, _>>()?,
        dependents,
        public_name_impact,
    })
}

fn dependent_states(
    sources: Vec<LifecycleSourceRow>,
    provider_keys: Vec<LifecycleProviderApiKeyRow>,
    variants: Vec<LifecyclePatchVariantRow>,
    rules: Vec<LifecyclePatchRuleRow>,
    bindings: Vec<LifecycleRateCardBindingRow>,
) -> Vec<LifecycleDependentState> {
    let mut result = Vec::with_capacity(
        sources.len() + provider_keys.len() + variants.len() + rules.len() + bindings.len(),
    );
    result.extend(sources.into_iter().map(|value| LifecycleDependentState {
        kind: LifecycleDependentKind::ProviderSource,
        id: value.id,
        owner_id: value.provider_id,
        related_id: None,
        revision: Some(i64::from(value.is_default)),
        is_enabled: Some(value.is_enabled),
        updated_at: value.updated_at,
        deleted_at: value.deleted_at,
    }));
    result.extend(
        provider_keys
            .into_iter()
            .map(|value| LifecycleDependentState {
                kind: LifecycleDependentKind::ProviderApiKey,
                id: value.id,
                owner_id: value.provider_id,
                related_id: None,
                revision: None,
                is_enabled: Some(value.is_enabled),
                updated_at: value.updated_at,
                deleted_at: value.deleted_at,
            }),
    );
    result.extend(variants.into_iter().map(|value| LifecycleDependentState {
        kind: LifecycleDependentKind::RequestPatchVariant,
        id: value.id,
        owner_id: value.source_id,
        related_id: value.model_id,
        revision: Some(i64::from(value.expose_in_models)),
        is_enabled: Some(value.enabled),
        updated_at: value.updated_at,
        deleted_at: value.deleted_at,
    }));
    result.extend(rules.into_iter().map(|value| LifecycleDependentState {
        kind: LifecycleDependentKind::RequestPatchRule,
        id: value.id,
        owner_id: value.variant_id,
        related_id: None,
        revision: None,
        is_enabled: None,
        updated_at: value.updated_at,
        deleted_at: value.deleted_at,
    }));
    result.extend(bindings.into_iter().map(|value| LifecycleDependentState {
        kind: LifecycleDependentKind::ModelRateCardBinding,
        id: value.model_id,
        owner_id: value.model_id,
        related_id: Some(value.rate_card_id),
        revision: Some(value.revision),
        is_enabled: None,
        updated_at: value.updated_at,
        deleted_at: None,
    }));
    result
}

macro_rules! load_acl_and_api_keys {
    ($conn:ident, $logical_ids:expr) => {{
        let logical_ids = $logical_ids;
        let acl_rows = if logical_ids.is_empty() {
            Vec::new()
        } else {
            lifecycle_load_locked!(
                api_key_acl_rule::table
                    .filter(api_key_acl_rule::dsl::logical_model_id.eq_any(&logical_ids))
                    .filter(api_key_acl_rule::dsl::deleted_at.is_null())
                    .order(api_key_acl_rule::dsl::id.asc())
                    .select(LifecycleAclRuleRowDb::as_select()),
                LifecycleAclRuleRowDb,
                "lock lifecycle Logical ACL rules"
            )
            .into_iter()
            .map(LifecycleAclRuleRowDb::from_db)
            .collect::<Vec<_>>()
        };
        let mut api_key_ids = acl_rows
            .iter()
            .map(|value| value.api_key_id)
            .collect::<Vec<_>>();
        api_key_ids.sort_unstable();
        api_key_ids.dedup();
        let api_key_rows = if api_key_ids.is_empty() {
            Vec::new()
        } else {
            lifecycle_load_locked!(
                api_key::table
                    .filter(api_key::dsl::id.eq_any(&api_key_ids))
                    .order(api_key::dsl::id.asc())
                    .select(LifecycleApiKeyRowDb::as_select()),
                LifecycleApiKeyRowDb,
                "lock lifecycle API keys"
            )
            .into_iter()
            .map(LifecycleApiKeyRowDb::from_db)
            .collect::<Vec<_>>()
        };
        if api_key_rows.len() != api_key_ids.len() {
            return Err(LifecycleRepositoryError::Invariant {
                reason: "Logical ACL references a missing API key".to_string(),
            });
        }
        (acl_rows, api_key_rows)
    }};
}

macro_rules! load_target_switch_snapshot {
    (
        $conn:ident,
        $logical_model_id:expr,
        $target_model_id:expr,
        $expected_revision:expr,
        $conflict_on_stale:expr
    ) => {{
        let operation = LifecycleOperation::TargetSwitch;
        let root = LifecycleRoot {
            kind: LifecycleRootKind::LogicalModel,
            id: $logical_model_id,
        };
        let logical_hint = diesel_async::RunQueryDsl::first::<LifecycleLogicalModelRowDb>(
            logical_model::table
                .filter(logical_model::dsl::id.eq($logical_model_id))
                .filter(logical_model::dsl::deleted_at.is_null())
                .select(LifecycleLogicalModelRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load target switch Logical Model hint", source))?
        .map(LifecycleLogicalModelRowDb::from_db)
        .ok_or_else(|| {
            missing_root_or_conflict(
                LifecycleRootKind::LogicalModel,
                $logical_model_id,
                operation,
                $conflict_on_stale,
            )
        })?;
        let mut target_ids = vec![logical_hint.target_model_id, $target_model_id];
        target_ids.sort_unstable();
        target_ids.dedup();
        let model_hints = diesel_async::RunQueryDsl::load::<LifecycleModelRowDb>(
            model::table
                .filter(model::dsl::id.eq_any(&target_ids))
                .filter(model::dsl::deleted_at.is_null())
                .select(LifecycleModelRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("load target switch Model hints", source))?
        .into_iter()
        .map(LifecycleModelRowDb::from_db)
        .collect::<Vec<_>>();
        if !model_hints.iter().any(|value| value.id == $target_model_id) {
            return Err(missing_root_or_conflict(
                LifecycleRootKind::Model,
                $target_model_id,
                operation,
                $conflict_on_stale,
            ));
        }
        if !model_hints
            .iter()
            .any(|value| value.id == logical_hint.target_model_id)
        {
            return Err(LifecycleRepositoryError::Invariant {
                reason: format!(
                    "Logical Model {} current target {} is missing or deleted",
                    $logical_model_id, logical_hint.target_model_id
                ),
            });
        }
        let mut provider_ids = model_hints
            .iter()
            .map(|value| value.provider_id)
            .collect::<Vec<_>>();
        provider_ids.sort_unstable();
        provider_ids.dedup();
        let provider_rows = lifecycle_load_locked!(
            provider::table
                .filter(provider::dsl::id.eq_any(&provider_ids))
                .filter(provider::dsl::deleted_at.is_null())
                .order(provider::dsl::id.asc())
                .select(LifecycleProviderRowDb::as_select()),
            LifecycleProviderRowDb,
            "lock target switch Providers"
        )
        .into_iter()
        .map(LifecycleProviderRowDb::from_db)
        .collect::<Vec<_>>();
        if provider_rows.len() != provider_ids.len() {
            return Err(missing_root_or_conflict(
                LifecycleRootKind::Model,
                $target_model_id,
                operation,
                $conflict_on_stale,
            ));
        }
        let model_rows = lifecycle_load_locked!(
            model::table
                .filter(model::dsl::id.eq_any(&target_ids))
                .filter(model::dsl::deleted_at.is_null())
                .order(model::dsl::id.asc())
                .select(LifecycleModelRowDb::as_select()),
            LifecycleModelRowDb,
            "lock target switch Models"
        )
        .into_iter()
        .map(LifecycleModelRowDb::from_db)
        .collect::<Vec<_>>();
        let logical_rows = lifecycle_load_locked!(
            logical_model::table
                .filter(logical_model::dsl::id.eq($logical_model_id))
                .filter(logical_model::dsl::deleted_at.is_null())
                .select(LifecycleLogicalModelRowDb::as_select()),
            LifecycleLogicalModelRowDb,
            "lock target switch Logical Model"
        )
        .into_iter()
        .map(LifecycleLogicalModelRowDb::from_db)
        .collect::<Vec<_>>();
        let logical_row = logical_rows.first().cloned().ok_or_else(|| {
            missing_root_or_conflict(
                LifecycleRootKind::LogicalModel,
                $logical_model_id,
                operation,
                $conflict_on_stale,
            )
        })?;
        if logical_row.revision != $expected_revision {
            if $conflict_on_stale {
                return Err(LifecycleRepositoryError::LifecycleStateConflict { operation, root });
            }
            return Err(LifecycleRepositoryError::RevisionConflict {
                logical_model_id: $logical_model_id,
                expected: $expected_revision,
                actual: logical_row.revision,
            });
        }
        if !model_rows
            .iter()
            .any(|value| value.id == logical_row.target_model_id)
        {
            if $conflict_on_stale {
                return Err(LifecycleRepositoryError::LifecycleStateConflict { operation, root });
            }
            return Err(LifecycleRepositoryError::Invariant {
                reason: "Logical Model target changed while building preview".to_string(),
            });
        }
        let requested_model = model_rows
            .iter()
            .find(|value| value.id == $target_model_id)
            .cloned()
            .ok_or_else(|| {
                missing_root_or_conflict(
                    LifecycleRootKind::Model,
                    $target_model_id,
                    operation,
                    $conflict_on_stale,
                )
            })?;
        if requested_model.model_kind != logical_row.model_kind {
            return Err(LifecycleRepositoryError::LogicalValidation(
                LogicalModelValidationError::TargetModelKindMismatch,
            ));
        }
        let (acl_rows, api_key_rows) = load_acl_and_api_keys!($conn, vec![$logical_model_id]);
        let transition = LifecycleTargetTransition {
            logical_model_id: $logical_model_id,
            current_target_model_id: logical_row.target_model_id,
            requested_target_model_id: $target_model_id,
            expected_revision: logical_row.revision,
        };
        let public_name_before =
            load_logical_public_name_snapshot_async!(&mut *$conn, lifecycle_load_locked);
        let public_name_impact = build_lifecycle_public_name_impact(
            operation,
            &root,
            Some(&transition),
            &public_name_before,
        )?;
        let preview = build_preview(
            operation,
            root,
            Some(transition),
            provider_rows,
            model_rows.clone(),
            logical_rows,
            api_key_rows,
            acl_rows,
            Vec::new(),
            public_name_impact,
        )?;
        (preview, logical_row, requested_model)
    }};
}

macro_rules! load_logical_delete_snapshot {
    ($conn:ident, $logical_model_id:expr, $conflict_on_missing:expr) => {{
        let operation = LifecycleOperation::DeleteLogicalModel;
        let root = LifecycleRoot {
            kind: LifecycleRootKind::LogicalModel,
            id: $logical_model_id,
        };
        let logical_hint = diesel_async::RunQueryDsl::first::<LifecycleLogicalModelRowDb>(
            logical_model::table
                .filter(logical_model::dsl::id.eq($logical_model_id))
                .filter(logical_model::dsl::deleted_at.is_null())
                .select(LifecycleLogicalModelRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load Logical deletion hint", source))?
        .map(LifecycleLogicalModelRowDb::from_db)
        .ok_or_else(|| {
            missing_root_or_conflict(
                LifecycleRootKind::LogicalModel,
                $logical_model_id,
                operation,
                $conflict_on_missing,
            )
        })?;
        let model_hint = diesel_async::RunQueryDsl::first::<LifecycleModelRowDb>(
            model::table
                .filter(model::dsl::id.eq(logical_hint.target_model_id))
                .filter(model::dsl::deleted_at.is_null())
                .select(LifecycleModelRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load Logical deletion Model hint", source))?
        .map(LifecycleModelRowDb::from_db)
        .ok_or_else(|| LifecycleRepositoryError::Invariant {
            reason: format!(
                "Logical Model {} target {} is missing or deleted",
                $logical_model_id, logical_hint.target_model_id
            ),
        })?;
        let provider_rows = lifecycle_load_locked!(
            provider::table
                .filter(provider::dsl::id.eq(model_hint.provider_id))
                .filter(provider::dsl::deleted_at.is_null())
                .select(LifecycleProviderRowDb::as_select()),
            LifecycleProviderRowDb,
            "lock Logical deletion Provider"
        )
        .into_iter()
        .map(LifecycleProviderRowDb::from_db)
        .collect::<Vec<_>>();
        if provider_rows.len() != 1 {
            return Err(LifecycleRepositoryError::Invariant {
                reason: format!(
                    "Logical Model {} target Provider {} is missing or deleted",
                    $logical_model_id, model_hint.provider_id
                ),
            });
        }
        let model_rows = lifecycle_load_locked!(
            model::table
                .filter(model::dsl::id.eq(logical_hint.target_model_id))
                .filter(model::dsl::deleted_at.is_null())
                .select(LifecycleModelRowDb::as_select()),
            LifecycleModelRowDb,
            "lock Logical deletion Model"
        )
        .into_iter()
        .map(LifecycleModelRowDb::from_db)
        .collect::<Vec<_>>();
        let logical_rows = lifecycle_load_locked!(
            logical_model::table
                .filter(logical_model::dsl::id.eq($logical_model_id))
                .filter(logical_model::dsl::deleted_at.is_null())
                .select(LifecycleLogicalModelRowDb::as_select()),
            LifecycleLogicalModelRowDb,
            "lock Logical deletion root"
        )
        .into_iter()
        .map(LifecycleLogicalModelRowDb::from_db)
        .collect::<Vec<_>>();
        if logical_rows.len() != 1
            || model_rows.len() != 1
            || logical_rows[0].target_model_id != model_rows[0].id
        {
            if $conflict_on_missing {
                return Err(LifecycleRepositoryError::LifecycleStateConflict { operation, root });
            }
            return Err(LifecycleRepositoryError::Invariant {
                reason: "Logical deletion target changed while building preview".to_string(),
            });
        }
        let (acl_rows, api_key_rows) = load_acl_and_api_keys!($conn, vec![$logical_model_id]);
        let public_name_before =
            load_logical_public_name_snapshot_async!(&mut *$conn, lifecycle_load_locked);
        let public_name_impact =
            build_lifecycle_public_name_impact(operation, &root, None, &public_name_before)?;
        build_preview(
            operation,
            root,
            None,
            provider_rows,
            model_rows,
            logical_rows,
            api_key_rows,
            acl_rows,
            Vec::new(),
            public_name_impact,
        )?
    }};
}

macro_rules! load_model_delete_snapshot {
    ($conn:ident, $model_id:expr, $conflict_on_missing:expr) => {{
        let operation = LifecycleOperation::DeleteModel;
        let root = LifecycleRoot {
            kind: LifecycleRootKind::Model,
            id: $model_id,
        };
        let model_hint = diesel_async::RunQueryDsl::first::<LifecycleModelRowDb>(
            model::table
                .filter(model::dsl::id.eq($model_id))
                .filter(model::dsl::deleted_at.is_null())
                .select(LifecycleModelRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load Model deletion hint", source))?
        .map(LifecycleModelRowDb::from_db)
        .ok_or_else(|| {
            missing_root_or_conflict(
                LifecycleRootKind::Model,
                $model_id,
                operation,
                $conflict_on_missing,
            )
        })?;
        let provider_rows = lifecycle_load_locked!(
            provider::table
                .filter(provider::dsl::id.eq(model_hint.provider_id))
                .filter(provider::dsl::deleted_at.is_null())
                .select(LifecycleProviderRowDb::as_select()),
            LifecycleProviderRowDb,
            "lock Model deletion Provider"
        )
        .into_iter()
        .map(LifecycleProviderRowDb::from_db)
        .collect::<Vec<_>>();
        if provider_rows.len() != 1 {
            return Err(LifecycleRepositoryError::Invariant {
                reason: format!(
                    "Model {} Provider {} is missing or deleted",
                    $model_id, model_hint.provider_id
                ),
            });
        }
        let model_rows = lifecycle_load_locked!(
            model::table
                .filter(model::dsl::id.eq($model_id))
                .filter(model::dsl::deleted_at.is_null())
                .select(LifecycleModelRowDb::as_select()),
            LifecycleModelRowDb,
            "lock Model deletion root"
        )
        .into_iter()
        .map(LifecycleModelRowDb::from_db)
        .collect::<Vec<_>>();
        if model_rows.len() != 1 {
            return Err(missing_root_or_conflict(
                LifecycleRootKind::Model,
                $model_id,
                operation,
                $conflict_on_missing,
            ));
        }
        let logical_rows = lifecycle_load_locked!(
            logical_model::table
                .filter(logical_model::dsl::target_model_id.eq($model_id))
                .filter(logical_model::dsl::deleted_at.is_null())
                .order(logical_model::dsl::id.asc())
                .select(LifecycleLogicalModelRowDb::as_select()),
            LifecycleLogicalModelRowDb,
            "lock Model deletion Logical Models"
        )
        .into_iter()
        .map(LifecycleLogicalModelRowDb::from_db)
        .collect::<Vec<_>>();
        let logical_ids = logical_rows
            .iter()
            .map(|value| value.id)
            .collect::<Vec<_>>();
        let (acl_rows, api_key_rows) = load_acl_and_api_keys!($conn, logical_ids);
        let binding_rows = lifecycle_load_locked!(
            model_rate_card_binding::table
                .filter(model_rate_card_binding::dsl::model_id.eq($model_id))
                .select(LifecycleRateCardBindingRowDb::as_select()),
            LifecycleRateCardBindingRowDb,
            "lock Model Rate Card binding"
        )
        .into_iter()
        .map(LifecycleRateCardBindingRowDb::from_db)
        .collect::<Vec<_>>();
        let public_name_before =
            load_logical_public_name_snapshot_async!(&mut *$conn, lifecycle_load_locked);
        let public_name_impact =
            build_lifecycle_public_name_impact(operation, &root, None, &public_name_before)?;
        build_preview(
            operation,
            root,
            None,
            provider_rows,
            model_rows,
            logical_rows,
            api_key_rows,
            acl_rows,
            dependent_states(Vec::new(), Vec::new(), Vec::new(), Vec::new(), binding_rows),
            public_name_impact,
        )?
    }};
}

macro_rules! load_provider_delete_snapshot {
    ($conn:ident, $provider_id:expr, $conflict_on_missing:expr) => {{
        let operation = LifecycleOperation::DeleteProvider;
        let root = LifecycleRoot {
            kind: LifecycleRootKind::Provider,
            id: $provider_id,
        };
        let provider_rows = lifecycle_load_locked!(
            provider::table
                .filter(provider::dsl::id.eq($provider_id))
                .filter(provider::dsl::deleted_at.is_null())
                .select(LifecycleProviderRowDb::as_select()),
            LifecycleProviderRowDb,
            "lock Provider deletion root"
        )
        .into_iter()
        .map(LifecycleProviderRowDb::from_db)
        .collect::<Vec<_>>();
        if provider_rows.len() != 1 {
            return Err(missing_root_or_conflict(
                LifecycleRootKind::Provider,
                $provider_id,
                operation,
                $conflict_on_missing,
            ));
        }
        let model_rows = lifecycle_load_locked!(
            model::table
                .filter(model::dsl::provider_id.eq($provider_id))
                .filter(model::dsl::deleted_at.is_null())
                .order(model::dsl::id.asc())
                .select(LifecycleModelRowDb::as_select()),
            LifecycleModelRowDb,
            "lock Provider deletion Models"
        )
        .into_iter()
        .map(LifecycleModelRowDb::from_db)
        .collect::<Vec<_>>();
        let model_ids = model_rows.iter().map(|value| value.id).collect::<Vec<_>>();
        let logical_rows = if model_ids.is_empty() {
            Vec::new()
        } else {
            lifecycle_load_locked!(
                logical_model::table
                    .filter(logical_model::dsl::target_model_id.eq_any(&model_ids))
                    .filter(logical_model::dsl::deleted_at.is_null())
                    .order(logical_model::dsl::id.asc())
                    .select(LifecycleLogicalModelRowDb::as_select()),
                LifecycleLogicalModelRowDb,
                "lock Provider deletion Logical Models"
            )
            .into_iter()
            .map(LifecycleLogicalModelRowDb::from_db)
            .collect::<Vec<_>>()
        };
        let logical_ids = logical_rows
            .iter()
            .map(|value| value.id)
            .collect::<Vec<_>>();
        let (acl_rows, api_key_rows) = load_acl_and_api_keys!($conn, logical_ids);
        let binding_rows = if model_ids.is_empty() {
            Vec::new()
        } else {
            lifecycle_load_locked!(
                model_rate_card_binding::table
                    .filter(model_rate_card_binding::dsl::model_id.eq_any(&model_ids))
                    .order(model_rate_card_binding::dsl::model_id.asc())
                    .select(LifecycleRateCardBindingRowDb::as_select()),
                LifecycleRateCardBindingRowDb,
                "lock Provider deletion Rate Card bindings"
            )
            .into_iter()
            .map(LifecycleRateCardBindingRowDb::from_db)
            .collect::<Vec<_>>()
        };
        // All Sources participate because an active patch Variant can still refer to a
        // previously soft-deleted Source owned by this Provider.
        let source_rows = lifecycle_load_locked!(
            upstream_source::table
                .filter(upstream_source::dsl::provider_id.eq($provider_id))
                .order(upstream_source::dsl::id.asc())
                .select(LifecycleSourceRowDb::as_select()),
            LifecycleSourceRowDb,
            "lock Provider deletion Sources"
        )
        .into_iter()
        .map(LifecycleSourceRowDb::from_db)
        .collect::<Vec<_>>();
        let provider_key_rows = lifecycle_load_locked!(
            provider_api_key::table
                .filter(provider_api_key::dsl::provider_id.eq($provider_id))
                .filter(provider_api_key::dsl::deleted_at.is_null())
                .order(provider_api_key::dsl::id.asc())
                .select(LifecycleProviderApiKeyRowDb::as_select()),
            LifecycleProviderApiKeyRowDb,
            "lock Provider deletion API keys"
        )
        .into_iter()
        .map(LifecycleProviderApiKeyRowDb::from_db)
        .collect::<Vec<_>>();
        let source_ids = source_rows.iter().map(|value| value.id).collect::<Vec<_>>();
        let variant_rows = if source_ids.is_empty() {
            Vec::new()
        } else {
            lifecycle_load_locked!(
                request_patch_variant::table
                    .filter(request_patch_variant::dsl::source_id.eq_any(&source_ids))
                    .filter(request_patch_variant::dsl::deleted_at.is_null())
                    .order(request_patch_variant::dsl::id.asc())
                    .select(LifecyclePatchVariantRowDb::as_select()),
                LifecyclePatchVariantRowDb,
                "lock Provider deletion Patch Variants"
            )
            .into_iter()
            .map(LifecyclePatchVariantRowDb::from_db)
            .collect::<Vec<_>>()
        };
        let variant_ids = variant_rows
            .iter()
            .map(|value| value.id)
            .collect::<Vec<_>>();
        let rule_rows = if variant_ids.is_empty() {
            Vec::new()
        } else {
            lifecycle_load_locked!(
                request_patch_rule::table
                    .filter(request_patch_rule::dsl::variant_id.eq_any(&variant_ids))
                    .filter(request_patch_rule::dsl::deleted_at.is_null())
                    .order(request_patch_rule::dsl::id.asc())
                    .select(LifecyclePatchRuleRowDb::as_select()),
                LifecyclePatchRuleRowDb,
                "lock Provider deletion Patch Rules"
            )
            .into_iter()
            .map(LifecyclePatchRuleRowDb::from_db)
            .collect::<Vec<_>>()
        };
        let public_name_before =
            load_logical_public_name_snapshot_async!(&mut *$conn, lifecycle_load_locked);
        let public_name_impact =
            build_lifecycle_public_name_impact(operation, &root, None, &public_name_before)?;
        build_preview(
            operation,
            root,
            None,
            provider_rows,
            model_rows,
            logical_rows,
            api_key_rows,
            acl_rows,
            dependent_states(
                source_rows,
                provider_key_rows,
                variant_rows,
                rule_rows,
                binding_rows,
            ),
            public_name_impact,
        )?
    }};
}

macro_rules! lifecycle_transaction {
    ($connection:ident as $conn:ident, $block:block) => {{
        match $connection {
            crate::runtime::RuntimeConnection::Postgres($conn) => {
                #[allow(unused_imports)]
                use self::_postgres_model::*;
                #[allow(unused_imports)]
                use crate::_postgres_schema::*;
                use diesel::prelude::*;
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
                        $block
                    })
                    .await
            }
            crate::runtime::RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use self::_sqlite_model::*;
                #[allow(unused_imports)]
                use crate::_sqlite_schema::*;
                use diesel::prelude::*;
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
                        $block
                    })
                    .await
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
                        let operation = LifecycleOperation::QuickPublish;
                        let public_name_before = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        let target_hint = diesel_async::RunQueryDsl::first::<LifecycleModelRowDb>(
                            model::table
                                .filter(model::dsl::id.eq(target_model_id))
                                .filter(model::dsl::deleted_at.is_null())
                                .select(LifecycleModelRowDb::as_select()),
                            &mut *conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load quick-publish Model hint", source))?
                        .map(LifecycleModelRowDb::from_db)
                        .ok_or_else(|| {
                            missing_root_or_conflict(
                                LifecycleRootKind::Model,
                                target_model_id,
                                operation,
                                false,
                            )
                        })?;
                        let provider_rows = lifecycle_load_locked!(
                            provider::table
                                .filter(provider::dsl::id.eq(target_hint.provider_id))
                                .filter(provider::dsl::deleted_at.is_null())
                                .select(LifecycleProviderRowDb::as_select()),
                            LifecycleProviderRowDb,
                            "lock quick-publish Provider"
                        );
                        if provider_rows.len() != 1 {
                            return Err(LifecycleRepositoryError::NotFound {
                                kind: LifecycleRootKind::Model,
                                id: target_model_id,
                            });
                        }
                        let target_rows = lifecycle_load_locked!(
                            model::table
                                .filter(model::dsl::id.eq(target_model_id))
                                .filter(model::dsl::deleted_at.is_null())
                                .select(LifecycleModelRowDb::as_select()),
                            LifecycleModelRowDb,
                            "lock quick-publish Model"
                        )
                        .into_iter()
                        .map(LifecycleModelRowDb::from_db)
                        .collect::<Vec<_>>();
                        let target_row = target_rows.first().cloned().ok_or(
                            LifecycleRepositoryError::NotFound {
                                kind: LifecycleRootKind::Model,
                                id: target_model_id,
                            },
                        )?;
                        let target = target_row.as_model();
                        let name = normalize_logical_model_name(
                            requested_name
                                .clone()
                                .unwrap_or_else(|| target.model_name.clone()),
                        )?;
                        let existing_rows = lifecycle_load_locked!(
                            logical_model::table
                                .filter(logical_model::dsl::name.eq(&name))
                                .filter(logical_model::dsl::deleted_at.is_null())
                                .select(LifecycleLogicalModelRowDb::as_select()),
                            LifecycleLogicalModelRowDb,
                            "lock quick-publish existing Logical Model"
                        )
                        .into_iter()
                        .map(LifecycleLogicalModelRowDb::from_db)
                        .collect::<Vec<_>>();
                        if let Some(existing_row) = existing_rows.first() {
                            let existing = LogicalModel::from(existing_row);
                            return match plan_quick_publish(Some(name), &target, Some(&existing))? {
                                QuickPublishPlan::Unchanged { .. } => {
                                    Ok(QuickPublishRepositoryOutcome::Unchanged {
                                        logical_model: existing,
                                    })
                                }
                                QuickPublishPlan::SwitchRequiresConfirmation {
                                    expected_revision,
                                    ..
                                } => {
                                    let (preview, _, _) = load_target_switch_snapshot!(
                                        conn,
                                        existing.id,
                                        target_model_id,
                                        expected_revision,
                                        false
                                    );
                                    Ok(QuickPublishRepositoryOutcome::SwitchRequiresConfirmation {
                                        logical_model: existing,
                                        preview,
                                    })
                                }
                                QuickPublishPlan::Create { .. } => {
                                    Err(LifecycleRepositoryError::Invariant {
                                        reason: "quick-publish existing name planned a create"
                                            .to_string(),
                                    })
                                }
                            };
                        }

                        ensure_public_name_available(&public_name_before, &name, None)?;

                        let now =
                            forced_now.unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                        let logical_model = LogicalModel::try_create(
                            logical_model_id,
                            cyder_domain::logical_model::CreateLogicalModelInput {
                                name: name.clone(),
                                description: None,
                                target_model_id,
                                is_enabled: true,
                            },
                            &target,
                            now,
                        )?;
                        let row = LifecycleLogicalModelRow::from(&logical_model);
                        let inserted = diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(logical_model::table)
                                .values(LifecycleLogicalModelRowDb::to_db(&row))
                                .on_conflict_do_nothing(),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("create quick-published Logical Model", source)
                        })?;
                        if inserted == 1 {
                            let public_name_after = load_logical_public_name_snapshot_async!(
                                &mut *conn,
                                lifecycle_load_locked
                            );
                            validate_final_state(
                                &logical_public_name_mutation_root(logical_model_id),
                                &public_name_before,
                                &public_name_after,
                            )?;
                            return Ok(QuickPublishRepositoryOutcome::Created { logical_model });
                        }

                        let winner_rows = lifecycle_load_locked!(
                            logical_model::table
                                .filter(logical_model::dsl::name.eq(&name))
                                .filter(logical_model::dsl::deleted_at.is_null())
                                .select(LifecycleLogicalModelRowDb::as_select()),
                            LifecycleLogicalModelRowDb,
                            "lock quick-publish concurrent winner"
                        )
                        .into_iter()
                        .map(LifecycleLogicalModelRowDb::from_db)
                        .collect::<Vec<_>>();
                        let winner =
                            winner_rows.first().map(LogicalModel::from).ok_or_else(|| {
                                LifecycleRepositoryError::Invariant {
                                reason:
                                    "quick-publish insert conflicted without an active name winner"
                                        .to_string(),
                            }
                            })?;
                        match plan_quick_publish(Some(name), &target, Some(&winner))? {
                            QuickPublishPlan::Unchanged { .. } => {
                                Ok(QuickPublishRepositoryOutcome::Unchanged {
                                    logical_model: winner,
                                })
                            }
                            QuickPublishPlan::SwitchRequiresConfirmation {
                                expected_revision,
                                ..
                            } => {
                                let (preview, _, _) = load_target_switch_snapshot!(
                                    conn,
                                    winner.id,
                                    target_model_id,
                                    expected_revision,
                                    false
                                );
                                Ok(QuickPublishRepositoryOutcome::SwitchRequiresConfirmation {
                                    logical_model: winner,
                                    preview,
                                })
                            }
                            QuickPublishPlan::Create { .. } => {
                                Err(LifecycleRepositoryError::Invariant {
                                    reason: "quick-publish conflict winner planned a create"
                                        .to_string(),
                                })
                            }
                        }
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
        conflict_on_stale: bool,
    ) -> Result<LifecyclePreview, LifecycleRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        let (preview, logical_row, requested_model) = load_target_switch_snapshot!(
                            conn,
                            logical_model_id,
                            target_model_id,
                            expected_revision,
                            conflict_on_stale
                        );
                        LogicalModel::from(&logical_row)
                            .plan_target_switch(&requested_model.as_model(), expected_revision)
                            .map_err(|error| map_logical_validation(logical_model_id, error))?;
                        Ok(preview)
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
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        let (preview, logical_row, requested_model) = load_target_switch_snapshot!(
                            conn,
                            logical_model_id,
                            target_model_id,
                            expected_revision,
                            true
                        );
                        ensure_preview_matches(&preview, contract_version, state_fingerprint)?;
                        let current = LogicalModel::from(&logical_row);
                        let plan = current
                            .plan_target_switch(&requested_model.as_model(), expected_revision)
                            .map_err(|error| map_logical_validation(logical_model_id, error))?;
                        let now =
                            forced_now.unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                        let (changed, resulting_revision, logical_model) = match plan {
                            LogicalModelTargetSwitchPlan::Unchanged => {
                                (false, current.revision, current)
                            }
                            LogicalModelTargetSwitchPlan::Changed {
                                target_model_id,
                                next_revision,
                            } => {
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        logical_model::table
                                            .filter(logical_model::dsl::id.eq(logical_model_id))
                                            .filter(
                                                logical_model::dsl::revision.eq(expected_revision),
                                            )
                                            .filter(logical_model::dsl::deleted_at.is_null()),
                                    )
                                    .set((
                                        logical_model::dsl::target_model_id.eq(target_model_id),
                                        logical_model::dsl::revision.eq(next_revision),
                                        logical_model::dsl::updated_at.eq(now),
                                    )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| {
                                    db_error("apply Logical target switch", source)
                                })?;
                                if affected != 1 {
                                    return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                        operation: LifecycleOperation::TargetSwitch,
                                        root: LifecycleRoot {
                                            kind: LifecycleRootKind::LogicalModel,
                                            id: logical_model_id,
                                        },
                                    });
                                }
                                let mut changed_model = current;
                                changed_model.target_model_id = target_model_id;
                                changed_model.revision = next_revision;
                                changed_model.updated_at = now;
                                (true, next_revision, changed_model)
                            }
                        };
                        let public_name_after = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        validate_projected_final_state(
                            preview.projection.public_name_impact(),
                            &public_name_after,
                        )?;
                        let receipt = lifecycle_receipt(
                            LifecycleOperation::TargetSwitch,
                            LifecycleRoot {
                                kind: LifecycleRootKind::LogicalModel,
                                id: logical_model_id,
                            },
                            &preview.projection,
                            Some(resulting_revision),
                            now,
                        )?;
                        Ok(LifecycleApplyResult {
                            receipt,
                            changed,
                            logical_model: Some(logical_model),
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
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        Ok(load_logical_delete_snapshot!(conn, logical_model_id, false))
                    })
                })
            })
            .await
    }

    pub async fn preview_delete_model(
        database: &DatabaseRuntime,
        model_id: i64,
    ) -> Result<LifecyclePreview, LifecycleRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        Ok(load_model_delete_snapshot!(conn, model_id, false))
                    })
                })
            })
            .await
    }

    pub async fn preview_delete_provider(
        database: &DatabaseRuntime,
        provider_id: i64,
    ) -> Result<LifecyclePreview, LifecycleRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        Ok(load_provider_delete_snapshot!(conn, provider_id, false))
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
        Self::apply_delete_logical_model_with_time(
            database,
            logical_model_id,
            contract_version,
            state_fingerprint,
            None,
        )
        .await
    }

    #[cfg(test)]
    async fn apply_delete_logical_model_at(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
        now: i64,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        Self::apply_delete_logical_model_with_time(
            database,
            logical_model_id,
            contract_version,
            state_fingerprint,
            Some(now),
        )
        .await
    }

    async fn apply_delete_logical_model_with_time(
        database: &DatabaseRuntime,
        logical_model_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
        forced_now: Option<i64>,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        let preview = load_logical_delete_snapshot!(conn, logical_model_id, true);
                        ensure_preview_matches(&preview, contract_version, state_fingerprint)?;
                        ensure_logical_revisions_can_advance(&preview.projection)?;
                        let now =
                            forced_now.unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                        let logical = &preview.projection.logical_models()[0];
                        let next_revision = logical
                            .revision
                            .checked_add(1)
                            .ok_or(LogicalModelValidationError::RevisionOverflow)?;
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                logical_model::table
                                    .filter(logical_model::dsl::id.eq(logical_model_id))
                                    .filter(logical_model::dsl::revision.eq(logical.revision))
                                    .filter(logical_model::dsl::deleted_at.is_null()),
                            )
                            .set((
                                logical_model::dsl::deleted_at.eq(Some(now)),
                                logical_model::dsl::is_enabled.eq(false),
                                logical_model::dsl::revision.eq(next_revision),
                                logical_model::dsl::updated_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| {
                            db_error("delete Logical Model lifecycle root", source)
                        })?;
                        if affected != 1 {
                            return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                operation: LifecycleOperation::DeleteLogicalModel,
                                root: LifecycleRoot {
                                    kind: LifecycleRootKind::LogicalModel,
                                    id: logical_model_id,
                                },
                            });
                        }
                        let acl_ids = preview
                            .projection
                            .acl_rules()
                            .iter()
                            .map(|value| value.id)
                            .collect::<Vec<_>>();
                        if !acl_ids.is_empty() {
                            let acl_affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    api_key_acl_rule::table
                                        .filter(api_key_acl_rule::dsl::id.eq_any(&acl_ids))
                                        .filter(api_key_acl_rule::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    api_key_acl_rule::dsl::deleted_at.eq(Some(now)),
                                    api_key_acl_rule::dsl::is_enabled.eq(false),
                                    api_key_acl_rule::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete Logical Model ACL rules", source))?;
                            if acl_affected != acl_ids.len() {
                                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                    operation: LifecycleOperation::DeleteLogicalModel,
                                    root: LifecycleRoot {
                                        kind: LifecycleRootKind::LogicalModel,
                                        id: logical_model_id,
                                    },
                                });
                            }
                        }
                        let public_name_after = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        validate_projected_final_state(
                            preview.projection.public_name_impact(),
                            &public_name_after,
                        )?;
                        let receipt = lifecycle_receipt(
                            LifecycleOperation::DeleteLogicalModel,
                            LifecycleRoot {
                                kind: LifecycleRootKind::LogicalModel,
                                id: logical_model_id,
                            },
                            &preview.projection,
                            Some(next_revision),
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

    pub async fn apply_delete_model(
        database: &DatabaseRuntime,
        model_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        Self::apply_delete_model_with_time(
            database,
            model_id,
            contract_version,
            state_fingerprint,
            None,
        )
        .await
    }

    #[cfg(test)]
    async fn apply_delete_model_at(
        database: &DatabaseRuntime,
        model_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
        now: i64,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        Self::apply_delete_model_with_time(
            database,
            model_id,
            contract_version,
            state_fingerprint,
            Some(now),
        )
        .await
    }

    async fn apply_delete_model_with_time(
        database: &DatabaseRuntime,
        model_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
        forced_now: Option<i64>,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        let preview = load_model_delete_snapshot!(conn, model_id, true);
                        ensure_preview_matches(&preview, contract_version, state_fingerprint)?;
                        ensure_logical_revisions_can_advance(&preview.projection)?;
                        let now =
                            forced_now.unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                        let model_affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                model::table
                                    .filter(model::dsl::id.eq(model_id))
                                    .filter(model::dsl::deleted_at.is_null()),
                            )
                            .set((
                                model::dsl::deleted_at.eq(Some(now)),
                                model::dsl::is_enabled.eq(false),
                                model::dsl::is_direct_access_enabled.eq(false),
                                model::dsl::updated_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("delete Model lifecycle root", source))?;
                        if model_affected != 1 {
                            return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                operation: LifecycleOperation::DeleteModel,
                                root: LifecycleRoot {
                                    kind: LifecycleRootKind::Model,
                                    id: model_id,
                                },
                            });
                        }
                        let logical_ids = preview
                            .projection
                            .logical_models()
                            .iter()
                            .map(|value| value.id)
                            .collect::<Vec<_>>();
                        if !logical_ids.is_empty() {
                            let logical_affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    logical_model::table
                                        .filter(logical_model::dsl::id.eq_any(&logical_ids))
                                        .filter(logical_model::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    logical_model::dsl::deleted_at.eq(Some(now)),
                                    logical_model::dsl::is_enabled.eq(false),
                                    logical_model::dsl::revision
                                        .eq(logical_model::dsl::revision + 1_i64),
                                    logical_model::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete Model Logical Models", source))?;
                            if logical_affected != logical_ids.len() {
                                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                    operation: LifecycleOperation::DeleteModel,
                                    root: LifecycleRoot {
                                        kind: LifecycleRootKind::Model,
                                        id: model_id,
                                    },
                                });
                            }
                        }
                        let acl_ids = preview
                            .projection
                            .acl_rules()
                            .iter()
                            .map(|value| value.id)
                            .collect::<Vec<_>>();
                        if !acl_ids.is_empty() {
                            let acl_affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    api_key_acl_rule::table
                                        .filter(api_key_acl_rule::dsl::id.eq_any(&acl_ids))
                                        .filter(api_key_acl_rule::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    api_key_acl_rule::dsl::deleted_at.eq(Some(now)),
                                    api_key_acl_rule::dsl::is_enabled.eq(false),
                                    api_key_acl_rule::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete Model Logical ACLs", source))?;
                            if acl_affected != acl_ids.len() {
                                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                    operation: LifecycleOperation::DeleteModel,
                                    root: LifecycleRoot {
                                        kind: LifecycleRootKind::Model,
                                        id: model_id,
                                    },
                                });
                            }
                        }
                        let binding_affected = diesel_async::RunQueryDsl::execute(
                            diesel::delete(
                                model_rate_card_binding::table
                                    .filter(model_rate_card_binding::dsl::model_id.eq(model_id)),
                            ),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("delete Model Rate Card binding", source))?;
                        let expected_bindings = preview
                            .projection
                            .dependents()
                            .iter()
                            .filter(|value| {
                                value.kind == LifecycleDependentKind::ModelRateCardBinding
                            })
                            .count();
                        if binding_affected != expected_bindings {
                            return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                operation: LifecycleOperation::DeleteModel,
                                root: LifecycleRoot {
                                    kind: LifecycleRootKind::Model,
                                    id: model_id,
                                },
                            });
                        }
                        let public_name_after = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        validate_projected_final_state(
                            preview.projection.public_name_impact(),
                            &public_name_after,
                        )?;
                        let receipt = lifecycle_receipt(
                            LifecycleOperation::DeleteModel,
                            LifecycleRoot {
                                kind: LifecycleRootKind::Model,
                                id: model_id,
                            },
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

    pub async fn apply_delete_provider(
        database: &DatabaseRuntime,
        provider_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        Self::apply_delete_provider_with_time(
            database,
            provider_id,
            contract_version,
            state_fingerprint,
            None,
        )
        .await
    }

    #[cfg(test)]
    async fn apply_delete_provider_at(
        database: &DatabaseRuntime,
        provider_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
        now: i64,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        Self::apply_delete_provider_with_time(
            database,
            provider_id,
            contract_version,
            state_fingerprint,
            Some(now),
        )
        .await
    }

    async fn apply_delete_provider_with_time(
        database: &DatabaseRuntime,
        provider_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
        forced_now: Option<i64>,
    ) -> Result<LifecycleApplyResult, LifecycleRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    lifecycle_transaction!(connection as conn, {
                        let preview = load_provider_delete_snapshot!(conn, provider_id, true);
                        ensure_preview_matches(&preview, contract_version, state_fingerprint)?;
                        ensure_logical_revisions_can_advance(&preview.projection)?;
                        let now =
                            forced_now.unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                        let provider_affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                provider::table
                                    .filter(provider::dsl::id.eq(provider_id))
                                    .filter(provider::dsl::deleted_at.is_null()),
                            )
                            .set((
                                provider::dsl::deleted_at.eq(Some(now)),
                                provider::dsl::is_enabled.eq(false),
                                provider::dsl::updated_at.eq(now),
                            )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("delete Provider lifecycle root", source))?;
                        if provider_affected != 1 {
                            return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                operation: LifecycleOperation::DeleteProvider,
                                root: LifecycleRoot {
                                    kind: LifecycleRootKind::Provider,
                                    id: provider_id,
                                },
                            });
                        }
                        let model_ids = preview
                            .projection
                            .physical_models()
                            .iter()
                            .map(|value| value.id)
                            .collect::<Vec<_>>();
                        if !model_ids.is_empty() {
                            let model_affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    model::table
                                        .filter(model::dsl::id.eq_any(&model_ids))
                                        .filter(model::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    model::dsl::deleted_at.eq(Some(now)),
                                    model::dsl::is_enabled.eq(false),
                                    model::dsl::is_direct_access_enabled.eq(false),
                                    model::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete Provider Models", source))?;
                            if model_affected != model_ids.len() {
                                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                    operation: LifecycleOperation::DeleteProvider,
                                    root: LifecycleRoot {
                                        kind: LifecycleRootKind::Provider,
                                        id: provider_id,
                                    },
                                });
                            }
                        }
                        let logical_ids = preview
                            .projection
                            .logical_models()
                            .iter()
                            .map(|value| value.id)
                            .collect::<Vec<_>>();
                        if !logical_ids.is_empty() {
                            let logical_affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    logical_model::table
                                        .filter(logical_model::dsl::id.eq_any(&logical_ids))
                                        .filter(logical_model::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    logical_model::dsl::deleted_at.eq(Some(now)),
                                    logical_model::dsl::is_enabled.eq(false),
                                    logical_model::dsl::revision
                                        .eq(logical_model::dsl::revision + 1_i64),
                                    logical_model::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete Provider Logical Models", source))?;
                            if logical_affected != logical_ids.len() {
                                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                    operation: LifecycleOperation::DeleteProvider,
                                    root: LifecycleRoot {
                                        kind: LifecycleRootKind::Provider,
                                        id: provider_id,
                                    },
                                });
                            }
                        }
                        let acl_ids = preview
                            .projection
                            .acl_rules()
                            .iter()
                            .map(|value| value.id)
                            .collect::<Vec<_>>();
                        if !acl_ids.is_empty() {
                            let acl_affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    api_key_acl_rule::table
                                        .filter(api_key_acl_rule::dsl::id.eq_any(&acl_ids))
                                        .filter(api_key_acl_rule::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    api_key_acl_rule::dsl::deleted_at.eq(Some(now)),
                                    api_key_acl_rule::dsl::is_enabled.eq(false),
                                    api_key_acl_rule::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete Provider Logical ACLs", source))?;
                            if acl_affected != acl_ids.len() {
                                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                    operation: LifecycleOperation::DeleteProvider,
                                    root: LifecycleRoot {
                                        kind: LifecycleRootKind::Provider,
                                        id: provider_id,
                                    },
                                });
                            }
                        }
                        if !model_ids.is_empty() {
                            let binding_affected = diesel_async::RunQueryDsl::execute(
                                diesel::delete(model_rate_card_binding::table.filter(
                                    model_rate_card_binding::dsl::model_id.eq_any(&model_ids),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("delete Provider Rate Card bindings", source)
                            })?;
                            let expected_bindings = preview
                                .projection
                                .dependents()
                                .iter()
                                .filter(|value| {
                                    value.kind == LifecycleDependentKind::ModelRateCardBinding
                                })
                                .count();
                            if binding_affected != expected_bindings {
                                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                    operation: LifecycleOperation::DeleteProvider,
                                    root: LifecycleRoot {
                                        kind: LifecycleRootKind::Provider,
                                        id: provider_id,
                                    },
                                });
                            }
                        }
                        let active_dependent_ids = |kind: LifecycleDependentKind| -> Vec<i64> {
                            preview
                                .projection
                                .dependents()
                                .iter()
                                .filter(|value| value.kind == kind && value.deleted_at.is_none())
                                .map(|value| value.id)
                                .collect()
                        };
                        let source_ids =
                            active_dependent_ids(LifecycleDependentKind::ProviderSource);
                        if !source_ids.is_empty() {
                            let source_affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    upstream_source::table
                                        .filter(upstream_source::dsl::id.eq_any(&source_ids))
                                        .filter(upstream_source::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    upstream_source::dsl::deleted_at.eq(Some(now)),
                                    upstream_source::dsl::is_enabled.eq(false),
                                    upstream_source::dsl::is_default.eq(false),
                                    upstream_source::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete Provider Sources", source))?;
                            if source_affected != source_ids.len() {
                                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                    operation: LifecycleOperation::DeleteProvider,
                                    root: LifecycleRoot {
                                        kind: LifecycleRootKind::Provider,
                                        id: provider_id,
                                    },
                                });
                            }
                        }
                        let provider_key_ids =
                            active_dependent_ids(LifecycleDependentKind::ProviderApiKey);
                        if !provider_key_ids.is_empty() {
                            let provider_key_affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    provider_api_key::table
                                        .filter(provider_api_key::dsl::id.eq_any(&provider_key_ids))
                                        .filter(provider_api_key::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    provider_api_key::dsl::deleted_at.eq(Some(now)),
                                    provider_api_key::dsl::is_enabled.eq(false),
                                    provider_api_key::dsl::secret_ciphertext
                                        .eq(Option::<Vec<u8>>::None),
                                    provider_api_key::dsl::secret_nonce.eq(Option::<Vec<u8>>::None),
                                    provider_api_key::dsl::secret_format_version
                                        .eq(Option::<i32>::None),
                                    provider_api_key::dsl::secret_key_fingerprint
                                        .eq(Option::<String>::None),
                                    provider_api_key::dsl::secret_hmac.eq(Option::<String>::None),
                                    provider_api_key::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete Provider API keys", source))?;
                            if provider_key_affected != provider_key_ids.len() {
                                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                    operation: LifecycleOperation::DeleteProvider,
                                    root: LifecycleRoot {
                                        kind: LifecycleRootKind::Provider,
                                        id: provider_id,
                                    },
                                });
                            }
                        }
                        let variant_ids =
                            active_dependent_ids(LifecycleDependentKind::RequestPatchVariant);
                        if !variant_ids.is_empty() {
                            let variant_affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    request_patch_variant::table
                                        .filter(request_patch_variant::dsl::id.eq_any(&variant_ids))
                                        .filter(request_patch_variant::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    request_patch_variant::dsl::deleted_at.eq(Some(now)),
                                    request_patch_variant::dsl::enabled.eq(false),
                                    request_patch_variant::dsl::expose_in_models.eq(false),
                                    request_patch_variant::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete Provider Patch Variants", source))?;
                            if variant_affected != variant_ids.len() {
                                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                    operation: LifecycleOperation::DeleteProvider,
                                    root: LifecycleRoot {
                                        kind: LifecycleRootKind::Provider,
                                        id: provider_id,
                                    },
                                });
                            }
                        }
                        let rule_ids =
                            active_dependent_ids(LifecycleDependentKind::RequestPatchRule);
                        if !rule_ids.is_empty() {
                            let rule_affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    request_patch_rule::table
                                        .filter(request_patch_rule::dsl::id.eq_any(&rule_ids))
                                        .filter(request_patch_rule::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    request_patch_rule::dsl::deleted_at.eq(Some(now)),
                                    request_patch_rule::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete Provider Patch Rules", source))?;
                            if rule_affected != rule_ids.len() {
                                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                                    operation: LifecycleOperation::DeleteProvider,
                                    root: LifecycleRoot {
                                        kind: LifecycleRootKind::Provider,
                                        id: provider_id,
                                    },
                                });
                            }
                        }
                        let public_name_after = load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            lifecycle_load_locked
                        );
                        validate_projected_final_state(
                            preview.projection.public_name_impact(),
                            &public_name_after,
                        )?;
                        let receipt = lifecycle_receipt(
                            LifecycleOperation::DeleteProvider,
                            LifecycleRoot {
                                kind: LifecycleRootKind::Provider,
                                id: provider_id,
                            },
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
