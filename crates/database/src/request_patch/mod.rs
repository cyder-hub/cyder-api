use chrono::Utc;
use diesel::prelude::*;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{
    DbResult,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use crate::db_object;
use crate::error::PersistenceError;
use crate::logical_public_name::{
    LogicalPublicNameDatabaseSnapshot, LogicalPublicNameRepositoryError,
    logical_public_name_transaction, validate_final_state, validate_projected_final_state,
    verify_impact_contract_version, verify_impact_fingerprint,
};
use cyder_domain::enums::{RequestPatchOperation, RequestPatchPlacement};
use cyder_domain::logical_model::{
    LogicalPublicNameImpactFingerprint, LogicalPublicNameImpactOperation,
    LogicalPublicNameImpactRoot, LogicalPublicNameImpactRootKind, LogicalPublicNameImpactV1,
    LogicalPublicNamePatchVariantState, LogicalPublicNameRegistry,
};
use cyder_domain::request_patch::{
    NormalizedRequestPatchRule, RequestPatchPublicNameMutationClass, RequestPatchValidationError,
    RequestPatchVariantInput, classify_request_patch_public_name_mutation,
    is_body_ancestor_or_descendant, normalize_target, normalize_variant_input,
    normalize_variant_input_for_replace, validate_reserved_target,
};

db_object! {
    #[derive(Queryable, Selectable, Identifiable, Debug, Clone, Serialize)]
    #[diesel(table_name = request_patch_variant)]
    pub struct RequestPatchVariant {
        pub id: i64,
        pub source_id: i64,
        pub model_id: Option<i64>,
        pub suffix: Option<String>,
        pub enabled: bool,
        pub expose_in_models: bool,
        pub deleted_at: Option<i64>,
        pub created_at: i64,
        pub updated_at: i64,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_patch_variant)]
    pub struct NewRequestPatchVariant {
        pub id: i64,
        pub source_id: i64,
        pub model_id: Option<i64>,
        pub suffix: Option<String>,
        pub enabled: bool,
        pub expose_in_models: bool,
        pub created_at: i64,
        pub updated_at: i64,
    }

    #[derive(Queryable, Selectable, Identifiable, Debug, Clone, Serialize)]
    #[diesel(table_name = request_patch_rule)]
    pub struct RequestPatchRule {
        pub id: i64,
        pub variant_id: i64,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestPatchPlacement)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestPatchPlacement)]
        pub placement: RequestPatchPlacement,
        pub target: String,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestPatchOperation)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestPatchOperation)]
        pub operation: RequestPatchOperation,
        pub value_json: Option<String>,
        pub description: Option<String>,
        pub deleted_at: Option<i64>,
        pub created_at: i64,
        pub updated_at: i64,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = request_patch_rule)]
    pub struct NewRequestPatchRule {
        pub id: i64,
        pub variant_id: i64,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestPatchPlacement)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestPatchPlacement)]
        pub placement: RequestPatchPlacement,
        pub target: String,
        #[diesel(deserialize_as = crate::schema::db_enum::DbRequestPatchOperation)]
        #[diesel(serialize_as = crate::schema::db_enum::DbRequestPatchOperation)]
        pub operation: RequestPatchOperation,
        pub value_json: Option<String>,
        pub description: Option<String>,
        pub created_at: i64,
        pub updated_at: i64,
    }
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

impl From<diesel::result::Error> for RequestPatchMutationError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("request patch mutation transaction", source)
    }
}

pub type RequestPatchMutationResult<T> = Result<T, RequestPatchMutationError>;

fn db_error(operation: &'static str, source: diesel::result::Error) -> RequestPatchMutationError {
    RequestPatchMutationError::PublicName(LogicalPublicNameRepositoryError::Database {
        operation,
        source,
    })
}

#[derive(Debug, Clone, Copy)]
enum RequestPatchMutationConfirmation {
    Direct,
    Confirmed {
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    },
}

