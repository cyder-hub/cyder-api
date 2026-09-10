use chrono::Utc;
use diesel::prelude::*;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::DbResult;
use crate::error::PersistenceError;
use crate::logical_public_name::{
    LogicalPublicNameDatabaseSnapshot, LogicalPublicNameRepository,
    LogicalPublicNameRepositoryError, validate_final_state, verify_impact_contract_version,
    verify_impact_fingerprint,
};
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
#[cfg(any(test, feature = "test-support"))]
use cyder_domain::canonical::CanonicalJsonCodec;
use cyder_domain::canonical::ContentDigest;
use cyder_domain::enums::{RequestPatchOperation, RequestPatchPlacement};
use cyder_domain::logical_model::{
    LogicalPublicNameImpactFingerprint, LogicalPublicNameImpactOperation,
    LogicalPublicNameImpactRoot, LogicalPublicNameImpactRootKind, LogicalPublicNameImpactV1,
    LogicalPublicNamePatchVariantState, LogicalPublicNameRegistry,
};
#[cfg(any(test, feature = "test-support"))]
use cyder_domain::payload::{MAX_REQUEST_PATCH_JSON_DEPTH, MAX_REQUEST_PATCH_PAYLOAD_BYTES};
use cyder_domain::request_patch::{
    NormalizedRequestPatchRule, RequestPatchPublicNameMutationClass, RequestPatchRulePayloadV1,
    RequestPatchRulesPayload, RequestPatchScopeState, RequestPatchVariantInput,
    RequestPatchVariantRoot, RequestPatchVariantVersion, VersionedRequestPatchVariant,
    classify_request_patch_public_name_mutation, is_body_ancestor_or_descendant,
    normalize_variant_input,
};

mod versioned_write;

mod _postgres_model {}
mod _sqlite_model {}

