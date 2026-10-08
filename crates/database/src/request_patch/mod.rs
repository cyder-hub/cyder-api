use chrono::Utc;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::DbResult;
use crate::error::PersistenceError;
use crate::logical_public_name::{
    LogicalPublicNameDatabaseSnapshot, LogicalPublicNameRepository,
    LogicalPublicNameRepositoryError, logical_public_name_transaction, validate_final_state,
    validate_projected_final_state, verify_impact_contract_version, verify_impact_fingerprint,
};
use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
#[cfg(any(test, feature = "test-support"))]
use cyder_domain::canonical::{CanonicalJsonCodec, ContentDigest};
use cyder_domain::channel::ApiRequestContractId;
use cyder_domain::enums::{RequestPatchOperation, RequestPatchPlacement};
use cyder_domain::logical_model::{
    LogicalPublicNameImpactFingerprint, LogicalPublicNameImpactOperation,
    LogicalPublicNameImpactRoot, LogicalPublicNameImpactRootKind, LogicalPublicNameImpactV2,
    LogicalPublicNamePatchVariantState, LogicalPublicNameRegistry,
};
use cyder_domain::operation_audit::{OperationKind, OperationTarget};
#[cfg(any(test, feature = "test-support"))]
use cyder_domain::payload::{MAX_REQUEST_PATCH_JSON_DEPTH, MAX_REQUEST_PATCH_PAYLOAD_BYTES};
use cyder_domain::request_patch::{
    NormalizedRequestPatchRule, RequestPatchPublicNameMutationClass, RequestPatchRulePayloadV1,
    RequestPatchRulesPayload, RequestPatchScopeState, RequestPatchVariantInput,
    RequestPatchVariantRoot, RequestPatchVariantVersion, VersionedRequestPatchVariant,
    classify_request_patch_public_name_mutation, is_body_ancestor_or_descendant,
    normalize_variant_input, normalize_variant_input_for_replace,
};
use versioned_repository::{CurrentPatchRow, current_patch_projection};
use versioned_write::{
    append_patch_on_connection, create_patch_on_connection, delete_patch_on_connection,
};

mod versioned_repository;
mod versioned_write;

mod _postgres_model {}
mod _sqlite_model {}