fn patch_variant_impact_root(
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
                && model_id.is_none_or(|model_id| {
                    target_by_logical.get(&family.logical_model_id) == Some(&model_id)
                })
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

fn build_patch_variant_impact(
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
    let root = patch_variant_impact_root(before, &after, variant_id, source_id, model_id);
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

fn authorize_public_name_mutation(
    preview: &RequestPatchPublicNameMutationPreview,
    variant_id: i64,
    confirmation: RequestPatchMutationConfirmation,
) -> RequestPatchMutationResult<()> {
    match confirmation {
        RequestPatchMutationConfirmation::Direct
            if preview.classification == RequestPatchPublicNameMutationClass::Destructive =>
        {
            Err(RequestPatchMutationError::PreviewRequired {
                operation: preview.operation,
                variant_id,
            })
        }
        RequestPatchMutationConfirmation::Direct => Ok(()),
        RequestPatchMutationConfirmation::Confirmed {
            contract_version,
            state_fingerprint,
        } => {
            verify_impact_contract_version(contract_version)?;
            verify_impact_fingerprint(state_fingerprint, &preview.impact)?;
            Ok(())
        }
    }
}

#[derive(Debug, Clone)]
struct VariantSnapshot {
    variant: RequestPatchVariant,
    rules: Vec<RequestPatchRule>,
}

impl From<RequestPatchValidationError> for PersistenceError {
    fn from(error: RequestPatchValidationError) -> Self {
        Self::ParamInvalid(error.into_message())
    }
}

fn database_error(context: &str, error: impl std::fmt::Display) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("{context}: {error}")))
}

fn map_write_error(context: &str, error: diesel::result::Error) -> PersistenceError {
    match error {
        diesel::result::Error::DatabaseError(
            diesel::result::DatabaseErrorKind::UniqueViolation,
            _,
        ) => PersistenceError::DatabaseDup(Some(context.to_string())),
        other => database_error(context, other),
    }
}

macro_rules! validate_owner_async {
    ($conn:expr, $source_id:expr, $model_id:expr) => {{
        let query = upstream_source::table
            .filter(upstream_source::dsl::id.eq($source_id))
            .select((
                upstream_source::dsl::id,
                upstream_source::dsl::provider_id,
                upstream_source::dsl::deleted_at,
            ));
        let source_row =
            diesel_async::RunQueryDsl::first::<(i64, i64, Option<i64>)>(query, &mut *$conn)
                .await
                .optional()
                .map_err(|error| database_error("failed to validate request patch Source", error))?
                .ok_or_else(|| {
                    PersistenceError::NotFound(Some(format!(
                        "upstream source {} not found",
                        $source_id
                    )))
                })?;
        if source_row.2.is_some() {
            return Err(PersistenceError::NotFound(Some(format!(
                "upstream source {} is deleted",
                $source_id
            )))
            .into());
        }
        if let Some(model_id) = $model_id {
            let query = model::table.filter(model::dsl::id.eq(model_id)).select((
                model::dsl::provider_id,
                model::dsl::deleted_at,
                model::dsl::source_selection_mode,
            ));
            let model_row =
                diesel_async::RunQueryDsl::first::<(i64, Option<i64>, String)>(query, &mut *$conn)
                    .await
                    .optional()
                    .map_err(|error| {
                        database_error("failed to validate request patch Model", error)
                    })?
                    .ok_or_else(|| {
                        PersistenceError::NotFound(Some(format!("model {model_id} not found")))
                    })?;
            if model_row.1.is_some() {
                return Err(PersistenceError::NotFound(Some(format!(
                    "model {model_id} is deleted"
                )))
                .into());
            }
            if model_row.0 != source_row.1 {
                return Err(PersistenceError::ParamInvalid(Some(format!(
                    "model {model_id} and Source {} must belong to the same Provider",
                    $source_id
                )))
                .into());
            }
            if model_row.2 == "EXPLICIT" {
                let query = model_source_binding::table
                    .filter(model_source_binding::dsl::model_id.eq(model_id))
                    .filter(model_source_binding::dsl::source_id.eq($source_id))
                    .select(model_source_binding::dsl::model_id);
                let bound = diesel_async::RunQueryDsl::first::<i64>(query, &mut *$conn)
                    .await
                    .optional()
                    .map_err(|error| {
                        database_error("failed to validate explicit model Source binding", error)
                    })?;
                if bound.is_none() {
                    return Err(PersistenceError::ParamInvalid(Some(format!(
                        "model {model_id} is not explicitly bound to Source {}",
                        $source_id
                    )))
                    .into());
                }
            } else if model_row.2 != "INHERIT_ALL" {
                return Err(PersistenceError::DatabaseFatal(Some(format!(
                    "model {model_id} has invalid source selection mode"
                )))
                .into());
            }
        }
        Ok::<(), PersistenceError>(())
    }};
}