pub use versioned_write::{RequestPatchVersionedWriteError, RequestPatchVersionedWriter};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RequestPatchVariant {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    pub impact: LogicalPublicNameImpactV1,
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

#[derive(Queryable)]
struct RequestPatchCurrentRow {
    id: i64,
    source_id: i64,
    model_id: Option<i64>,
    current_version_id: i64,
    current_suffix: Option<String>,
    revision: i64,
    deleted_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
    version_no: i64,
    suffix: Option<String>,
    is_enabled: bool,
    expose_in_models: bool,
    rules_schema_version: i16,
    rules_payload: String,
    payload_hash: Vec<u8>,
    version_created_at: i64,
}

impl RequestPatchCurrentRow {
    fn decode(self) -> DbResult<RequestPatchVariantAggregate> {
        let digest = ContentDigest::try_from_slice(&self.payload_hash)
            .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
        let payload = RequestPatchRulesPayload::decode(&self.rules_payload, digest)
            .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
        if i32::from(self.rules_schema_version)
            != i32::try_from(cyder_domain::request_patch::REQUEST_PATCH_RULES_SCHEMA_VERSION)
                .unwrap_or(i32::MAX)
            || self.current_suffix != self.suffix
        {
            return Err(PersistenceError::DatabaseFatal(Some(
                "Request Patch current Version projection is inconsistent".to_string(),
            )));
        }
        let rules = payload
            .rules()
            .iter()
            .map(|rule| match rule {
                RequestPatchRulePayloadV1::Set {
                    ordinal,
                    placement,
                    target,
                    value_json,
                    description,
                } => RequestPatchRule {
                    version_id: self.current_version_id,
                    ordinal: *ordinal,
                    placement: *placement,
                    target: target.clone(),
                    operation: RequestPatchOperation::Set,
                    value_json: Some(value_json.to_string()),
                    description: description.clone(),
                    deleted_at: None,
                    created_at: self.version_created_at,
                    updated_at: self.version_created_at,
                },
                RequestPatchRulePayloadV1::Remove {
                    ordinal,
                    placement,
                    target,
                    description,
                } => RequestPatchRule {
                    version_id: self.current_version_id,
                    ordinal: *ordinal,
                    placement: *placement,
                    target: target.clone(),
                    operation: RequestPatchOperation::Remove,
                    value_json: None,
                    description: description.clone(),
                    deleted_at: None,
                    created_at: self.version_created_at,
                    updated_at: self.version_created_at,
                },
            })
            .collect();
        Ok(RequestPatchVariantAggregate {
            variant: RequestPatchVariant {
                id: self.id,
                source_id: self.source_id,
                model_id: self.model_id,
                current_version_id: self.current_version_id,
                current_suffix: self.current_suffix,
                revision: self.revision,
                is_enabled: self.is_enabled,
                expose_in_models: self.expose_in_models,
                deleted_at: self.deleted_at,
                created_at: self.created_at,
                updated_at: self.updated_at,
            },
            rules,
        })
    }

    fn into_domain(self) -> DbResult<VersionedRequestPatchVariant> {
        let digest = ContentDigest::try_from_slice(&self.payload_hash)
            .map_err(|error| PersistenceError::DatabaseFatal(Some(error.to_string())))?;
        Ok(VersionedRequestPatchVariant {
            root: RequestPatchVariantRoot {
                id: self.id,
                source_id: self.source_id,
                model_id: self.model_id,
                current_version_id: self.current_version_id,
                current_suffix: self.current_suffix,
                revision: self.revision,
                deleted_at: self.deleted_at,
                created_at: self.created_at,
                updated_at: self.updated_at,
            },
            current: RequestPatchVariantVersion {
                id: self.current_version_id,
                variant_id: self.id,
                version_no: self.version_no,
                suffix: self.suffix,
                is_enabled: self.is_enabled,
                expose_in_models: self.expose_in_models,
                rules_schema_version: u32::try_from(self.rules_schema_version).map_err(|_| {
                    PersistenceError::DatabaseFatal(Some(
                        "invalid Request Patch rules schema version".to_string(),
                    ))
                })?,
                rules_payload: self.rules_payload,
                payload_hash: digest,
                created_at: self.version_created_at,
            },
        })
    }
}

macro_rules! patch_projection {
    () => {
        (
            request_patch_variant::dsl::id,
            request_patch_variant::dsl::source_id,
            request_patch_variant::dsl::model_id,
            request_patch_variant::dsl::current_version_id,
            request_patch_variant::dsl::current_suffix,
            request_patch_variant::dsl::revision,
            request_patch_variant::dsl::deleted_at,
            request_patch_variant::dsl::created_at,
            request_patch_variant::dsl::updated_at,
            request_patch_variant_version::dsl::version_no,
            request_patch_variant_version::dsl::suffix,
            request_patch_variant_version::dsl::is_enabled,
            request_patch_variant_version::dsl::expose_in_models,
            request_patch_variant_version::dsl::rules_schema_version,
            request_patch_variant_version::dsl::rules_payload,
            request_patch_variant_version::dsl::payload_hash,
            request_patch_variant_version::dsl::created_at,
        )
    };
}

macro_rules! current_patch_query {
    () => {
        request_patch_variant::table.inner_join(
            request_patch_variant_version::table.on(request_patch_variant_version::dsl::id
                .eq(request_patch_variant::dsl::current_version_id)),
        )
    };
}

fn patch_impact_root(
    before: &LogicalPublicNameDatabaseSnapshot,
    after: &LogicalPublicNameDatabaseSnapshot,
    variant_id: i64,
    source_id: i64,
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
            family.declared_source_ids.contains(&source_id)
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
        affected_source_ids: vec![source_id],
        affected_variant_ids: vec![variant_id],
    }
}

