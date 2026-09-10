use cyder_domain::logical_model::{
    LOGICAL_PUBLIC_NAME_IMPACT_CONTRACT_VERSION, LogicalPublicNameBindingState,
    LogicalPublicNameDiagnostic, LogicalPublicNameImpactError, LogicalPublicNameImpactFingerprint,
    LogicalPublicNameImpactFingerprintError, LogicalPublicNameImpactInput,
    LogicalPublicNameImpactOperation, LogicalPublicNameImpactPrecondition,
    LogicalPublicNameImpactRoot, LogicalPublicNameImpactV1, LogicalPublicNameLogicalState,
    LogicalPublicNamePatchVariantState, LogicalPublicNameRegistry, LogicalPublicNameSourceState,
    LogicalPublicNameState, LogicalPublicNameTargetState,
};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload},
};

pub(crate) type ProviderProjectionRow = (i64, i64, Option<i64>);
pub(crate) type LogicalProjectionRow = (i64, String, i64, i64, Option<i64>, i64);
pub(crate) type TargetProjectionRow = (i64, i64, String, Option<i64>, i64);
pub(crate) type SourceProjectionRow = (i64, i64, bool, Option<i64>, i64);
pub(crate) type BindingProjectionRow = (i64, i64, bool, i64);
pub(crate) type PatchVariantProjectionRow = (
    i64,
    i64,
    Option<i64>,
    Option<String>,
    bool,
    Option<i64>,
    i64,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogicalPublicNameDatabaseSnapshot {
    pub state: LogicalPublicNameState,
    pub registry: LogicalPublicNameRegistry,
    pub preconditions: Vec<LogicalPublicNameImpactPrecondition>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LogicalPublicNameConflictOwner {
    pub logical_model_id: i64,
    pub base_name: String,
}

impl LogicalPublicNameDatabaseSnapshot {
    pub fn build_impact(
        &self,
        operation: LogicalPublicNameImpactOperation,
        root: LogicalPublicNameImpactRoot,
        after: &Self,
    ) -> Result<LogicalPublicNameImpactV1, LogicalPublicNameRepositoryError> {
        LogicalPublicNameImpactV1::try_new(LogicalPublicNameImpactInput {
            operation,
            root,
            preconditions: self.preconditions.clone(),
            before: self.registry.clone(),
            after: after.registry.clone(),
        })
        .map_err(LogicalPublicNameRepositoryError::Impact)
    }
}

pub fn upsert_impact_precondition(
    snapshot: &mut LogicalPublicNameDatabaseSnapshot,
    candidate: LogicalPublicNameImpactPrecondition,
) {
    snapshot
        .preconditions
        .retain(|existing| !same_precondition_identity(existing, &candidate));
    snapshot.preconditions.push(candidate);
}

fn same_precondition_identity(
    left: &LogicalPublicNameImpactPrecondition,
    right: &LogicalPublicNameImpactPrecondition,
) -> bool {
    use LogicalPublicNameImpactPrecondition as State;
    match (left, right) {
        (State::LogicalModel { id: left, .. }, State::LogicalModel { id: right, .. })
        | (State::TargetModel { id: left, .. }, State::TargetModel { id: right, .. })
        | (State::Provider { id: left, .. }, State::Provider { id: right, .. })
        | (State::Source { id: left, .. }, State::Source { id: right, .. })
        | (State::PatchVariant { id: left, .. }, State::PatchVariant { id: right, .. }) => {
            left == right
        }
        (
            State::ModelSourceBinding {
                model_id: left_model,
                source_id: left_source,
                ..
            },
            State::ModelSourceBinding {
                model_id: right_model,
                source_id: right_source,
                ..
            },
        ) => left_model == right_model && left_source == right_source,
        _ => false,
    }
}

#[derive(Debug, Error)]
pub enum LogicalPublicNameRepositoryError {
    #[error("logical public-name database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error("logical public-name Registry transition was rejected: {source}")]
    RegistryTransition {
        #[source]
        source: LogicalPublicNameImpactError,
        diagnostics_before: Vec<LogicalPublicNameDiagnostic>,
        diagnostics_after: Vec<LogicalPublicNameDiagnostic>,
        families_after: Vec<cyder_domain::logical_model::LogicalPublicNameFamily>,
    },
    #[error("logical public-name impact projection failed: {0}")]
    Impact(#[source] LogicalPublicNameImpactError),
    #[error(transparent)]
    Fingerprint(#[from] LogicalPublicNameImpactFingerprintError),
    #[error("logical public-name state changed after Preview")]
    StateConflict {
        expected: LogicalPublicNameImpactFingerprint,
        actual: LogicalPublicNameImpactFingerprint,
        root: LogicalPublicNameImpactRoot,
    },
    #[error("logical public-name projected final state changed after Preview")]
    ProjectedStateConflict { root: LogicalPublicNameImpactRoot },
    #[error("logical public name '{public_name}' is already reserved")]
    NameConflict {
        public_name: String,
        owners: Vec<LogicalPublicNameConflictOwner>,
    },
    #[error("unsupported logical public-name impact contract version {actual}")]
    UnsupportedContractVersion { actual: u16 },
    #[error("logical public-name mutation root Logical Model {logical_model_id} was not found")]
    MutationRootNotFound { logical_model_id: i64 },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl From<diesel::result::Error> for LogicalPublicNameRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("transaction", source)
    }
}

fn db_error(
    operation: &'static str,
    source: diesel::result::Error,
) -> LogicalPublicNameRepositoryError {
    LogicalPublicNameRepositoryError::Database { operation, source }
}

pub fn validate_final_state(
    root: &LogicalPublicNameImpactRoot,
    before: &LogicalPublicNameDatabaseSnapshot,
    after: &LogicalPublicNameDatabaseSnapshot,
) -> Result<(), LogicalPublicNameRepositoryError> {
    cyder_domain::logical_model::validate_registry_transition(
        root,
        &before.registry.families,
        &after.registry.families,
        &before.registry.diagnostics,
        &after.registry.diagnostics,
    )
    .map_err(
        |source| LogicalPublicNameRepositoryError::RegistryTransition {
            source,
            diagnostics_before: before.registry.diagnostics.clone(),
            diagnostics_after: after.registry.diagnostics.clone(),
            families_after: after.registry.families.clone(),
        },
    )
}

pub fn verify_impact_fingerprint(
    expected: LogicalPublicNameImpactFingerprint,
    impact: &LogicalPublicNameImpactV1,
) -> Result<(), LogicalPublicNameRepositoryError> {
    let actual = impact.fingerprint()?;
    if expected == actual {
        Ok(())
    } else {
        Err(LogicalPublicNameRepositoryError::StateConflict {
            expected,
            actual,
            root: impact.root().clone(),
        })
    }
}

pub fn verify_impact_contract_version(actual: u16) -> Result<(), LogicalPublicNameRepositoryError> {
    if actual == LOGICAL_PUBLIC_NAME_IMPACT_CONTRACT_VERSION {
        Ok(())
    } else {
        Err(LogicalPublicNameRepositoryError::UnsupportedContractVersion { actual })
    }
}

pub fn ensure_public_name_available(
    snapshot: &LogicalPublicNameDatabaseSnapshot,
    public_name: &str,
    allowed_logical_model_id: Option<i64>,
) -> Result<(), LogicalPublicNameRepositoryError> {
    let mut owners = snapshot
        .registry
        .entries
        .iter()
        .filter(|entry| {
            entry.public_name == public_name
                && Some(entry.logical_model_id) != allowed_logical_model_id
        })
        .map(|entry| LogicalPublicNameConflictOwner {
            logical_model_id: entry.logical_model_id,
            base_name: entry.base_name.clone(),
        })
        .collect::<Vec<_>>();
    owners.sort_by(|left, right| {
        left.logical_model_id
            .cmp(&right.logical_model_id)
            .then_with(|| left.base_name.cmp(&right.base_name))
    });
    owners.dedup();
    if owners.is_empty() {
        Ok(())
    } else {
        Err(LogicalPublicNameRepositoryError::NameConflict {
            public_name: public_name.to_string(),
            owners,
        })
    }
}

pub fn build_logical_rename_impact(
    before: &LogicalPublicNameDatabaseSnapshot,
    logical_model_id: i64,
    name: String,
) -> Result<LogicalPublicNameImpactV1, LogicalPublicNameRepositoryError> {
    ensure_public_name_available(before, &name, Some(logical_model_id))?;
    let mut after = before.clone();
    let logical = after
        .state
        .logical_models
        .iter_mut()
        .find(|logical| logical.logical_model_id == logical_model_id && !logical.deleted)
        .ok_or(LogicalPublicNameRepositoryError::MutationRootNotFound { logical_model_id })?;
    logical.base_name = name;
    after.registry = LogicalPublicNameRegistry::build(&after.state);
    let root = logical_model_impact_root(before, &after, logical_model_id);
    before.build_impact(
        LogicalPublicNameImpactOperation::LogicalRename,
        root,
        &after,
    )
}

pub fn validate_projected_final_state(
    impact: &LogicalPublicNameImpactV1,
    after: &LogicalPublicNameDatabaseSnapshot,
) -> Result<(), LogicalPublicNameRepositoryError> {
    cyder_domain::logical_model::validate_registry_transition(
        impact.root(),
        impact.before_families(),
        &after.registry.families,
        impact.diagnostics_before(),
        &after.registry.diagnostics,
    )
    .map_err(
        |source| LogicalPublicNameRepositoryError::RegistryTransition {
            source,
            diagnostics_before: impact.diagnostics_before().to_vec(),
            diagnostics_after: after.registry.diagnostics.clone(),
            families_after: after.registry.families.clone(),
        },
    )?;
    if impact.after_families() != after.registry.families
        || impact.diagnostics_after() != after.registry.diagnostics
    {
        return Err(LogicalPublicNameRepositoryError::ProjectedStateConflict {
            root: impact.root().clone(),
        });
    }
    Ok(())
}

fn logical_model_impact_root(
    before: &LogicalPublicNameDatabaseSnapshot,
    after: &LogicalPublicNameDatabaseSnapshot,
    logical_model_id: i64,
) -> LogicalPublicNameImpactRoot {
    let mut source_ids = std::collections::BTreeSet::new();
    let mut variant_ids = std::collections::BTreeSet::new();
    for family in before
        .registry
        .families
        .iter()
        .chain(after.registry.families.iter())
        .filter(|family| family.logical_model_id == logical_model_id)
    {
        source_ids.extend(family.declared_source_ids.iter().copied());
        for provenance in family.entries.iter().flat_map(|entry| &entry.provenance) {
            source_ids.insert(provenance.source_id);
            variant_ids.insert(provenance.variant_id);
        }
    }
    LogicalPublicNameImpactRoot {
        kind: cyder_domain::logical_model::LogicalPublicNameImpactRootKind::LogicalModel,
        id: logical_model_id,
        affected_logical_model_ids: vec![logical_model_id],
        affected_source_ids: source_ids.into_iter().collect(),
        affected_variant_ids: variant_ids.into_iter().collect(),
    }
}

pub(crate) fn build_snapshot(
    providers: Vec<ProviderProjectionRow>,
    logical_models: Vec<LogicalProjectionRow>,
    target_models: Vec<TargetProjectionRow>,
    sources: Vec<SourceProjectionRow>,
    bindings: Vec<BindingProjectionRow>,
    patch_variants: Vec<PatchVariantProjectionRow>,
) -> LogicalPublicNameDatabaseSnapshot {
    let state = LogicalPublicNameState {
        logical_models: logical_models
            .iter()
            .map(
                |(logical_model_id, base_name, target_model_id, _, deleted_at, _)| {
                    LogicalPublicNameLogicalState {
                        logical_model_id: *logical_model_id,
                        base_name: base_name.clone(),
                        target_model_id: *target_model_id,
                        deleted: deleted_at.is_some(),
                    }
                },
            )
            .collect(),
        target_models: target_models
            .iter()
            .filter(|(_, _, _, deleted_at, _)| deleted_at.is_none())
            .map(|(model_id, provider_id, source_selection_mode, _, _)| {
                LogicalPublicNameTargetState {
                    model_id: *model_id,
                    provider_id: *provider_id,
                    source_selection_mode: source_selection_mode.clone(),
                }
            })
            .collect(),
        sources: sources
            .iter()
            .map(
                |(source_id, provider_id, enabled, deleted_at, _)| LogicalPublicNameSourceState {
                    source_id: *source_id,
                    provider_id: *provider_id,
                    enabled: *enabled,
                    deleted: deleted_at.is_some(),
                },
            )
            .collect(),
        bindings: bindings
            .iter()
            .map(
                |(model_id, source_id, _, _)| LogicalPublicNameBindingState {
                    model_id: *model_id,
                    source_id: *source_id,
                },
            )
            .collect(),
        patch_variants: patch_variants
            .iter()
            .filter(|(_, _, _, _, _, deleted_at, _)| deleted_at.is_none())
            .map(|(variant_id, source_id, model_id, suffix, enabled, _, _)| {
                LogicalPublicNamePatchVariantState {
                    variant_id: *variant_id,
                    source_id: *source_id,
                    model_id: *model_id,
                    suffix: suffix.clone(),
                    enabled: *enabled,
                }
            })
            .collect(),
    };

    let active_target_ids = logical_models
        .iter()
        .filter(|(_, _, _, _, deleted_at, _)| deleted_at.is_none())
        .map(|(_, _, target_model_id, _, _, _)| *target_model_id)
        .collect::<std::collections::BTreeSet<_>>();
    let relevant_provider_ids = target_models
        .iter()
        .filter(|(model_id, _, _, _, _)| active_target_ids.contains(model_id))
        .map(|(_, provider_id, _, _, _)| *provider_id)
        .collect::<std::collections::BTreeSet<_>>();
    let bound_source_ids = bindings
        .iter()
        .filter(|(model_id, _, _, _)| active_target_ids.contains(model_id))
        .map(|(_, source_id, _, _)| *source_id)
        .collect::<std::collections::BTreeSet<_>>();
    let relevant_source_ids = sources
        .iter()
        .filter(|(source_id, provider_id, _, _, _)| {
            relevant_provider_ids.contains(provider_id) || bound_source_ids.contains(source_id)
        })
        .map(|(source_id, _, _, _, _)| *source_id)
        .collect::<std::collections::BTreeSet<_>>();

    let mut preconditions = Vec::new();
    preconditions.extend(logical_models.iter().filter_map(
        |(id, name, target_model_id, revision, deleted_at, updated_at)| {
            deleted_at
                .is_none()
                .then(|| LogicalPublicNameImpactPrecondition::LogicalModel {
                    id: *id,
                    name: name.clone(),
                    target_model_id: *target_model_id,
                    revision: *revision,
                    updated_at: *updated_at,
                    deleted: false,
                })
        },
    ));
    preconditions.extend(target_models.iter().filter_map(
        |(id, provider_id, source_selection_mode, deleted_at, updated_at)| {
            active_target_ids.contains(id).then(|| {
                LogicalPublicNameImpactPrecondition::TargetModel {
                    id: *id,
                    provider_id: *provider_id,
                    source_selection_mode: source_selection_mode.clone(),
                    updated_at: *updated_at,
                    deleted: deleted_at.is_some(),
                }
            })
        },
    ));
    preconditions.extend(providers.iter().filter_map(|(id, updated_at, deleted_at)| {
        relevant_provider_ids
            .contains(id)
            .then(|| LogicalPublicNameImpactPrecondition::Provider {
                id: *id,
                updated_at: *updated_at,
                deleted: deleted_at.is_some(),
            })
    }));
    preconditions.extend(sources.iter().filter_map(
        |(id, provider_id, enabled, deleted_at, updated_at)| {
            relevant_source_ids
                .contains(id)
                .then(|| LogicalPublicNameImpactPrecondition::Source {
                    id: *id,
                    provider_id: *provider_id,
                    enabled: *enabled,
                    updated_at: *updated_at,
                    deleted: deleted_at.is_some(),
                })
        },
    ));
    preconditions.extend(bindings.iter().filter_map(
        |(model_id, source_id, is_default, updated_at)| {
            active_target_ids.contains(model_id).then(|| {
                LogicalPublicNameImpactPrecondition::ModelSourceBinding {
                    model_id: *model_id,
                    source_id: *source_id,
                    is_default: *is_default,
                    updated_at: *updated_at,
                }
            })
        },
    ));
    preconditions.extend(patch_variants.iter().filter_map(
        |(id, source_id, model_id, suffix, enabled, deleted_at, updated_at)| {
            (deleted_at.is_none()
                && relevant_source_ids.contains(source_id)
                && model_id.is_none_or(|model_id| active_target_ids.contains(&model_id)))
            .then(|| LogicalPublicNameImpactPrecondition::PatchVariant {
                id: *id,
                source_id: *source_id,
                model_id: *model_id,
                suffix: suffix.clone(),
                enabled: *enabled,
                updated_at: *updated_at,
                deleted: false,
            })
        },
    ));

    let registry = LogicalPublicNameRegistry::build(&state);
    LogicalPublicNameDatabaseSnapshot {
        state,
        registry,
        preconditions,
    }
}

#[allow(unused_macros)]
macro_rules! load_logical_public_name_snapshot_async {
    ($conn:expr, $load_rows:ident) => {{
        let providers = $load_rows!(
            provider::table.order(provider::dsl::id.asc()).select((
                provider::dsl::id,
                provider::dsl::updated_at,
                provider::dsl::deleted_at,
            )),
            $crate::logical_public_name::ProviderProjectionRow,
            "load public-name Providers"
        );
        let logical_models =
            $load_rows!(
                logical_model::table
                    .inner_join(logical_model_version::table.on(
                        logical_model_version::dsl::id.eq(logical_model::dsl::current_version_id),
                    ),)
                    .order(logical_model::dsl::id.asc())
                    .select((
                        logical_model::dsl::id,
                        logical_model::dsl::current_public_name,
                        logical_model_version::dsl::target_model_id,
                        logical_model::dsl::revision,
                        logical_model::dsl::deleted_at,
                        logical_model::dsl::updated_at,
                    )),
                $crate::logical_public_name::LogicalProjectionRow,
                "load public-name Logical Models"
            );
        let target_models = $load_rows!(
            model::table
                .inner_join(
                    model_version::table
                        .on(model_version::dsl::id.eq(model::dsl::current_version_id)),
                )
                .order(model::dsl::id.asc())
                .select((
                    model::dsl::id,
                    model::dsl::provider_id,
                    model_version::dsl::source_selection_mode,
                    model::dsl::deleted_at,
                    model::dsl::updated_at,
                )),
            $crate::logical_public_name::TargetProjectionRow,
            "load public-name target Models"
        );
        let sources = $load_rows!(
            upstream_source::table
                .inner_join(upstream_source_version::table.on(
                    upstream_source_version::dsl::id.eq(upstream_source::dsl::current_version_id),
                ),)
                .order(upstream_source::dsl::id.asc())
                .select((
                    upstream_source::dsl::id,
                    upstream_source::dsl::provider_id,
                    upstream_source_version::dsl::is_enabled,
                    upstream_source::dsl::deleted_at,
                    upstream_source::dsl::updated_at,
                )),
            $crate::logical_public_name::SourceProjectionRow,
            "load public-name Sources"
        );
        let bindings = $load_rows!(
            model_version_source_binding::table
                .inner_join(
                    model::table.on(model::dsl::current_version_id
                        .eq(model_version_source_binding::dsl::model_version_id),),
                )
                .order((
                    model::dsl::id.asc(),
                    model_version_source_binding::dsl::source_id.asc(),
                ))
                .select((
                    model::dsl::id,
                    model_version_source_binding::dsl::source_id,
                    model_version_source_binding::dsl::is_default,
                    model::dsl::updated_at,
                )),
            $crate::logical_public_name::BindingProjectionRow,
            "load public-name Model Source bindings"
        );
        let patch_variants = $load_rows!(
            request_patch_variant::table
                .inner_join(
                    request_patch_variant_version::table.on(request_patch_variant_version::dsl::id
                        .eq(request_patch_variant::dsl::current_version_id),),
                )
                .order(request_patch_variant::dsl::id.asc())
                .select((
                    request_patch_variant::dsl::id,
                    request_patch_variant::dsl::source_id,
                    request_patch_variant::dsl::model_id,
                    request_patch_variant::dsl::current_suffix,
                    request_patch_variant_version::dsl::is_enabled,
                    request_patch_variant::dsl::deleted_at,
                    request_patch_variant::dsl::updated_at,
                )),
            $crate::logical_public_name::PatchVariantProjectionRow,
            "load public-name Patch Variants"
        );
        $crate::logical_public_name::build_snapshot(
            providers,
            logical_models,
            target_models,
            sources,
            bindings,
            patch_variants,
        )
    }};
}

#[allow(unused_imports)]
pub(crate) use load_logical_public_name_snapshot_async;

macro_rules! logical_public_name_snapshot_transaction {
    ($connection:ident as $conn:ident, $block:block) => {{
        match $connection {
            crate::runtime::RuntimeConnection::Postgres($conn) => {
                use crate::_postgres_schema::*;
                use diesel::prelude::*;
                (&mut **$conn)
                    .build_transaction()
                    .repeatable_read()
                    .read_only()
                    .run(async move |$conn| $block)
                    .await
            }
            crate::runtime::RuntimeConnection::Sqlite($conn) => {
                use crate::_sqlite_schema::*;
                use diesel::prelude::*;
                use diesel_async::AsyncConnection;
                (&mut **$conn).transaction(async move |$conn| $block).await
            }
        }
    }};
}

#[allow(unused_macros)]
macro_rules! logical_public_name_transaction {
    (
        $connection:ident as $conn:ident,
        $load_snapshot:ident
        $(, $with_caller_models:ident)?,
        $block:block
    ) => {{
        match $connection {
            crate::runtime::RuntimeConnection::Postgres($conn) => {
                $(
                    #[allow(unused_imports)]
                    use self::_postgres_model::*;
                    let _ = stringify!($with_caller_models);
                )?
                use crate::_postgres_schema::*;
                use diesel::prelude::*;
                use diesel_async::AsyncConnection;
                $conn
                    .transaction(async move |$conn| {
                        macro_rules! logical_public_name_load_rows {
                            ($query:expr, $row:ty, $operation:expr) => {{
                                match diesel_async::RunQueryDsl::load::<$row>(
                                    $query.for_update(),
                                    &mut *$conn,
                                )
                                .await
                                {
                                    Ok(rows) => rows,
                                    Err(source) => return Err(db_error($operation, source)),
                                }
                            }};
                        }
                        macro_rules! $load_snapshot {
                            () => {{
                                $crate::logical_public_name::load_logical_public_name_snapshot_async!(
                                    &mut *$conn,
                                    logical_public_name_load_rows
                                )
                            }};
                        }
                        $block
                    })
                    .await
            }
            crate::runtime::RuntimeConnection::Sqlite($conn) => {
                $(
                    #[allow(unused_imports)]
                    use self::_sqlite_model::*;
                    let _ = stringify!($with_caller_models);
                )?
                use crate::_sqlite_schema::*;
                use diesel::prelude::*;
                use diesel_async::AsyncConnection;
                $conn
                    .transaction(async move |$conn| {
                        if let Err(source) = diesel_async::RunQueryDsl::execute(
                            diesel::update(provider::table.filter(provider::dsl::id.eq(i64::MIN)))
                                .set(provider::dsl::id.eq(i64::MIN)),
                            &mut *$conn,
                        )
                        .await
                        {
                            return Err(db_error(
                                "serialize SQLite public-name mutation",
                                source,
                            ));
                        }
                        macro_rules! logical_public_name_load_rows {
                            ($query:expr, $row:ty, $operation:expr) => {{
                                match diesel_async::RunQueryDsl::load::<$row>(
                                    $query,
                                    &mut *$conn,
                                )
                                .await
                                {
                                    Ok(rows) => rows,
                                    Err(source) => return Err(db_error($operation, source)),
                                }
                            }};
                        }
                        macro_rules! $load_snapshot {
                            () => {{
                                $crate::logical_public_name::load_logical_public_name_snapshot_async!(
                                    &mut *$conn,
                                    logical_public_name_load_rows
                                )
                            }};
                        }
                        $block
                    })
                    .await
            }
        }
    }};
}

#[allow(unused_imports)]
pub(crate) use logical_public_name_transaction;

pub struct LogicalPublicNameRepository;

impl LogicalPublicNameRepository {
    pub async fn snapshot(
        database: &DatabaseRuntime,
    ) -> Result<LogicalPublicNameDatabaseSnapshot, LogicalPublicNameRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    logical_public_name_snapshot_transaction!(connection as conn, {
                        macro_rules! logical_public_name_load_rows {
                            ($query:expr, $row:ty, $operation:expr) => {{
                                diesel_async::RunQueryDsl::load::<$row>($query, &mut *conn)
                                    .await
                                    .map_err(|source| db_error($operation, source))?
                            }};
                        }
                        Ok(load_logical_public_name_snapshot_async!(
                            &mut *conn,
                            logical_public_name_load_rows
                        ))
                    })
                })
            })
            .await
    }

    pub async fn report(
        database: &DatabaseRuntime,
    ) -> Result<LogicalPublicNameRegistry, LogicalPublicNameRepositoryError> {
        Self::snapshot(database)
            .await
            .map(|snapshot| snapshot.registry)
    }
}

#[cfg(test)]
mod tests;