macro_rules! load_variant_snapshot_async {
    ($conn:expr, $variant_id:expr, $include_deleted:expr) => {{
        let mut variant_query = request_patch_variant::table.into_boxed();
        variant_query = variant_query.filter(request_patch_variant::dsl::id.eq($variant_id));
        if !$include_deleted {
            variant_query = variant_query.filter(request_patch_variant::dsl::deleted_at.is_null());
        }
        let query = variant_query.select(RequestPatchVariantDb::as_select());
        let variant = diesel_async::RunQueryDsl::first::<RequestPatchVariantDb>(query, &mut *$conn)
            .await
            .map(RequestPatchVariantDb::from_db)
            .map_err(|error| match error {
                diesel::result::Error::NotFound => PersistenceError::NotFound(Some(format!(
                    "request patch Variant {} not found",
                    $variant_id
                ))),
                other => database_error("failed to load request patch Variant", other),
            })?;
        let query = request_patch_rule::table
            .filter(request_patch_rule::dsl::variant_id.eq($variant_id))
            .filter(request_patch_rule::dsl::deleted_at.is_null())
            .order((
                request_patch_rule::dsl::placement.asc(),
                request_patch_rule::dsl::target.asc(),
                request_patch_rule::dsl::created_at.asc(),
                request_patch_rule::dsl::id.asc(),
            ))
            .select(RequestPatchRuleDb::as_select());
        let rules = diesel_async::RunQueryDsl::load::<RequestPatchRuleDb>(query, &mut *$conn)
            .await
            .map_err(|error| database_error("failed to load request patch Rules", error))?
            .into_iter()
            .map(RequestPatchRuleDb::from_db)
            .collect::<Vec<_>>();
        Ok::<VariantSnapshot, PersistenceError>(VariantSnapshot { variant, rules })
    }};
}

macro_rules! load_existing_variants_async {
    ($conn:expr, $source_id:expr, $exclude_variant_id:expr) => {{
        let mut query = request_patch_variant::table
            .filter(request_patch_variant::dsl::source_id.eq($source_id))
            .filter(request_patch_variant::dsl::deleted_at.is_null())
            .into_boxed();
        if let Some(variant_id) = $exclude_variant_id {
            query = query.filter(request_patch_variant::dsl::id.ne(variant_id));
        }
        let query = query
            .select(request_patch_variant::dsl::id)
            .order(request_patch_variant::dsl::id.asc());
        let ids = diesel_async::RunQueryDsl::load::<i64>(query, &mut *$conn)
            .await
            .map_err(|error| {
                database_error("failed to load existing request patch Variants", error)
            })?;
        let mut snapshots = Vec::with_capacity(ids.len());
        for variant_id in ids {
            snapshots.push(load_variant_snapshot_async!($conn, variant_id, false)?);
        }
        Ok::<Vec<VariantSnapshot>, PersistenceError>(snapshots)
    }};
}