fn build_patch_impact(
    before: &LogicalPublicNameDatabaseSnapshot,
    operation: RequestPatchPublicNameMutationOperation,
    variant_id: i64,
    source_id: i64,
    model_id: Option<i64>,
    suffix: Option<String>,
    enabled: bool,
) -> RequestPatchMutationResult<LogicalPublicNameImpactV1> {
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
                source_id,
                model_id,
                suffix,
                enabled,
            });
    }
    after.registry = LogicalPublicNameRegistry::build(&after.state);
    let root = patch_impact_root(before, &after, variant_id, source_id, model_id);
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
    impact: LogicalPublicNameImpactV1,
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
            && aggregate.variant.source_id == input.source_id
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
        let (suffix, normalized) = normalize_variant(input)?;
        validate_owner(database, input.source_id, input.model_id).await?;
        let existing = Self::list_by_source_ids(database, &[input.source_id]).await?;
        let conflicts = body_conflicts(&normalized, &existing, input, exclude_variant_id);
        let affected_model_count = if input.model_id.is_some() { 1 } else { 0 };
        Ok(RequestPatchVariantPreview {
            suffix,
            rule_count: normalized.len(),
            valid: conflicts.is_empty(),
            failure_reason: (!conflicts.is_empty())
                .then(|| "request patch conflicts with an active layer".to_string()),
            conflicts,
            affected_model_count,
        })
    }

    pub async fn create(
        database: &DatabaseRuntime,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        let variant_id = database.id_generator().generate_id();
        let preview =
            Self::preview_create_public_names_with_id(database, variant_id, input).await?;
        if preview.classification == RequestPatchPublicNameMutationClass::Destructive {
            return Err(RequestPatchMutationError::PreviewRequired {
                operation: preview.operation,
                variant_id,
            });
        }
        create_with_id(database, variant_id, input).await
    }

    pub async fn preview_create_public_names(
        database: &DatabaseRuntime,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchPublicNameMutationPreview> {
        let variant_id = database.id_generator().generate_id();
        Self::preview_create_public_names_with_id(database, variant_id, input).await
    }

    async fn preview_create_public_names_with_id(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchPublicNameMutationPreview> {
        Self::preview(database, input, None).await?;
        let (suffix, _) = normalize_variant_input(input)?;
        let before = LogicalPublicNameRepository::snapshot(database).await?;
        mutation_preview(
            RequestPatchPublicNameMutationOperation::Create,
            build_patch_impact(
                &before,
                RequestPatchPublicNameMutationOperation::Create,
                variant_id,
                input.source_id,
                input.model_id,
                suffix,
                input.enabled,
            )?,
        )
    }

    pub async fn apply_create(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        verify_impact_contract_version(contract_version)?;
        let preview =
            Self::preview_create_public_names_with_id(database, variant_id, input).await?;
        verify_impact_fingerprint(state_fingerprint, &preview.impact)?;
        create_with_id(database, variant_id, input).await
    }

    pub async fn preview_replace_public_names(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchPublicNameMutationPreview> {
        Self::preview(database, input, Some(variant_id)).await?;
        let current = Self::get(database, variant_id).await?;
        if current.variant.source_id != input.source_id
            || current.variant.model_id != input.model_id
        {
            return Err(PersistenceError::ParamInvalid(Some(
                "Request Patch scope cannot change".to_string(),
            ))
            .into());
        }
        let (suffix, _) = normalize_variant_input(input)?;
        let before = LogicalPublicNameRepository::snapshot(database).await?;
        mutation_preview(
            RequestPatchPublicNameMutationOperation::Replace,
            build_patch_impact(
                &before,
                RequestPatchPublicNameMutationOperation::Replace,
                variant_id,
                input.source_id,
                input.model_id,
                suffix,
                input.enabled,
            )?,
        )
    }

    pub async fn replace(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        let preview = Self::preview_replace_public_names(database, variant_id, input).await?;
        if preview.classification == RequestPatchPublicNameMutationClass::Destructive {
            return Err(RequestPatchMutationError::PreviewRequired {
                operation: preview.operation,
                variant_id,
            });
        }
        replace_current(database, variant_id, input).await
    }

    pub async fn apply_replace(
        database: &DatabaseRuntime,
        variant_id: i64,
        input: &RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        verify_impact_contract_version(contract_version)?;
        let preview = Self::preview_replace_public_names(database, variant_id, input).await?;
        verify_impact_fingerprint(state_fingerprint, &preview.impact)?;
        replace_current(database, variant_id, input).await
    }

    pub async fn preview_delete_public_names(
        database: &DatabaseRuntime,
        variant_id: i64,
    ) -> RequestPatchMutationResult<RequestPatchPublicNameMutationPreview> {
        let current = Self::get(database, variant_id).await?;
        let before = LogicalPublicNameRepository::snapshot(database).await?;
        mutation_preview(
            RequestPatchPublicNameMutationOperation::Delete,
            build_patch_impact(
                &before,
                RequestPatchPublicNameMutationOperation::Delete,
                variant_id,
                current.variant.source_id,
                current.variant.model_id,
                None,
                false,
            )?,
        )
    }

    pub async fn soft_delete(
        database: &DatabaseRuntime,
        variant_id: i64,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        let preview = Self::preview_delete_public_names(database, variant_id).await?;
        if preview.classification == RequestPatchPublicNameMutationClass::Destructive {
            return Err(RequestPatchMutationError::PreviewRequired {
                operation: preview.operation,
                variant_id,
            });
        }
        delete_current(database, variant_id).await
    }

    pub async fn apply_soft_delete(
        database: &DatabaseRuntime,
        variant_id: i64,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
        verify_impact_contract_version(contract_version)?;
        let preview = Self::preview_delete_public_names(database, variant_id).await?;
        verify_impact_fingerprint(state_fingerprint, &preview.impact)?;
        delete_current(database, variant_id).await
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
                PersistenceError::NotFound(Some(format!(
                    "Request Patch Variant {variant_id} not found"
                )))
            })
    }

    pub async fn list_by_source(
        database: &DatabaseRuntime,
        source_id: i64,
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        load_patch_rows(database, None, Some(&[source_id]), None, false).await
    }

    pub async fn list_by_model_source(
        database: &DatabaseRuntime,
        model_id: i64,
        source_id: i64,
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        load_patch_rows(database, None, Some(&[source_id]), Some(&[model_id]), false).await
    }

    pub async fn validate_source_reactivation(
        database: &DatabaseRuntime,
        source_id: i64,
    ) -> DbResult<()> {
        let source_scope = load_scope(database, source_id, None).await?;
        let model_ids = load_executable_model_ids_for_source(
            database,
            source_scope.source_provider_id,
            source_id,
        )
        .await?;
        let aggregates = Self::list_by_source(database, source_id).await?;
        validate_reactivated_variant_combinations(&aggregates, &model_ids)
    }

    pub async fn validate_model_source_reactivation(
        database: &DatabaseRuntime,
        model_id: i64,
        source_ids: &[i64],
    ) -> DbResult<()> {
        let model = crate::model::ModelRepository::get_by_id(database, model_id).await?;
        for source_id in source_ids {
            let source = crate::provider::UpstreamSourceRepository::get_active_by_id_for_provider(
                database,
                *source_id,
                model.provider_id,
            )
            .await?;
            if !source.is_enabled {
                continue;
            }
            let aggregates = Self::list_by_source(database, *source_id).await?;
            validate_reactivated_variant_combinations(&aggregates, &[model_id])?;
        }
        Ok(())
    }

    pub async fn list_by_source_ids(
        database: &DatabaseRuntime,
        source_ids: &[i64],
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        load_patch_rows(database, None, Some(source_ids), None, false).await
    }

    pub async fn list_by_model_ids(
        database: &DatabaseRuntime,
        model_ids: &[i64],
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        load_patch_rows(database, None, None, Some(model_ids), false).await
    }

    #[cfg(test)]
    pub async fn list_by_source_ids_including_deleted(
        database: &DatabaseRuntime,
        source_ids: &[i64],
    ) -> DbResult<Vec<RequestPatchVariantAggregate>> {
        load_patch_rows(database, None, Some(source_ids), None, true).await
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
) -> DbResult<(Option<String>, Vec<NormalizedRequestPatchRule>)> {
    normalize_variant_input(input)
        .map_err(|error| PersistenceError::ParamInvalid(error.into_message()))
}

async fn create_with_id(
    database: &DatabaseRuntime,
    variant_id: i64,
    input: &RequestPatchVariantInput,
) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
    let preview = RequestPatchVariantRepository::preview(database, input, None).await?;
    if !preview.valid {
        return Err(PersistenceError::ParamInvalid(preview.failure_reason).into());
    }
    let now = Utc::now().timestamp_millis();
    let version_id = database.id_generator().generate_id();
    let (suffix, _) = normalize_variant_input(input)?;
    let payload = RequestPatchRulesPayload::from_inputs(&input.rules)?;
    let aggregate = VersionedRequestPatchVariant {
        root: RequestPatchVariantRoot {
            id: variant_id,
            source_id: input.source_id,
            model_id: input.model_id,
            current_version_id: version_id,
            current_suffix: suffix.clone(),
            revision: 0,
            deleted_at: None,
            created_at: now,
            updated_at: now,
        },
        current: RequestPatchVariantVersion {
            id: version_id,
            variant_id,
            version_no: 1,
            suffix,
            is_enabled: input.enabled,
            expose_in_models: input.expose_in_models,
            rules_schema_version: cyder_domain::request_patch::REQUEST_PATCH_RULES_SCHEMA_VERSION,
            rules_payload: payload.canonical().to_string(),
            payload_hash: payload.digest(),
            created_at: now,
        },
    };
    RequestPatchVersionedWriter::create(database, aggregate).await?;
    Ok(RequestPatchVariantRepository::get(database, variant_id).await?)
}

