use cyder_domain::channel::ApiRequestContractId;
use cyder_domain::logical_model::{
    LogicalPublicNameDiagnostic, LogicalPublicNameLogicalState, LogicalPublicNamePatchVariantState,
    LogicalPublicNameProviderState, LogicalPublicNameRegistry, LogicalPublicNameState,
    LogicalPublicNameTargetState, RegistryMutationScope, RegistryTransitionError,
};
use thiserror::Error;

use crate::{
    error::PersistenceError,
    runtime::{DatabaseRuntime, DatabaseWorkload},
};

pub(crate) type ProviderProjectionRow = (i64, Option<i64>);
pub(crate) type LogicalProjectionRow = (i64, String, i64, Option<i64>);
pub(crate) type TargetProjectionRow = (i64, i64, Option<i64>);
pub(crate) type PatchVariantProjectionRow = (
    i64,
    i64,
    String,
    Option<i64>,
    Option<String>,
    bool,
    Option<i64>,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogicalPublicNameDatabaseSnapshot {
    pub state: LogicalPublicNameState,
    pub registry: LogicalPublicNameRegistry,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LogicalPublicNameConflictOwner {
    pub logical_model_id: i64,
    pub base_name: String,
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
        source: RegistryTransitionError,
        diagnostics_before: Vec<LogicalPublicNameDiagnostic>,
        diagnostics_after: Vec<LogicalPublicNameDiagnostic>,
        families_after: Vec<cyder_domain::logical_model::LogicalPublicNameFamily>,
    },
    #[error("logical public-name projected Registry differs from committed state")]
    ProjectedStateMismatch,
    #[error("logical public name '{public_name}' is already reserved")]
    NameConflict {
        public_name: String,
        owners: Vec<LogicalPublicNameConflictOwner>,
    },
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
    scope: &RegistryMutationScope,
    before: &LogicalPublicNameDatabaseSnapshot,
    after: &LogicalPublicNameDatabaseSnapshot,
) -> Result<(), LogicalPublicNameRepositoryError> {
    cyder_domain::logical_model::validate_registry_transition(
        scope,
        &before.registry,
        &after.registry,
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

pub fn validate_projected_final_state(
    scope: &RegistryMutationScope,
    before: &LogicalPublicNameDatabaseSnapshot,
    projected: &LogicalPublicNameRegistry,
    after: &LogicalPublicNameDatabaseSnapshot,
) -> Result<(), LogicalPublicNameRepositoryError> {
    validate_final_state(scope, before, after)?;
    if projected != &after.registry {
        return Err(LogicalPublicNameRepositoryError::ProjectedStateMismatch);
    }
    Ok(())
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

fn decode_contract(value: &str) -> Result<ApiRequestContractId, LogicalPublicNameRepositoryError> {
    match value {
        "CHAT_COMPLETIONS" => Ok(ApiRequestContractId::ChatCompletions),
        "RESPONSES" => Ok(ApiRequestContractId::Responses),
        "IMAGES_GENERATIONS" => Ok(ApiRequestContractId::ImagesGenerations),
        "IMAGES_EDITS" => Ok(ApiRequestContractId::ImagesEdits),
        "ANTHROPIC_MESSAGES" => Ok(ApiRequestContractId::AnthropicMessages),
        "GEMINI_GENERATE_CONTENT" => Ok(ApiRequestContractId::GeminiGenerateContent),
        "SILICONFLOW_IMAGES" => Ok(ApiRequestContractId::SiliconflowImages),
        "OPENROUTER_IMAGES" => Ok(ApiRequestContractId::OpenrouterImages),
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
            .into_iter()
            .map(
                |(id, name, target, deleted)| LogicalPublicNameLogicalState {
                    logical_model_id: id,
                    base_name: name,
                    target_model_id: target,
                    deleted: deleted.is_some(),
                },
            )
            .collect(),
        target_models: target_models
            .into_iter()
            .filter(|(_, _, deleted)| deleted.is_none())
            .map(|(id, provider_id, _)| LogicalPublicNameTargetState {
                model_id: id,
                provider_id,
            })
            .collect(),
        providers: providers
            .into_iter()
            .map(|(id, deleted)| LogicalPublicNameProviderState {
                provider_id: id,
                deleted: deleted.is_some(),
            })
            .collect(),
        patch_variants: patch_variants
            .into_iter()
            .filter(|(_, _, _, _, _, _, deleted)| deleted.is_none())
            .map(
                |(id, provider_id, contract, model_id, suffix, enabled, _)| {
                    Ok(LogicalPublicNamePatchVariantState {
                        variant_id: id,
                        provider_id,
                        request_contract: decode_contract(&contract)?,
                        model_id,
                        suffix,
                        enabled,
                    })
                },
            )
            .collect::<Result<Vec<_>, LogicalPublicNameRepositoryError>>()?,
    };
    let registry = LogicalPublicNameRegistry::build(&state);
    Ok(LogicalPublicNameDatabaseSnapshot { state, registry })
}

#[allow(unused_macros)]
macro_rules! load_logical_public_name_snapshot_async {
    ($conn:expr, $load_rows:ident $(, $after_providers:expr)?) => {{
        let providers = $load_rows!(
            provider::table
                .order(provider::dsl::id.asc())
                .select((provider::dsl::id, provider::dsl::deleted_at,)),
            $crate::logical_public_name::ProviderProjectionRow,
            "load public-name Providers"
        );
        $( $after_providers.await; )?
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
                        logical_model::dsl::deleted_at,
                    )),
                $crate::logical_public_name::LogicalProjectionRow,
                "load public-name Logical Models"
            );
        let target_models = $load_rows!(
            model::table.order(model::dsl::id.asc()).select((
                model::dsl::id,
                model::dsl::provider_id,
                model::dsl::deleted_at,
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
                    request_patch_variant::dsl::provider_id,
                    request_patch_variant::dsl::request_contract,
                    request_patch_variant::dsl::model_id,
                    request_patch_variant::dsl::current_suffix,
                    request_patch_variant_version::dsl::is_enabled,
                    request_patch_variant::dsl::deleted_at,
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
        $load_snapshot:ident,
        $block:block
    ) => {{
        match $connection {
            crate::runtime::RuntimeConnection::Postgres($conn) => {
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
                use crate::_sqlite_schema::*;
                use diesel::prelude::*;
                        $conn
                    .immediate_transaction(async move |$conn| {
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

#[derive(Default)]
struct ReadHook {
    #[cfg(any(test, feature = "test-support"))]
    barrier: Option<RegistryReadBarrier>,
}
impl ReadHook {
    async fn after_first_read(&self) {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(barrier) = &self.barrier {
            barrier.entered.notify_one();
            barrier.release.notified().await;
        }
    }
}
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Default)]
pub struct RegistryReadBarrier {
    entered: std::sync::Arc<tokio::sync::Notify>,
    release: std::sync::Arc<tokio::sync::Notify>,
}
#[cfg(any(test, feature = "test-support"))]
impl RegistryReadBarrier {
    pub async fn entered(&self) {
        self.entered.notified().await;
    }
    pub fn release(&self) {
        self.release.notify_one();
    }
}

impl LogicalPublicNameRepository {
    pub async fn snapshot(
        database: &DatabaseRuntime,
    ) -> Result<LogicalPublicNameDatabaseSnapshot, LogicalPublicNameRepositoryError> {
        Self::snapshot_inner(database, ReadHook::default()).await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn snapshot_with_barrier_for_test(
        database: &DatabaseRuntime,
        barrier: RegistryReadBarrier,
    ) -> Result<LogicalPublicNameDatabaseSnapshot, LogicalPublicNameRepositoryError> {
        Self::snapshot_inner(
            database,
            ReadHook {
                barrier: Some(barrier),
            },
        )
        .await
    }
    async fn snapshot_inner(
        database: &DatabaseRuntime,
        hook: ReadHook,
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
                            logical_public_name_load_rows,
                            hook.after_first_read()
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