macro_rules! load_executable_model_ids_for_source_async {
    ($conn:expr, $provider_id:expr, $source_id:expr) => {{
        let query = model::table
            .filter(model::dsl::provider_id.eq($provider_id))
            .filter(model::dsl::deleted_at.is_null())
            .filter(model::dsl::is_enabled.eq(true))
            .select((model::dsl::id, model::dsl::source_selection_mode));
        let model_rows = diesel_async::RunQueryDsl::load::<(i64, String)>(query, &mut *$conn)
            .await
            .map_err(|error| {
                database_error(
                    "failed to load Models affected by request patch Source",
                    error,
                )
            })?;
        let query = model_source_binding::table
            .filter(model_source_binding::dsl::source_id.eq($source_id))
            .select(model_source_binding::dsl::model_id);
        let explicitly_bound_model_ids = diesel_async::RunQueryDsl::load::<i64>(query, &mut *$conn)
            .await
            .map_err(|error| {
                database_error("failed to load request patch Model Source bindings", error)
            })?;
        model_rows
            .into_iter()
            .filter_map(
                |(model_id, source_selection_mode)| match source_selection_mode.as_str() {
                    "INHERIT_ALL" => Some(Ok(model_id)),
                    "EXPLICIT" if explicitly_bound_model_ids.contains(&model_id) => {
                        Some(Ok(model_id))
                    }
                    "EXPLICIT" => None,
                    _ => Some(Err(PersistenceError::DatabaseFatal(Some(format!(
                        "model {model_id} has invalid source selection mode"
                    ))))),
                },
            )
            .collect::<DbResult<Vec<_>>>()
    }};
}

macro_rules! validate_source_post_state_async {
    ($conn:expr, $source_id:expr, $snapshots:expr, $force_enabled:expr) => {{
        let query = upstream_source::table
            .filter(upstream_source::dsl::id.eq($source_id))
            .filter(upstream_source::dsl::deleted_at.is_null())
            .select((
                upstream_source::dsl::provider_id,
                upstream_source::dsl::is_enabled,
            ));
        let source_row = diesel_async::RunQueryDsl::first::<(i64, bool)>(query, &mut *$conn)
            .await
            .optional()
            .map_err(|error| {
                database_error("failed to load request patch Source lifecycle state", error)
            })?
            .ok_or_else(|| {
                PersistenceError::NotFound(Some(format!(
                    "upstream source {} not found",
                    $source_id
                )))
            })?;
        if $force_enabled || source_row.1 {
            let model_ids =
                load_executable_model_ids_for_source_async!($conn, source_row.0, $source_id)?;
            validate_snapshot_combinations($snapshots, &model_ids)?;
        }
        Ok::<(), PersistenceError>(())
    }};
}

macro_rules! validate_model_suffix_inheritance_async {
    ($conn:expr, $input:expr, $suffix:expr, $normalized_rules:expr) => {{
        if $input.model_id.is_some()
            && $suffix.is_some()
            && $input.enabled
            && $normalized_rules.is_empty()
        {
            let query = request_patch_variant::table
                .filter(request_patch_variant::dsl::source_id.eq($input.source_id))
                .filter(request_patch_variant::dsl::model_id.is_null())
                .filter(request_patch_variant::dsl::suffix.eq($suffix.clone()))
                .filter(request_patch_variant::dsl::enabled.eq(true))
                .filter(request_patch_variant::dsl::deleted_at.is_null())
                .select(request_patch_variant::dsl::id);
            let source_variant_id = diesel_async::RunQueryDsl::first::<i64>(query, &mut *$conn)
                .await
                .optional()
                .map_err(|error| {
                    database_error("failed to validate inherited suffix Variant", error)
                })?;
            let Some(source_variant_id) = source_variant_id else {
                return Err(PersistenceError::ParamInvalid(Some(
                    "an enabled empty Model suffix Variant requires an enabled Source suffix with Rules"
                        .to_string(),
                ))
                .into());
            };
            let query = request_patch_rule::table
                .filter(request_patch_rule::dsl::variant_id.eq(source_variant_id))
                .filter(request_patch_rule::dsl::deleted_at.is_null())
                .select(request_patch_rule::dsl::id)
                .count();
            let rule_count = diesel_async::RunQueryDsl::get_result::<i64>(query, &mut *$conn)
                .await
                .map_err(|error| {
                    database_error("failed to count inherited suffix Rules", error)
                })?;
            if rule_count == 0 {
                return Err(PersistenceError::ParamInvalid(Some(
                    "an enabled empty Model suffix Variant requires an effective Source Rule"
                        .to_string(),
                ))
                .into());
            }
        }
        Ok::<(), PersistenceError>(())
    }};
}