async fn replace_current(
    database: &DatabaseRuntime,
    variant_id: i64,
    input: &RequestPatchVariantInput,
) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
    let preview = RequestPatchVariantRepository::preview(database, input, Some(variant_id)).await?;
    if !preview.valid {
        return Err(PersistenceError::ParamInvalid(preview.failure_reason).into());
    }
    let current = load_domain_patch(database, variant_id).await?;
    let scope = load_scope(database, current.root.source_id, current.root.model_id).await?;
    let now = Utc::now().timestamp_millis();
    let plan = current.plan_update(
        current.root.revision,
        database.id_generator().generate_id(),
        now,
        input.clone(),
        scope,
    )?;
    RequestPatchVersionedWriter::commit_version(database, current.root, plan, now).await?;
    Ok(RequestPatchVariantRepository::get(database, variant_id).await?)
}

async fn delete_current(
    database: &DatabaseRuntime,
    variant_id: i64,
) -> RequestPatchMutationResult<RequestPatchVariantAggregate> {
    let mut aggregate = RequestPatchVariantRepository::get(database, variant_id).await?;
    let now = Utc::now().timestamp_millis();
    RequestPatchVersionedWriter::soft_delete(database, variant_id, aggregate.variant.revision, now)
        .await?;
    aggregate.variant.deleted_at = Some(now);
    aggregate.variant.revision = aggregate.variant.revision.checked_add(1).ok_or_else(|| {
        PersistenceError::DatabaseFatal(Some("Request Patch revision overflow".to_string()))
    })?;
    aggregate.variant.updated_at = now;
    Ok(aggregate)
}

