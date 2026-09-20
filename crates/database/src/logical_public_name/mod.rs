use crate::schema::db_enum::DbChannelType;
use cyder_domain::channel::ApiRequestContractId;
use cyder_domain::logical_model::{
    LOGICAL_PUBLIC_NAME_IMPACT_CONTRACT_VERSION, LogicalPublicNameDiagnostic,
    LogicalPublicNameImpactError, LogicalPublicNameImpactFingerprint,
    LogicalPublicNameImpactFingerprintError, LogicalPublicNameImpactInput,
    LogicalPublicNameImpactOperation, LogicalPublicNameImpactPrecondition,
    LogicalPublicNameImpactRoot, LogicalPublicNameImpactV2, LogicalPublicNameLogicalState,
    LogicalPublicNamePatchVariantState, LogicalPublicNameProviderState, LogicalPublicNameRegistry,
    LogicalPublicNameState, LogicalPublicNameTargetState,
};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload},
};

pub(crate) type ProviderProjectionRow = (i64, i64, DbChannelType, i64, i64, Option<i64>);
pub(crate) type LogicalProjectionRow = (i64, String, i64, i64, Option<i64>, i64);
pub(crate) type TargetProjectionRow = (i64, i64, i64, i64, Option<i64>, i64);
pub(crate) type PatchVariantProjectionRow = (
    i64,
    i64,
    i64,
    String,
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
    ) -> Result<LogicalPublicNameImpactV2, LogicalPublicNameRepositoryError> {
        LogicalPublicNameImpactV2::try_new(LogicalPublicNameImpactInput {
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
        | (State::PatchVariant { id: left, .. }, State::PatchVariant { id: right, .. }) => {
            left == right
        }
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
    impact: &LogicalPublicNameImpactV2,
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
) -> Result<LogicalPublicNameImpactV2, LogicalPublicNameRepositoryError> {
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
    impact: &LogicalPublicNameImpactV2,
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
    let mut provider_ids = std::collections::BTreeSet::new();
    let mut variant_ids = std::collections::BTreeSet::new();
    for family in before
        .registry
        .families
        .iter()
        .chain(after.registry.families.iter())
        .filter(|family| family.logical_model_id == logical_model_id)
    {
        provider_ids.extend(family.provider_id);
        for provenance in family.entries.iter().flat_map(|entry| &entry.provenance) {
            provider_ids.insert(provenance.provider_id);
            variant_ids.insert(provenance.variant_id);
        }
    }
    LogicalPublicNameImpactRoot {
        kind: cyder_domain::logical_model::LogicalPublicNameImpactRootKind::LogicalModel,
        id: logical_model_id,
        affected_logical_model_ids: vec![logical_model_id],
        affected_provider_ids: provider_ids.into_iter().collect(),
        affected_variant_ids: variant_ids.into_iter().collect(),
    }
}

fn decode_contract(value: &str) -> Result<ApiRequestContractId, LogicalPublicNameRepositoryError> {
    match value {
        "CHAT_COMPLETIONS" => Ok(ApiRequestContractId::ChatCompletions),
        "RESPONSES" => Ok(ApiRequestContractId::Responses),
        "IMAGES_GENERATIONS" => Ok(ApiRequestContractId::ImagesGenerations),
        "IMAGES_EDITS" => Ok(ApiRequestContractId::ImagesEdits),
        "ANTHROPIC_MESSAGES" => Ok(ApiRequestContractId::AnthropicMessages),
        "GEMINI_GENERATE_CONTENT" => Ok(ApiRequestContractId::GeminiGenerateContent),
        "SILICONFLOW_IMAGES" => Ok(ApiRequestContractId::SiliconflowImages),
        _ => Err(PersistenceError::DatabaseFatal(Some(
            "invalid persisted Patch request contract".into(),
        ))
        .into()),
    }
}

pub(crate) fn build_snapshot(
    providers: Vec<ProviderProjectionRow>,
    logical_models: Vec<LogicalProjectionRow>,
    target_models: Vec<TargetProjectionRow>,
    patch_variants: Vec<PatchVariantProjectionRow>,
) -> Result<LogicalPublicNameDatabaseSnapshot, LogicalPublicNameRepositoryError> {
    let state = LogicalPublicNameState {
        logical_models: logical_models
            .iter()
            .map(
                |(id, name, target, _, deleted, _)| LogicalPublicNameLogicalState {
                    logical_model_id: *id,
                    base_name: name.clone(),
                    target_model_id: *target,
                    deleted: deleted.is_some(),
                },
            )
            .collect(),
        target_models: target_models
            .iter()
            .filter(|(_, _, _, _, deleted, _)| deleted.is_none())
            .map(
                |(id, provider_id, _, _, _, _)| LogicalPublicNameTargetState {
                    model_id: *id,
                    provider_id: *provider_id,
                },
            )
            .collect(),
        providers: providers
            .iter()
            .map(|(id, _, _, _, _, deleted)| LogicalPublicNameProviderState {
                provider_id: *id,
                deleted: deleted.is_some(),
            })
            .collect(),
        patch_variants: patch_variants
            .iter()
            .filter(|(_, _, _, _, _, _, _, _, deleted, _)| deleted.is_none())
            .map(
                |(id, _, provider_id, contract, _, model_id, suffix, enabled, _, _)| {
                    Ok(LogicalPublicNamePatchVariantState {
                        variant_id: *id,
                        provider_id: *provider_id,
                        request_contract: decode_contract(contract)?,
                        model_id: *model_id,
                        suffix: suffix.clone(),
                        enabled: *enabled,
                    })
                },
            )
            .collect::<Result<Vec<_>, LogicalPublicNameRepositoryError>>()?,
    };
    // Single-admin conservative configuration fence: retain every owned root,
    // including deleted roots and Providers without current Logical families.
    // A type switch or newly relevant scope must invalidate an old Preview.
    let mut preconditions = Vec::new();
    preconditions.extend(logical_models.iter().map(
        |(id, name, target, revision, deleted, updated)| {
            LogicalPublicNameImpactPrecondition::LogicalModel {
                id: *id,
                name: name.clone(),
                target_model_id: *target,
                revision: *revision,
                updated_at: *updated,
                deleted: deleted.is_some(),
            }
        },
    ));
    preconditions.extend(target_models.iter().map(
        |(id, provider_id, version, revision, deleted, updated)| {
            LogicalPublicNameImpactPrecondition::TargetModel {
                id: *id,
                provider_id: *provider_id,
                current_version_id: *version,
                revision: *revision,
                updated_at: *updated,
                deleted: deleted.is_some(),
            }
        },
    ));
    preconditions.extend(providers.iter().map(
        |(id, version, channel, revision, updated, deleted)| {
            LogicalPublicNameImpactPrecondition::Provider {
                id: *id,
                current_version_id: *version,
                channel_type: channel.clone().into(),
                revision: *revision,
                updated_at: *updated,
                deleted: deleted.is_some(),
            }
        },
    ));
    preconditions.extend(
        patch_variants
            .iter()
            .map(
                |(
                    id,
                    version,
                    provider_id,
                    contract,
                    revision,
                    model_id,
                    suffix,
                    enabled,
                    deleted,
                    updated,
                )| {
                    Ok(LogicalPublicNameImpactPrecondition::PatchVariant {
                        id: *id,
                        current_version_id: *version,
                        provider_id: *provider_id,
                        request_contract: decode_contract(contract)?,
                        revision: *revision,
                        model_id: *model_id,
                        suffix: suffix.clone(),
                        enabled: *enabled,
                        updated_at: *updated,
                        deleted: deleted.is_some(),
                    })
                },
            )
            .collect::<Result<Vec<_>, LogicalPublicNameRepositoryError>>()?,
    );
    let registry = LogicalPublicNameRegistry::build(&state);
    Ok(LogicalPublicNameDatabaseSnapshot {
        state,
        registry,
        preconditions,
    })
}

#[allow(unused_macros)]
macro_rules! load_logical_public_name_snapshot_async {
    ($conn:expr, $load_rows:ident) => {{
        let providers = $load_rows!(
            provider::table
                .inner_join(
                    provider_version::table
                        .on(provider_version::dsl::id.eq(provider::dsl::current_version_id))
                )
                .order(provider::dsl::id.asc())
                .select((
                    provider::dsl::id,
                    provider::dsl::current_version_id,
                    provider_version::dsl::channel_type,
                    provider::dsl::revision,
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
                        logical_model_version::dsl::id.eq(logical_model::dsl::current_version_id)
                    ))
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
            model::table.order(model::dsl::id.asc()).select((
                model::dsl::id,
                model::dsl::provider_id,
                model::dsl::current_version_id,
                model::dsl::revision,
                model::dsl::deleted_at,
                model::dsl::updated_at,
            )),
            $crate::logical_public_name::TargetProjectionRow,
            "load public-name target Models"
        );
        let patch_variants = $load_rows!(
            request_patch_variant::table
                .inner_join(
                    request_patch_variant_version::table.on(request_patch_variant_version::dsl::id
                        .eq(request_patch_variant::dsl::current_version_id))
                )
                .order(request_patch_variant::dsl::id.asc())
                .select((
                    request_patch_variant::dsl::id,
                    request_patch_variant::dsl::current_version_id,
                    request_patch_variant::dsl::provider_id,
                    request_patch_variant::dsl::request_contract,
                    request_patch_variant::dsl::revision,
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
            patch_variants,
        )?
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
                        // Lock root rows before joined projections. A joined FOR UPDATE
                        // can drop a row after waiting on a concurrent current-version
                        // switch: its immutable version side came from the old statement
                        // snapshot. Subsequent plain SELECTs see the locked current state.
                        for query in [
                            diesel::sql_query("SELECT id FROM provider ORDER BY id FOR UPDATE"),
                            diesel::sql_query("SELECT id FROM logical_model ORDER BY id FOR UPDATE"),
                            diesel::sql_query("SELECT id FROM model ORDER BY id FOR UPDATE"),
                            diesel::sql_query("SELECT id FROM request_patch_variant ORDER BY id FOR UPDATE"),
                        ] {
                            #[derive(diesel::QueryableByName)]
                            struct LockedRoot {
                                #[diesel(sql_type = diesel::sql_types::BigInt)]
                                #[diesel(column_name = id)]
                                _id: i64,
                            }
                            if let Err(source) = diesel_async::RunQueryDsl::load::<LockedRoot>(query,&mut *$conn).await {
                                return Err(db_error("lock public-name configuration roots", source));
                            }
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