fn variants_can_coexist(left: &RequestPatchVariant, right: &RequestPatchVariant) -> bool {
    if left.source_id != right.source_id {
        return false;
    }
    if left.model_id.is_some() && right.model_id.is_some() && left.model_id != right.model_id {
        return false;
    }
    match (&left.suffix, &right.suffix) {
        (Some(left), Some(right)) => left == right,
        _ => true,
    }
}

fn validate_cross_layer_conflicts(
    candidate: &RequestPatchVariant,
    candidate_rules: &[NormalizedRequestPatchRule],
    existing: &[VariantSnapshot],
) -> DbResult<()> {
    if let Some(conflict) = collect_cross_layer_conflicts(candidate, candidate_rules, existing)
        .into_iter()
        .next()
    {
        return Err(PersistenceError::ParamInvalid(Some(format!(
            "BODY target '{}' conflicts with existing Variant {} target '{}'",
            conflict.candidate_target, conflict.existing_variant_id, conflict.existing_target
        ))));
    }
    Ok(())
}

fn collect_cross_layer_conflicts(
    candidate: &RequestPatchVariant,
    candidate_rules: &[NormalizedRequestPatchRule],
    existing: &[VariantSnapshot],
) -> Vec<RequestPatchPreviewConflict> {
    if !candidate.enabled || candidate_rules.is_empty() {
        return Vec::new();
    }

    existing
        .iter()
        .filter(|snapshot| {
            snapshot.variant.id != candidate.id
                && snapshot.variant.enabled
                && variants_can_coexist(candidate, &snapshot.variant)
        })
        .flat_map(|snapshot| {
            candidate_rules.iter().flat_map(move |candidate_rule| {
                snapshot.rules.iter().filter_map(move |existing_rule| {
                    (candidate_rule.placement == RequestPatchPlacement::Body
                        && existing_rule.placement == RequestPatchPlacement::Body
                        && is_body_ancestor_or_descendant(
                            &candidate_rule.target,
                            &existing_rule.target,
                        ))
                    .then(|| RequestPatchPreviewConflict {
                        existing_variant_id: snapshot.variant.id,
                        existing_model_id: snapshot.variant.model_id,
                        existing_suffix: snapshot.variant.suffix.clone(),
                        placement: RequestPatchPlacement::Body,
                        candidate_target: candidate_rule.target.clone(),
                        existing_target: existing_rule.target.clone(),
                        reason: "BODY target has an ancestor/descendant conflict".to_string(),
                    })
                })
            })
        })
        .collect()
}

fn build_insert_rules(
    id_generator: &cyder_domain::id::IdGenerator,
    variant_id: i64,
    rules: &[NormalizedRequestPatchRule],
    now: i64,
) -> Vec<NewRequestPatchRule> {
    rules
        .iter()
        .map(|rule| NewRequestPatchRule {
            id: id_generator.generate_id(),
            variant_id,
            placement: rule.placement,
            target: rule.target.clone(),
            operation: rule.operation,
            value_json: rule.value_json.clone(),
            description: rule.description.clone(),
            created_at: now,
            updated_at: now,
        })
        .collect()
}