async fn load_domain_patch(
    database: &DatabaseRuntime,
    variant_id: i64,
) -> DbResult<VersionedRequestPatchVariant> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    diesel_async::RunQueryDsl::first::<RequestPatchCurrentRow>(
                        current_patch_query!()
                            .filter(request_patch_variant::dsl::id.eq(variant_id))
                            .filter(request_patch_variant::dsl::deleted_at.is_null())
                            .select(patch_projection!()),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?
                    .into_domain()
                })
            })
        })
        .await
}

async fn load_patch_rows(
    database: &DatabaseRuntime,
    variant_ids: Option<&[i64]>,
    source_ids: Option<&[i64]>,
    model_ids: Option<&[i64]>,
    include_deleted: bool,
) -> DbResult<Vec<RequestPatchVariantAggregate>> {
    if variant_ids.is_some_and(<[i64]>::is_empty)
        || source_ids.is_some_and(<[i64]>::is_empty)
        || model_ids.is_some_and(<[i64]>::is_empty)
    {
        return Ok(Vec::new());
    }
    let variant_ids = variant_ids.map(<[i64]>::to_vec);
    let source_ids = source_ids.map(<[i64]>::to_vec);
    let model_ids = model_ids.map(<[i64]>::to_vec);
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let mut query = current_patch_query!().into_boxed();
                    if let Some(ids) = variant_ids {
                        query = query.filter(request_patch_variant::dsl::id.eq_any(ids));
                    }
                    if let Some(ids) = source_ids {
                        query = query.filter(request_patch_variant::dsl::source_id.eq_any(ids));
                    }
                    if let Some(ids) = model_ids {
                        query = query.filter(request_patch_variant::dsl::model_id.eq_any(ids));
                    }
                    if !include_deleted {
                        query = query.filter(request_patch_variant::dsl::deleted_at.is_null());
                    }
                    diesel_async::RunQueryDsl::load::<RequestPatchCurrentRow>(
                        query
                            .order(request_patch_variant::dsl::id.asc())
                            .select(patch_projection!()),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?
                    .into_iter()
                    .map(RequestPatchCurrentRow::decode)
                    .collect()
                })
            })
        })
        .await
}