pub use versioned_repository::{RequestPatchVersionedReadError, RequestPatchVersionedRepository};
pub use versioned_write::{RequestPatchVersionedWriteError, RequestPatchVersionedWriter};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestPatchVariant {
    pub id: i64,
    pub provider_id: i64,
    pub request_contract: ApiRequestContractId,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestPatchRule {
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestPatchVariantAggregate {
    pub variant: RequestPatchVariant,
    pub rules: Vec<RequestPatchRule>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RequestPatchPreviewConflict {
    pub existing_variant_id: i64,
    pub existing_model_id: Option<i64>,
    pub existing_suffix: Option<String>,
    pub placement: RequestPatchPlacement,
    pub candidate_target: String,
    pub existing_target: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestPatchVariantPreview {
    pub suffix: Option<String>,
    pub rule_count: usize,
    pub conflicts: Vec<RequestPatchPreviewConflict>,
    pub affected_model_count: usize,
    pub valid: bool,
    pub failure_reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RequestPatchPublicNameMutationOperation {
    Create,
    Replace,
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RequestPatchPublicNameMutationPreview {
    pub operation: RequestPatchPublicNameMutationOperation,
    pub classification: RequestPatchPublicNameMutationClass,
    pub impact: LogicalPublicNameImpactV2,
    pub state_fingerprint: LogicalPublicNameImpactFingerprint,
}

#[derive(Debug, Error)]
pub enum RequestPatchMutationError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    PublicName(#[from] LogicalPublicNameRepositoryError),
    #[error(
        "request patch Variant {variant_id} {operation:?} changes reserved public names and requires Preview/Apply"
    )]
    PreviewRequired {
        operation: RequestPatchPublicNameMutationOperation,
        variant_id: i64,
    },
}

impl From<RequestPatchVersionedWriteError> for RequestPatchMutationError {
    fn from(error: RequestPatchVersionedWriteError) -> Self {
        match error {
            RequestPatchVersionedWriteError::Persistence(error) => Self::Persistence(error),
            other => Self::Persistence(PersistenceError::DatabaseFatal(Some(other.to_string()))),
        }
    }
}

impl From<cyder_domain::request_patch::RequestPatchValidationError> for RequestPatchMutationError {
    fn from(error: cyder_domain::request_patch::RequestPatchValidationError) -> Self {
        Self::Persistence(PersistenceError::ParamInvalid(error.into_message()))
    }
}

impl From<cyder_domain::request_patch::VersionedRequestPatchError> for RequestPatchMutationError {
    fn from(error: cyder_domain::request_patch::VersionedRequestPatchError) -> Self {
        Self::Persistence(PersistenceError::ParamInvalid(Some(error.to_string())))
    }
}

pub type RequestPatchMutationResult<T> = Result<T, RequestPatchMutationError>;

impl From<diesel::result::Error> for RequestPatchMutationError {
    fn from(error: diesel::result::Error) -> Self {
        PersistenceError::from(error).into()
    }
}

fn db_error(operation: &'static str, source: diesel::result::Error) -> RequestPatchMutationError {
    LogicalPublicNameRepositoryError::Database { operation, source }.into()
}

fn read_error(error: RequestPatchVersionedReadError) -> PersistenceError {
    match error {
        RequestPatchVersionedReadError::Persistence(error) => error,
        RequestPatchVersionedReadError::Inconsistent => PersistenceError::DatabaseFatal(Some(
            "persisted Request Patch aggregate is inconsistent".into(),
        )),
    }
}
fn dto_from_domain(
    aggregate: VersionedRequestPatchVariant,
) -> DbResult<RequestPatchVariantAggregate> {
    let payload = RequestPatchRulesPayload::decode(
        &aggregate.current.rules_payload,
        aggregate.current.payload_hash,
    )
    .map_err(|_| {
        PersistenceError::DatabaseFatal(Some(
            "persisted Request Patch payload is inconsistent".into(),
        ))
    })?;
    let rules = payload
        .rules()
        .iter()
        .map(|rule| {
            let (ordinal, placement, target, operation, value_json, description) = match rule {
                RequestPatchRulePayloadV1::Set {
                    ordinal,
                    placement,
                    target,
                    value_json,
                    description,
                } => (
                    *ordinal,
                    *placement,
                    target.clone(),
                    RequestPatchOperation::Set,
                    Some(value_json.to_string()),
                    description.clone(),
                ),
                RequestPatchRulePayloadV1::Remove {
                    ordinal,
                    placement,
                    target,
                    description,
                } => (
                    *ordinal,
                    *placement,
                    target.clone(),
                    RequestPatchOperation::Remove,
                    None,
                    description.clone(),
                ),
            };
            RequestPatchRule {
                version_id: aggregate.current.id,
                ordinal,
                placement,
                target,
                operation,
                value_json,
                description,
                deleted_at: None,
                created_at: aggregate.current.created_at,
                updated_at: aggregate.current.created_at,
            }
        })
        .collect();
    let root = aggregate.root;
    Ok(RequestPatchVariantAggregate {
        variant: RequestPatchVariant {
            id: root.id,
            provider_id: root.provider_id,
            request_contract: root.request_contract,
            model_id: root.model_id,
            current_version_id: root.current_version_id,
            current_suffix: root.current_suffix,
            revision: root.revision,
            is_enabled: aggregate.current.is_enabled,
            expose_in_models: aggregate.current.expose_in_models,
            deleted_at: root.deleted_at,
            created_at: root.created_at,
            updated_at: root.updated_at,
        },
        rules,
    })
}
macro_rules! current_patch_query {
    () => {
        request_patch_variant::table
            .inner_join(
                request_patch_variant_version::table.on(request_patch_variant_version::dsl::id
                    .eq(request_patch_variant::dsl::current_version_id)),
            )
            .left_join(
                model::table.on(model::dsl::id
                    .nullable()
                    .eq(request_patch_variant::dsl::model_id)),
            )
    };
}

fn patch_impact_root(
    before: &LogicalPublicNameDatabaseSnapshot,
    after: &LogicalPublicNameDatabaseSnapshot,
    variant_id: i64,
    provider_id: i64,
    model_id: Option<i64>,
) -> LogicalPublicNameImpactRoot {
    let target_by_logical = before
        .state
        .logical_models
        .iter()
        .chain(after.state.logical_models.iter())
        .map(|logical| (logical.logical_model_id, logical.target_model_id))
        .collect::<std::collections::BTreeMap<_, _>>();
    let affected_logical_model_ids = before
        .registry
        .families
        .iter()
        .chain(after.registry.families.iter())
        .filter(|family| {
            family.provider_id == Some(provider_id)
                && model_id
                    .is_none_or(|id| target_by_logical.get(&family.logical_model_id) == Some(&id))
        })
        .map(|family| family.logical_model_id)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    LogicalPublicNameImpactRoot {
        kind: LogicalPublicNameImpactRootKind::PatchVariant,
        id: variant_id,
        affected_logical_model_ids,
        affected_provider_ids: vec![provider_id],
        affected_variant_ids: vec![variant_id],
    }
}

fn build_patch_impact(
    before: &LogicalPublicNameDatabaseSnapshot,
    operation: RequestPatchPublicNameMutationOperation,
    variant_id: i64,
    provider_id: i64,
    request_contract: ApiRequestContractId,
    model_id: Option<i64>,
    suffix: Option<String>,
    enabled: bool,
) -> RequestPatchMutationResult<LogicalPublicNameImpactV2> {
    let mut after = before.clone();
    after
        .state
        .patch_variants
        .retain(|variant| variant.variant_id != variant_id);
    if operation != RequestPatchPublicNameMutationOperation::Delete {
        after
            .state
            .patch_variants
            .push(LogicalPublicNamePatchVariantState {
                variant_id,
                provider_id,
                request_contract,
                model_id,
                suffix,
                enabled,
            });
    }
    after.registry = LogicalPublicNameRegistry::build(&after.state);
    let root = patch_impact_root(before, &after, variant_id, provider_id, model_id);
    validate_final_state(&root, before, &after)?;
    let impact_operation = if operation == RequestPatchPublicNameMutationOperation::Delete {
        LogicalPublicNameImpactOperation::PatchVariantDelete
    } else {
        LogicalPublicNameImpactOperation::PatchVariantUpdate
    };
    Ok(before.build_impact(impact_operation, root, &after)?)
}

fn mutation_preview(
    operation: RequestPatchPublicNameMutationOperation,
    impact: LogicalPublicNameImpactV2,
) -> RequestPatchMutationResult<RequestPatchPublicNameMutationPreview> {
    let classification = classify_request_patch_public_name_mutation(&impact);
    let state_fingerprint = impact
        .fingerprint()
        .map_err(LogicalPublicNameRepositoryError::from)?;
    Ok(RequestPatchPublicNameMutationPreview {
        operation,
        classification,
        impact,
        state_fingerprint,
    })
}

fn body_conflicts(
    candidate: &[NormalizedRequestPatchRule],
    existing: &[RequestPatchVariantAggregate],
    input: &RequestPatchVariantInput,
    exclude_variant_id: Option<i64>,
) -> Vec<RequestPatchPreviewConflict> {
    if !input.enabled {
        return Vec::new();
    }
    let mut conflicts = Vec::new();
    for aggregate in existing.iter().filter(|aggregate| {
        Some(aggregate.variant.id) != exclude_variant_id
            && aggregate.variant.is_enabled
            && aggregate.variant.provider_id == input.provider_id
            && aggregate.variant.request_contract == input.request_contract
            && (aggregate.variant.model_id.is_none()
                || input.model_id.is_none()
                || aggregate.variant.model_id == input.model_id)
            && match (&aggregate.variant.current_suffix, &input.suffix) {
                (Some(left), Some(right)) => left == right,
                _ => true,
            }
    }) {
        for candidate_rule in candidate {
            for existing_rule in &aggregate.rules {
                if candidate_rule.placement == RequestPatchPlacement::Body
                    && existing_rule.placement == RequestPatchPlacement::Body
                    && is_body_ancestor_or_descendant(&candidate_rule.target, &existing_rule.target)
                {
                    conflicts.push(RequestPatchPreviewConflict {
                        existing_variant_id: aggregate.variant.id,
                        existing_model_id: aggregate.variant.model_id,
                        existing_suffix: aggregate.variant.current_suffix.clone(),
                        placement: RequestPatchPlacement::Body,
                        candidate_target: candidate_rule.target.clone(),
                        existing_target: existing_rule.target.clone(),
                        reason: "BODY_PARENT_CHILD_CONFLICT".to_string(),
                    });
                }
            }
        }
    }
    conflicts
}

pub struct RequestPatchVariantRepository;

impl RequestPatchVariantRepository {
    pub async fn preview(
        database: &DatabaseRuntime,
        input: &RequestPatchVariantInput,
        exclude_variant_id: Option<i64>,
    ) -> DbResult<RequestPatchVariantPreview> {
        let (suffix, normalized) = normalize_variant(input, exclude_variant_id.is_some())?;
        let snapshot = LogicalPublicNameRepository::snapshot(database)
            .await
            .map_err(|error| match error {
                LogicalPublicNameRepositoryError::Persistence(error) => error,
                _ => PersistenceError::DatabaseFatal(Some(
                    "Request Patch namespace snapshot failed".into(),
                )),
            })?;
        scope_from_snapshot(&snapshot, input.provider_id, input.model_id)?;
        let existing = Self::list_by_provider_ids(database, &[input.provider_id]).await?;
        let conflicts = body_conflicts(&normalized, &existing, input, exclude_variant_id);
        let affected_model_count = snapshot
            .state
            .target_models
            .iter()
            .filter(|model| {
                model.provider_id == input.provider_id
                    && input.model_id.is_none_or(|id| id == model.model_id)
            })
            .count();
        Ok(RequestPatchVariantPreview {
            suffix,
            rule_count: normalized.len(),
            valid: conflicts.is_empty(),
            failure_reason: (!conflicts.is_empty())
                .then(|| "request patch conflicts with an active layer".into()),
            conflicts,
            affected_model_count,
        })
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn create(
        database: &DatabaseRuntime,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        stored(
            patch_operation(
                database,
                RequestPatchPublicNameMutationOperation::Create,
                database.id_generator().generate_id(),
                Some(input.clone()),
                PatchAccess::Direct,
                PatchMutationEvidence::HistoricalFixture,
            )
            .await?,
        )
    }

    pub async fn create_audited(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
        audit: DatabaseMutationAudit,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        stored(
            patch_operation(
                database,
                RequestPatchPublicNameMutationOperation::Create,
                variant_id,
                Some(input.clone()),
                PatchAccess::Direct,
                PatchMutationEvidence::Required(audit),
            )
            .await?,
        )
    }
    pub async fn preview_create_public_names(
        database: &DatabaseRuntime,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchPublicNameMutationPreview> {
        Ok(patch_operation(
            database,
            RequestPatchPublicNameMutationOperation::Create,
            database.id_generator().generate_id(),
            Some(input.clone()),
            PatchAccess::Preview,
            PatchMutationEvidence::Preview,
        )
        .await?
        .0)
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn apply_create(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
        contract_version: u16,
        fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        verify_impact_contract_version(contract_version)?;
        stored(
            patch_operation(
                database,
                RequestPatchPublicNameMutationOperation::Create,
                variant_id,
                Some(input.clone()),
                PatchAccess::Apply(fingerprint),
                PatchMutationEvidence::HistoricalFixture,
            )
            .await?,
        )
    }

    pub async fn apply_create_audited(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
        contract_version: u16,
        fingerprint: LogicalPublicNameImpactFingerprint,
        audit: DatabaseMutationAudit,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        verify_impact_contract_version(contract_version)?;
        stored(
            patch_operation(
                database,
                RequestPatchPublicNameMutationOperation::Create,
                variant_id,
                Some(input.clone()),
                PatchAccess::Apply(fingerprint),
                PatchMutationEvidence::Required(audit),
            )
            .await?,
        )
    }
    pub async fn preview_replace_public_names(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchPublicNameMutationPreview> {
        Ok(patch_operation(
            database,
            RequestPatchPublicNameMutationOperation::Replace,
            variant_id,
            Some(input.clone()),
            PatchAccess::Preview,
            PatchMutationEvidence::Preview,
        )
        .await?
        .0)
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn replace(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        stored(
            patch_operation(
                database,
                RequestPatchPublicNameMutationOperation::Replace,
                variant_id,
                Some(input.clone()),
                PatchAccess::Direct,
                PatchMutationEvidence::HistoricalFixture,
            )
            .await?,
        )
    }

    pub async fn replace_audited(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
        audit: DatabaseMutationAudit,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        stored(
            patch_operation(
                database,
                RequestPatchPublicNameMutationOperation::Replace,
                variant_id,
                Some(input.clone()),
                PatchAccess::Direct,
                PatchMutationEvidence::Required(audit),
            )
            .await?,
        )
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn apply_replace(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
        contract_version: u16,
        fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        verify_impact_contract_version(contract_version)?;
        stored(
            patch_operation(
                database,
                RequestPatchPublicNameMutationOperation::Replace,
                variant_id,
                Some(input.clone()),
                PatchAccess::Apply(fingerprint),
                PatchMutationEvidence::HistoricalFixture,
            )
            .await?,
        )
    }

    pub async fn apply_replace_audited(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
        contract_version: u16,
        fingerprint: LogicalPublicNameImpactFingerprint,
        audit: DatabaseMutationAudit,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        verify_impact_contract_version(contract_version)?;
        stored(
            patch_operation(
                database,
                RequestPatchPublicNameMutationOperation::Replace,
                variant_id,
                Some(input.clone()),
                PatchAccess::Apply(fingerprint),
                PatchMutationEvidence::Required(audit),
            )
            .await?,
        )
    }
    pub async fn preview_delete_public_names(
        database: &DatabaseRuntime,
        variant_id: i64,
    ) -> RequestPatchMutationResult<RequestPatchPublicNameMutationPreview> {
        Ok(patch_operation(
            database,
            RequestPatchPublicNameMutationOperation::Delete,
            variant_id,
            None,
            PatchAccess::Preview,
            PatchMutationEvidence::Preview,
        )
        .await?
        .0)
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn soft_delete(
        database: &DatabaseRuntime,
        variant_id: i64,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        stored(
            patch_operation(
                database,
                RequestPatchPublicNameMutationOperation::Delete,
                variant_id,
                None,
                PatchAccess::Direct,
                PatchMutationEvidence::HistoricalFixture,
            )
            .await?,
        )
    }

    pub async fn soft_delete_audited(
        database: &DatabaseRuntime,
        variant_id: i64,
        audit: DatabaseMutationAudit,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        stored(
            patch_operation(
                database,
                RequestPatchPublicNameMutationOperation::Delete,
                variant_id,
                None,
                PatchAccess::Direct,
                PatchMutationEvidence::Required(audit),
            )
            .await?,
        )
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn apply_soft_delete(
        database: &DatabaseRuntime,
        variant_id: i64,
        contract_version: u16,
        fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        verify_impact_contract_version(contract_version)?;
        stored(
            patch_operation(
                database,
                RequestPatchPublicNameMutationOperation::Delete,
                variant_id,
                None,
                PatchAccess::Apply(fingerprint),
                PatchMutationEvidence::HistoricalFixture,
            )
            .await?,
        )
    }

    pub async fn apply_soft_delete_audited(
        database: &DatabaseRuntime,
        variant_id: i64,
        contract_version: u16,
        fingerprint: LogicalPublicNameImpactFingerprint,
        audit: DatabaseMutationAudit,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        verify_impact_contract_version(contract_version)?;
        stored(
            patch_operation(
                database,
                RequestPatchPublicNameMutationOperation::Delete,
                variant_id,
                None,
                PatchAccess::Apply(fingerprint),
                PatchMutationEvidence::Required(audit),
            )
            .await?,
        )
    }
    pub async fn get(
        database: &DatabaseRuntime,
        variant_id: i64,
    ) -> DbResult<RequestPatchVariantAggregate> {
        load_patch_rows(database, Some(&[variant_id]), None, None, true)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| {
                PersistenceError::NotFound(Some("Request Patch Variant not found".into()))
            })
    }
    pub async fn list_by_provider(
        database: &DatabaseRuntime,
        provider_id: i64,
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        load_patch_rows(database, None, Some(&[provider_id]), None, false).await
    }
    pub async fn list_by_model_provider(
        database: &DatabaseRuntime,
        model_id: i64,
        provider_id: i64,
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        load_patch_rows(
            database,
            None,
            Some(&[provider_id]),
            Some(&[model_id]),
            false,
        )
        .await
    }
    pub async fn list_by_provider_ids(
        database: &DatabaseRuntime,
        provider_ids: &[i64],
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        load_patch_rows(database, None, Some(provider_ids), None, false).await
    }
    pub async fn list_by_model_ids(
        database: &DatabaseRuntime,
        model_ids: &[i64],
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        load_patch_rows(database, None, None, Some(model_ids), false).await
    }
    #[cfg(test)]
    pub async fn list_by_provider_ids_including_deleted(
        database: &DatabaseRuntime,
        provider_ids: &[i64],
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        load_patch_rows(database, None, Some(provider_ids), None, true).await
    }
    #[cfg(test)]
    pub async fn list_by_model_ids_including_deleted(
        database: &DatabaseRuntime,
        model_ids: &[i64],
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        load_patch_rows(database, None, None, Some(model_ids), true).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn replace_rule_target_for_test(
        database: &DatabaseRuntime,
        variant_id: i64,
        rule_id: i64,
        target: String,
    ) -> DbResult<()> {
        let aggregate = Self::get(database, variant_id).await?;
        let ordinal = u16::try_from(rule_id).unwrap_or(1);
        let payload_rules = aggregate
            .rules
            .iter()
            .map(|rule| {
                let target = if rule.ordinal == ordinal {
                    target.clone()
                } else {
                    rule.target.clone()
                };
                match rule.operation {
                    RequestPatchOperation::Set => Ok(RequestPatchRulePayloadV1::Set {
                        ordinal: rule.ordinal,
                        placement: rule.placement,
                        target,
                        value_json: serde_json::from_str(rule.value_json.as_deref().ok_or_else(
                            || {
                                PersistenceError::ParamInvalid(Some(
                                    "SET Request Patch fixture rule must contain a value"
                                        .to_string(),
                                ))
                            },
                        )?)
                        .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?,
                        description: rule.description.clone(),
                    }),
                    RequestPatchOperation::Remove => Ok(RequestPatchRulePayloadV1::Remove {
                        ordinal: rule.ordinal,
                        placement: rule.placement,
                        target,
                        description: rule.description.clone(),
                    }),
                }
            })
            .collect::<DbResult<Vec<_>>>()?;
        let codec = CanonicalJsonCodec::try_new(
            MAX_REQUEST_PATCH_PAYLOAD_BYTES,
            MAX_REQUEST_PATCH_JSON_DEPTH + 3,
        )
        .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let canonical = codec
            .encode(&payload_rules)
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let payload_hash = ContentDigest::compute(
            cyder_domain::request_patch::REQUEST_PATCH_RULES_DIGEST_DOMAIN,
            cyder_domain::request_patch::REQUEST_PATCH_RULES_SCHEMA_VERSION,
            &canonical,
        )
        .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let rules_payload = String::from_utf8(canonical.into_vec())
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let current_version_id = aggregate.variant.current_version_id;
        let expected_revision = aggregate.variant.revision;
        let next_revision = expected_revision.checked_add(1).ok_or_else(|| {
            PersistenceError::DatabaseFatal(Some("revision overflow".to_string()))
        })?;
        let version_no = next_revision
            .checked_add(1)
            .ok_or_else(|| PersistenceError::DatabaseFatal(Some("version overflow".to_string())))?;
        let next_version_id = database.id_generator().generate_id();
        let suffix = aggregate.variant.current_suffix;
        let is_enabled = aggregate.variant.is_enabled;
        let expose_in_models = aggregate.variant.expose_in_models;
        let now = Utc::now().timestamp_millis();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(request_patch_variant_version::table).values((
                                    request_patch_variant_version::dsl::id.eq(next_version_id),
                                    request_patch_variant_version::dsl::variant_id.eq(variant_id),
                                    request_patch_variant_version::dsl::version_no.eq(version_no),
                                    request_patch_variant_version::dsl::suffix.eq(&suffix),
                                    request_patch_variant_version::dsl::is_enabled.eq(is_enabled),
                                    request_patch_variant_version::dsl::expose_in_models
                                        .eq(expose_in_models),
                                    request_patch_variant_version::dsl::rules_schema_version.eq(
                                        i16::try_from(cyder_domain::request_patch::REQUEST_PATCH_RULES_SCHEMA_VERSION)
                                            .map_err(|_| PersistenceError::DatabaseFatal(Some(
                                                "rules schema version overflow".to_string(),
                                            )))?,
                                    ),
                                    request_patch_variant_version::dsl::rules_payload
                                        .eq(&rules_payload),
                                    request_patch_variant_version::dsl::payload_hash
                                        .eq(payload_hash.as_bytes().as_slice()),
                                    request_patch_variant_version::dsl::created_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let updated = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    request_patch_variant::table
                                        .filter(request_patch_variant::dsl::id.eq(variant_id))
                                        .filter(
                                            request_patch_variant::dsl::current_version_id
                                                .eq(current_version_id),
                                        )
                                        .filter(
                                            request_patch_variant::dsl::revision
                                                .eq(expected_revision),
                                        ),
                                )
                                .set((
                                    request_patch_variant::dsl::current_version_id
                                        .eq(next_version_id),
                                    request_patch_variant::dsl::current_suffix.eq(&suffix),
                                    request_patch_variant::dsl::revision.eq(next_revision),
                                    request_patch_variant::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if updated != 1 {
                                return Err(PersistenceError::DatabaseFatal(Some(
                                    "test Request Patch revision changed".to_string(),
                                )));
                            }
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await
    }
}

fn normalize_variant(
    input: &RequestPatchVariantInput,
    for_replace: bool,
) -> DbResult<(Option<String>, Vec<NormalizedRequestPatchRule>)> {
    (if for_replace {
        normalize_variant_input_for_replace(input)
    } else {
        normalize_variant_input(input)
    })
    .map_err(|error| PersistenceError::ParamInvalid(error.into_message()))
}

#[derive(Clone, Copy)]
enum PatchAccess {
    Preview,
    Direct,
    Apply(LogicalPublicNameImpactFingerprint),
}
enum PatchMutationEvidence {
    Required(DatabaseMutationAudit),
    Preview,
    #[cfg(any(test, feature = "test-support"))]
    HistoricalFixture,
}

type PatchOutcome = (
    RequestPatchPublicNameMutationPreview,
    Option<RequestPatchVariantAggregate>,
);
fn stored(outcome: PatchOutcome) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
    outcome.1.ok_or_else(|| {
        PersistenceError::DatabaseFatal(Some("Request Patch mutation returned no aggregate".into()))
            .into()
    })
}
fn scope_from_snapshot(
    snapshot: &LogicalPublicNameDatabaseSnapshot,
    provider_id: i64,
    model_id: Option<i64>,
) -> DbResult<RequestPatchScopeState> {
    if !snapshot
        .state
        .providers
        .iter()
        .any(|provider| provider.provider_id == provider_id && !provider.deleted)
    {
        return Err(PersistenceError::NotFound(Some(
            "Request Patch Provider not found".into(),
        )));
    }
    let model_provider_id = model_id
        .map(|id| {
            snapshot
                .state
                .target_models
                .iter()
                .find(|model| model.model_id == id)
                .map(|model| model.provider_id)
                .ok_or_else(|| {
                    PersistenceError::NotFound(Some("Request Patch Model not found".into()))
                })
        })
        .transpose()?;
    if model_id.is_some() && model_provider_id != Some(provider_id) {
        return Err(PersistenceError::ParamInvalid(Some(
            "Request Patch Model/Provider scope is invalid".into(),
        )));
    }
    Ok(RequestPatchScopeState {
        provider_id,
        model_provider_id,
    })
}
async fn patch_operation(
    database: &DatabaseRuntime,
    operation: RequestPatchPublicNameMutationOperation,
    variant_id: i64,
    input: Option<RequestPatchVariantInput>,
    access: PatchAccess,
    audit: PatchMutationEvidence,
) -> RequestPatchMutationResult<PatchOutcome> {
    let version_id = database.id_generator().generate_id();
    database.run_domain_error(DatabaseWorkload::Foreground, move |connection| {
        Box::pin(async move {
            logical_public_name_transaction!(connection as conn, load_snapshot, {
                let before = load_snapshot!();
                let rows = diesel_async::RunQueryDsl::load::<CurrentPatchRow>(
                    current_patch_query!().filter(request_patch_variant::dsl::deleted_at.is_null())
                        .order(request_patch_variant::dsl::id.asc()).select(current_patch_projection!()),
                    &mut *conn,
                ).await.map_err(PersistenceError::from)?;
                let domains = rows.into_iter().map(|row| row.decode().map_err(read_error)).collect::<DbResult<Vec<_>>>()?;
                let current = domains.iter().find(|aggregate| aggregate.root.id == variant_id).cloned();
                if operation == RequestPatchPublicNameMutationOperation::Create && current.is_some() {
                    return Err(PersistenceError::ParamInvalid(Some("Request Patch identity is already used".into())).into());
                }
                if operation != RequestPatchPublicNameMutationOperation::Create && current.is_none() {
                    return Err(PersistenceError::NotFound(Some("Request Patch Variant not found".into())).into());
                }
                let previous_revision = current.as_ref().map(|value| value.root.revision);
                let (provider_id, request_contract, model_id, suffix, enabled, scope) = if let Some(input) = &input {
                    let (suffix, normalized) = normalize_variant(input,
                        operation == RequestPatchPublicNameMutationOperation::Replace)?;
                    let scope = scope_from_snapshot(&before, input.provider_id, input.model_id)?;
                    if let Some(current) = &current {
                        if current.root.provider_id != input.provider_id ||
                            current.root.request_contract != input.request_contract ||
                            current.root.model_id != input.model_id {
                            return Err(PersistenceError::ParamInvalid(Some("Request Patch scope cannot change".into())).into());
                        }
                    }
                    let existing = domains.iter().cloned().map(dto_from_domain).collect::<DbResult<Vec<_>>>()?;
                    if input.enabled && input.model_id.is_some() && suffix.is_some() && normalized.is_empty() {
                        let inherited = existing.iter().any(|aggregate|
                            aggregate.variant.provider_id == input.provider_id &&
                            aggregate.variant.request_contract == input.request_contract &&
                            aggregate.variant.model_id.is_none() && aggregate.variant.current_suffix == suffix &&
                            aggregate.variant.is_enabled && !aggregate.rules.is_empty());
                        if !inherited {
                            return Err(PersistenceError::ParamInvalid(Some(
                                "enabled Model suffix requires effective Provider suffix Rules".into())).into());
                        }
                    }
                    if !body_conflicts(&normalized, &existing, input, Some(variant_id)).is_empty() {
                        return Err(PersistenceError::ParamInvalid(Some("Request Patch conflicts with an active layer".into())).into());
                    }
                    if domains.iter().any(|aggregate| aggregate.root.id != variant_id &&
                        aggregate.root.provider_id == input.provider_id && aggregate.root.request_contract == input.request_contract &&
                        aggregate.root.model_id == input.model_id && aggregate.root.current_suffix == suffix) {
                        return Err(PersistenceError::ParamInvalid(Some("Request Patch scope is already reserved".into())).into());
                    }
                    (input.provider_id, input.request_contract, input.model_id, suffix, input.enabled, scope)
                } else {
                    let current = current.as_ref().expect("Delete requires an existing aggregate");
                    let root = &current.root;
                    (root.provider_id, root.request_contract, root.model_id, None, false,
                        scope_from_snapshot(&before, root.provider_id, root.model_id)?)
                };
                let impact = build_patch_impact(&before, operation, variant_id, provider_id,
                    request_contract, model_id, suffix.clone(), enabled)?;
                let preview = mutation_preview(operation, impact)?;
                match access {
                    PatchAccess::Preview => return Ok((preview, None)),
                    PatchAccess::Direct if preview.classification == RequestPatchPublicNameMutationClass::Destructive =>
                        return Err(RequestPatchMutationError::PreviewRequired { operation, variant_id }),
                    PatchAccess::Apply(expected) => verify_impact_fingerprint(expected, &preview.impact)?,
                    PatchAccess::Direct => {}
                }
                let now = Utc::now().timestamp_millis().max(0);
                match operation {
                    RequestPatchPublicNameMutationOperation::Create => {
                        let input = input.as_ref().expect("Create requires input");
                        let payload = RequestPatchRulesPayload::from_inputs(&input.rules)?;
                        let aggregate = VersionedRequestPatchVariant {
                            root: RequestPatchVariantRoot { id: variant_id, provider_id, request_contract, model_id,
                                current_version_id: version_id, current_suffix: suffix.clone(), revision: 0, deleted_at: None,
                                created_at: now, updated_at: now },
                            current: RequestPatchVariantVersion { id: version_id, variant_id, version_no: 1,
                                suffix, is_enabled: input.enabled, expose_in_models: input.expose_in_models,
                                rules_schema_version: cyder_domain::request_patch::REQUEST_PATCH_RULES_SCHEMA_VERSION,
                                rules_payload: payload.canonical().into(), payload_hash: payload.digest(), created_at: now },
                        };
                        aggregate.validate(scope)?;
                        create_patch_on_connection!(conn, aggregate);
                    }
                    RequestPatchPublicNameMutationOperation::Replace => {
                        let current = current.expect("Replace requires current");
                        let now = now.max(current.current.created_at);
                        let plan = current.plan_update(current.root.revision, version_id, now,
                            input.expect("Replace requires input"), scope)?;
                        append_patch_on_connection!(conn, current.root, plan, now);
                    }
                    RequestPatchPublicNameMutationOperation::Delete => {
                        let current = current.expect("Delete requires current");
                        delete_patch_on_connection!(conn, variant_id, current.root.revision, now.max(current.root.updated_at));
                    }
                }
                let after = load_snapshot!();
                validate_final_state(preview.impact.root(), &before, &after)?;
                validate_projected_final_state(&preview.impact, &after)?;
                let result = diesel_async::RunQueryDsl::first::<CurrentPatchRow>(
                    current_patch_query!().filter(request_patch_variant::dsl::id.eq(variant_id))
                        .select(current_patch_projection!()), &mut *conn,
                ).await.map_err(PersistenceError::from)?.decode().map_err(read_error)?;
                if previous_revision != Some(result.root.revision) {
                    let kind = match operation {
                        RequestPatchPublicNameMutationOperation::Create => OperationKind::RequestPatchCreate,
                        RequestPatchPublicNameMutationOperation::Replace => OperationKind::RequestPatchReplace,
                        RequestPatchPublicNameMutationOperation::Delete => OperationKind::RequestPatchDelete,
                    };
                    let audit = match audit {
                        PatchMutationEvidence::Required(audit) => MutationAudit::Required(audit),
                        #[cfg(any(test, feature = "test-support"))]
                        PatchMutationEvidence::HistoricalFixture => MutationAudit::HistoricalFixture,
                        PatchMutationEvidence::Preview => return Err(PersistenceError::ParamInvalid(Some("preview cannot commit a patch mutation".into())).into()),
                    };
                    audit.require(kind, OperationTarget::RequestPatch { provider_id, model_id, id: variant_id }, Some(result.root.revision))?;
                    append_mutation_audit!(conn, audit);
                }
                Ok((preview, Some(dto_from_domain(result)?)))
            })
        })
    }).await
}

async fn load_patch_rows(
    database: &DatabaseRuntime,
    variant_ids: Option<&[i64]>,
    provider_ids: Option<&[i64]>,
    model_ids: Option<&[i64]>,
    include_deleted: bool,
) -> DbResult<Vec<RequestPatchVariantAggregate>> {
    if variant_ids.is_some_and(<[i64]>::is_empty)
        || provider_ids.is_some_and(<[i64]>::is_empty)
        || model_ids.is_some_and(<[i64]>::is_empty)
    {
        return Ok(Vec::new());
    }
    let variant_ids = variant_ids.map(<[i64]>::to_vec);
    let provider_ids = provider_ids.map(<[i64]>::to_vec);
    let model_ids = model_ids.map(<[i64]>::to_vec);
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let mut query = current_patch_query!().into_boxed();
                    if let Some(ids) = variant_ids {
                        query = query.filter(request_patch_variant::dsl::id.eq_any(ids));
                    }
                    if let Some(ids) = provider_ids {
                        query = query.filter(request_patch_variant::dsl::provider_id.eq_any(ids));
                    }
                    if let Some(ids) = model_ids {
                        query = query.filter(request_patch_variant::dsl::model_id.eq_any(ids));
                    }
                    if !include_deleted {
                        query = query.filter(request_patch_variant::dsl::deleted_at.is_null());
                    }
                    diesel_async::RunQueryDsl::load::<CurrentPatchRow>(
                        query
                            .order(request_patch_variant::dsl::id.asc())
                            .select(current_patch_projection!()),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?
                    .into_iter()
                    .map(|row| dto_from_domain(row.decode().map_err(read_error)?))
                    .collect()
                })
            })
        })
        .await
}

#[cfg(test)]
mod tests;