fn candidate_snapshot(
    candidate: &RequestPatchVariant,
    rules: &[NormalizedRequestPatchRule],
) -> VariantSnapshot {
    VariantSnapshot {
        variant: candidate.clone(),
        rules: rules
            .iter()
            .enumerate()
            .map(|(index, rule)| RequestPatchRule {
                id: -(index as i64) - 1,
                variant_id: candidate.id,
                placement: rule.placement,
                target: rule.target.clone(),
                operation: rule.operation,
                value_json: rule.value_json.clone(),
                description: rule.description.clone(),
                deleted_at: None,
                created_at: 0,
                updated_at: 0,
            })
            .collect(),
    }
}

fn validate_snapshot_combinations(
    snapshots: &[VariantSnapshot],
    model_ids: &[i64],
) -> DbResult<()> {
    let validate_for_model = |model_id: Option<i64>| {
        let aggregates = snapshots
            .iter()
            .filter(|snapshot| {
                snapshot.variant.model_id.is_none() || snapshot.variant.model_id == model_id
            })
            .map(|snapshot| RequestPatchVariantAggregate {
                variant: snapshot.variant.clone(),
                rules: snapshot.rules.clone(),
            })
            .collect::<Vec<_>>();
        validate_active_variant_aggregates(&aggregates)
    };

    validate_for_model(None)?;
    for model_id in model_ids {
        validate_for_model(Some(*model_id))?;
    }
    Ok(())
}

fn duplicate_variant_identity(
    candidate: &RequestPatchVariant,
    existing: &[VariantSnapshot],
) -> bool {
    existing.iter().any(|snapshot| {
        snapshot.variant.source_id == candidate.source_id
            && snapshot.variant.model_id == candidate.model_id
            && snapshot.variant.suffix == candidate.suffix
    })
}

mod mutation;
mod preview;
mod query;
mod reactivation;

pub struct RequestPatchVariantRepository;

fn validate_active_variant_aggregates(aggregates: &[RequestPatchVariantAggregate]) -> DbResult<()> {
    let snapshots = aggregates
        .iter()
        .map(|aggregate| VariantSnapshot {
            variant: aggregate.variant.clone(),
            rules: aggregate.rules.clone(),
        })
        .collect::<Vec<_>>();

    for snapshot in &snapshots {
        if !snapshot.variant.enabled {
            continue;
        }
        let normalized_rules = snapshot
            .rules
            .iter()
            .filter(|rule| rule.deleted_at.is_none())
            .map(|rule| NormalizedRequestPatchRule {
                placement: rule.placement,
                target: rule.target.clone(),
                operation: rule.operation,
                value_json: rule.value_json.clone(),
                description: rule.description.clone(),
            })
            .collect::<Vec<_>>();

        if normalized_rules.is_empty() {
            if let Some(suffix) = snapshot.variant.suffix.as_deref() {
                if snapshot.variant.model_id.is_some()
                    && snapshots.iter().any(|source_snapshot| {
                        source_snapshot.variant.model_id.is_none()
                            && source_snapshot.variant.suffix.as_deref() == Some(suffix)
                            && source_snapshot.variant.enabled
                            && !source_snapshot.rules.is_empty()
                    })
                {
                    continue;
                }
            }
            return Err(PersistenceError::ParamInvalid(Some(format!(
                "enabled request patch Variant {} has no effective Rules",
                snapshot.variant.id
            ))));
        }

        for (left_index, left) in normalized_rules.iter().enumerate() {
            for right in normalized_rules.iter().skip(left_index + 1) {
                if left.placement == RequestPatchPlacement::Body
                    && right.placement == RequestPatchPlacement::Body
                    && is_body_ancestor_or_descendant(&left.target, &right.target)
                {
                    return Err(PersistenceError::ParamInvalid(Some(format!(
                        "BODY targets '{}' and '{}' conflict in Variant {}",
                        left.target, right.target, snapshot.variant.id
                    ))));
                }
            }
        }

        let existing = snapshots
            .iter()
            .filter(|candidate| candidate.variant.id != snapshot.variant.id)
            .cloned()
            .collect::<Vec<_>>();
        validate_cross_layer_conflicts(&snapshot.variant, &normalized_rules, &existing)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