fn validate_reactivated_variant_combinations(
    aggregates: &[RequestPatchVariantAggregate],
    model_ids: &[i64],
) -> DbResult<()> {
    let validate_for_model = |model_id: Option<i64>| {
        let active = aggregates
            .iter()
            .filter(|aggregate| {
                aggregate.variant.is_enabled
                    && (aggregate.variant.model_id.is_none()
                        || aggregate.variant.model_id == model_id)
            })
            .collect::<Vec<_>>();

        for aggregate in &active {
            if aggregate.rules.is_empty() {
                let inherits_source_suffix = aggregate.variant.model_id.is_some()
                    && aggregate
                        .variant
                        .current_suffix
                        .as_ref()
                        .is_some_and(|suffix| {
                            active.iter().any(|source| {
                                source.variant.model_id.is_none()
                                    && source.variant.current_suffix.as_ref() == Some(suffix)
                                    && !source.rules.is_empty()
                            })
                        });
                if !inherits_source_suffix {
                    return Err(PersistenceError::ParamInvalid(Some(format!(
                        "enabled request patch Variant {} has no effective Rules",
                        aggregate.variant.id
                    ))));
                }
            }
        }

        for (left_index, left) in active.iter().enumerate() {
            for right in active.iter().skip(left_index + 1) {
                let suffixes_can_coexist =
                    match (&left.variant.current_suffix, &right.variant.current_suffix) {
                        (Some(left), Some(right)) => left == right,
                        _ => true,
                    };
                if !suffixes_can_coexist {
                    continue;
                }
                for left_rule in &left.rules {
                    for right_rule in &right.rules {
                        if left_rule.placement == RequestPatchPlacement::Body
                            && right_rule.placement == RequestPatchPlacement::Body
                            && is_body_ancestor_or_descendant(&left_rule.target, &right_rule.target)
                        {
                            return Err(PersistenceError::ParamInvalid(Some(format!(
                                "BODY target '{}' in Variant {} conflicts with Variant {} target '{}'",
                                left_rule.target,
                                left.variant.id,
                                right.variant.id,
                                right_rule.target
                            ))));
                        }
                    }
                }
            }
        }
        Ok(())
    };

    validate_for_model(None)?;
    for model_id in model_ids {
        validate_for_model(Some(*model_id))?;
    }
    Ok(())
}

async fn load_executable_model_ids_for_source(
    database: &DatabaseRuntime,
    provider_id: i64,
    source_id: i64,
) -> DbResult<Vec<i64>> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let models = diesel_async::RunQueryDsl::load::<(i64, i64, String)>(
                        model::table
                            .inner_join(
                                model_version::table
                                    .on(model_version::dsl::id.eq(model::dsl::current_version_id)),
                            )
                            .filter(model::dsl::provider_id.eq(provider_id))
                            .filter(model::dsl::deleted_at.is_null())
                            .filter(model_version::dsl::is_enabled.eq(true))
                            .select((
                                model::dsl::id,
                                model::dsl::current_version_id,
                                model_version::dsl::source_selection_mode,
                            )),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?;
                    if models.is_empty() {
                        return Ok(Vec::new());
                    }
                    let current_version_ids = models
                        .iter()
                        .map(|(_, version_id, _)| *version_id)
                        .collect::<Vec<_>>();
                    let explicitly_bound_versions = diesel_async::RunQueryDsl::load::<i64>(
                        model_version_source_binding::table
                            .filter(
                                model_version_source_binding::dsl::model_version_id
                                    .eq_any(current_version_ids),
                            )
                            .filter(model_version_source_binding::dsl::source_id.eq(source_id))
                            .select(model_version_source_binding::dsl::model_version_id),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?
                    .into_iter()
                    .collect::<std::collections::BTreeSet<_>>();
                    models
                        .into_iter()
                        .filter_map(|(model_id, version_id, mode)| match mode.as_str() {
                            "INHERIT_ALL" => Some(Ok(model_id)),
                            "EXPLICIT" if explicitly_bound_versions.contains(&version_id) => {
                                Some(Ok(model_id))
                            }
                            "EXPLICIT" => None,
                            _ => Some(Err(PersistenceError::DatabaseFatal(Some(format!(
                                "model {model_id} has invalid source selection mode"
                            ))))),
                        })
                        .collect()
                })
            })
        })
        .await
}

async fn validate_owner(
    database: &DatabaseRuntime,
    source_id: i64,
    model_id: Option<i64>,
) -> DbResult<()> {
    let scope = load_scope(database, source_id, model_id).await?;
    if scope.model_provider_id.is_some()
        && (!scope.model_has_current_source_binding
            || scope.model_provider_id != Some(scope.source_provider_id))
    {
        return Err(PersistenceError::ParamInvalid(Some(
            "Request Patch Model/Source scope is invalid".to_string(),
        )));
    }
    Ok(())
}

async fn load_scope(
    database: &DatabaseRuntime,
    source_id: i64,
    model_id: Option<i64>,
) -> DbResult<RequestPatchScopeState> {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let source_provider_id = diesel_async::RunQueryDsl::first::<i64>(
                        upstream_source::table
                            .filter(upstream_source::dsl::id.eq(source_id))
                            .filter(upstream_source::dsl::deleted_at.is_null())
                            .select(upstream_source::dsl::provider_id),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?;
                    let (model_provider_id, model_has_current_source_binding) =
                        if let Some(model_id) = model_id {
                            let row = diesel_async::RunQueryDsl::first::<(i64, i64, String)>(
                                model::table
                                    .inner_join(model_version::table.on(
                                        model_version::dsl::id.eq(model::dsl::current_version_id),
                                    ))
                                    .filter(model::dsl::id.eq(model_id))
                                    .filter(model::dsl::deleted_at.is_null())
                                    .select((
                                        model::dsl::provider_id,
                                        model::dsl::current_version_id,
                                        model_version::dsl::source_selection_mode,
                                    )),
                                &mut **conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let count = diesel_async::RunQueryDsl::first::<i64>(
                                model_version_source_binding::table
                                    .filter(
                                        model_version_source_binding::dsl::model_version_id
                                            .eq(row.1),
                                    )
                                    .filter(
                                        model_version_source_binding::dsl::source_id.eq(source_id),
                                    )
                                    .select(diesel::dsl::count_star()),
                                &mut **conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            (Some(row.0), row.2 == "INHERIT_ALL" || count == 1)
                        } else {
                            (None, false)
                        };
                    Ok(RequestPatchScopeState {
                        source_provider_id,
                        model_provider_id,
                        model_has_current_source_binding,
                    })
                })
            })
        })
        .await
}

#[cfg(test)]
mod tests;
