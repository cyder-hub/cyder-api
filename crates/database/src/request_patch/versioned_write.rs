use cyder_domain::channel::ApiRequestContractId;
use thiserror::Error;

use crate::error::PersistenceError;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use cyder_domain::request_patch::{
    RequestPatchScopeState, RequestPatchVariantRoot, RequestPatchVersionMutationPlan,
    VersionedRequestPatchVariant,
};

pub(crate) mod _postgres_model {}
pub(crate) mod _sqlite_model {}

#[derive(Debug, Error)]
pub enum RequestPatchVersionedWriteError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("Request Patch revision changed before commit")]
    RevisionConflict,
    #[error("Request Patch current Provider/request-contract/Model scope is invalid")]
    InvalidScope,
    #[error("Request Patch aggregate is invalid")]
    InvalidAggregate,
    #[error("Request Patch revision overflow")]
    Overflow,
}

impl From<diesel::result::Error> for RequestPatchVersionedWriteError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(PersistenceError::from(error))
    }
}

pub(super) fn contract_storage_name(
    contract: ApiRequestContractId,
) -> Result<&'static str, RequestPatchVersionedWriteError> {
    match contract {
        ApiRequestContractId::ChatCompletions => Ok("CHAT_COMPLETIONS"),
        ApiRequestContractId::Responses => Ok("RESPONSES"),
        ApiRequestContractId::ImagesGenerations => Ok("IMAGES_GENERATIONS"),
        ApiRequestContractId::ImagesEdits => Ok("IMAGES_EDITS"),
        ApiRequestContractId::AnthropicMessages => Ok("ANTHROPIC_MESSAGES"),
        ApiRequestContractId::GeminiGenerateContent => Ok("GEMINI_GENERATE_CONTENT"),
        ApiRequestContractId::SiliconflowImages => Ok("SILICONFLOW_IMAGES"),
        _ => Err(RequestPatchVersionedWriteError::InvalidScope),
    }
}

macro_rules! validate_scope {
    ($conn:ident, $root:expr) => {{
        $crate::request_patch::versioned_write::contract_storage_name($root.request_contract)?;
        let provider_id = diesel_async::RunQueryDsl::first::<i64>(
            provider::table
                .filter(provider::dsl::id.eq($root.provider_id))
                .filter(provider::dsl::deleted_at.is_null())
                .select(provider::dsl::id),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(PersistenceError::from)?
        .ok_or(RequestPatchVersionedWriteError::InvalidScope)?;
        let model_provider_id = if let Some(model_id) = $root.model_id {
            Some(
                diesel_async::RunQueryDsl::first::<i64>(
                    model::table
                        .filter(model::dsl::id.eq(model_id))
                        .filter(model::dsl::deleted_at.is_null())
                        .select(model::dsl::provider_id),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(PersistenceError::from)?
                .ok_or(RequestPatchVersionedWriteError::InvalidScope)?,
            )
        } else {
            None
        };
        RequestPatchScopeState {
            provider_id,
            model_provider_id,
        }
    }};
}

macro_rules! insert_version {
    ($conn:ident, $version:expr) => {{
        diesel_async::RunQueryDsl::execute(
            diesel::insert_into(request_patch_variant_version::table).values((
                request_patch_variant_version::dsl::id.eq($version.id),
                request_patch_variant_version::dsl::variant_id.eq($version.variant_id),
                request_patch_variant_version::dsl::version_no.eq($version.version_no),
                request_patch_variant_version::dsl::suffix.eq(&$version.suffix),
                request_patch_variant_version::dsl::is_enabled.eq($version.is_enabled),
                request_patch_variant_version::dsl::expose_in_models.eq($version.expose_in_models),
                request_patch_variant_version::dsl::rules_schema_version
                    .eq(i16::try_from($version.rules_schema_version)
                        .map_err(|_| RequestPatchVersionedWriteError::InvalidAggregate)?),
                request_patch_variant_version::dsl::rules_payload.eq(&$version.rules_payload),
                request_patch_variant_version::dsl::payload_hash
                    .eq($version.payload_hash.as_bytes().as_slice()),
                request_patch_variant_version::dsl::created_at.eq($version.created_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)
    }};
}

macro_rules! create_patch_on_connection {
    ($conn:ident, $aggregate:expr) => {{
        let aggregate = $aggregate;

        let scope = $crate::request_patch::versioned_write::validate_scope!($conn, &aggregate.root);
        aggregate
            .validate(scope)
            .map_err(|_| RequestPatchVersionedWriteError::InvalidAggregate)?;
        let root = &aggregate.root;
        diesel_async::RunQueryDsl::execute(
            diesel::insert_into(request_patch_variant::table).values((
                request_patch_variant::dsl::id.eq(root.id),
                request_patch_variant::dsl::provider_id.eq(root.provider_id),
                request_patch_variant::dsl::request_contract.eq(
                    $crate::request_patch::versioned_write::contract_storage_name(
                        root.request_contract,
                    )?,
                ),
                request_patch_variant::dsl::model_id.eq(root.model_id),
                request_patch_variant::dsl::current_version_id.eq(root.current_version_id),
                request_patch_variant::dsl::current_suffix.eq(&root.current_suffix),
                request_patch_variant::dsl::revision.eq(root.revision),
                request_patch_variant::dsl::deleted_at.eq(root.deleted_at),
                request_patch_variant::dsl::created_at.eq(root.created_at),
                request_patch_variant::dsl::updated_at.eq(root.updated_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        $crate::request_patch::versioned_write::insert_version!($conn, &aggregate.current)?;
    }};
}
macro_rules! append_patch_on_connection {
    ($conn:ident, $root:expr, $plan:expr, $now:expr) => {{
        let root = $root;
        let plan = $plan;
        let expected_plan = plan.clone();
        let now = $now;
        if let cyder_domain::request_patch::RequestPatchVersionMutationPlan::AppendVersion {
            expected_revision,
            new_revision,
            version,
        } = plan
        {
            let version_id = version.id;

            let scope = $crate::request_patch::versioned_write::validate_scope!($conn, &root);
            let persisted = diesel_async::RunQueryDsl::first::<
                $crate::request_patch::versioned_repository::CurrentPatchRow,
            >(
                request_patch_variant::table
                    .inner_join(
                        request_patch_variant_version::table
                            .on(request_patch_variant_version::dsl::id
                                .eq(request_patch_variant::dsl::current_version_id)),
                    )
                    .left_join(
                        model::table.on(model::dsl::id
                            .nullable()
                            .eq(request_patch_variant::dsl::model_id)),
                    )
                    .filter(request_patch_variant::dsl::id.eq(root.id))
                    .filter(request_patch_variant::dsl::revision.eq(expected_revision))
                    .filter(request_patch_variant::dsl::deleted_at.is_null())
                    .select(
                        $crate::request_patch::versioned_repository::current_patch_projection!(),
                    ),
                &mut *$conn,
            )
            .await
            .optional()
            .map_err(PersistenceError::from)?
            .ok_or(RequestPatchVersionedWriteError::RevisionConflict)?
            .decode()
            .map_err(|_| RequestPatchVersionedWriteError::InvalidAggregate)?;
            if persisted.root != root {
                return Err(RequestPatchVersionedWriteError::RevisionConflict.into());
            }
            persisted
                .validate_mutation_plan(&expected_plan, now, scope)
                .map_err(|_| RequestPatchVersionedWriteError::InvalidAggregate)?;
            let affected = diesel_async::RunQueryDsl::execute(
                diesel::update(
                    request_patch_variant::table
                        .filter(request_patch_variant::dsl::id.eq(root.id))
                        .filter(request_patch_variant::dsl::provider_id.eq(root.provider_id))
                        .filter(request_patch_variant::dsl::request_contract.eq(
                            $crate::request_patch::versioned_write::contract_storage_name(
                                root.request_contract,
                            )?,
                        ))
                        .filter(
                            request_patch_variant::dsl::current_version_id
                                .eq(root.current_version_id),
                        )
                        .filter(request_patch_variant::dsl::revision.eq(expected_revision))
                        .filter(request_patch_variant::dsl::deleted_at.is_null()),
                )
                .set((
                    request_patch_variant::dsl::current_version_id.eq(version.id),
                    request_patch_variant::dsl::current_suffix.eq(&version.suffix),
                    request_patch_variant::dsl::revision.eq(new_revision),
                    request_patch_variant::dsl::updated_at.eq(now),
                )),
                &mut *$conn,
            )
            .await
            .map_err(PersistenceError::from)?;
            if affected != 1 {
                return Err(RequestPatchVersionedWriteError::RevisionConflict.into());
            }
            // Claim root CAS before version uniqueness; the owned FK is deferred.
            // Any INSERT failure rolls the root and pointer back with this transaction.
            $crate::request_patch::versioned_write::insert_version!($conn, &version)?;
            Some(version_id)
        } else {
            None
        }
    }};
}
macro_rules! delete_patch_on_connection {
    ($conn:ident, $id:expr, $revision:expr, $now:expr) => {{
        let variant_id = $id;
        let expected_revision = $revision;
        let now = $now;
        let new_revision = expected_revision
            .checked_add(1)
            .ok_or(RequestPatchVersionedWriteError::Overflow)?;
        let affected = diesel_async::RunQueryDsl::execute(
            diesel::update(
                request_patch_variant::table
                    .filter(request_patch_variant::dsl::id.eq(variant_id))
                    .filter(request_patch_variant::dsl::revision.eq(expected_revision))
                    .filter(request_patch_variant::dsl::deleted_at.is_null()),
            )
            .set((
                request_patch_variant::dsl::revision.eq(new_revision),
                request_patch_variant::dsl::deleted_at.eq(Some(now)),
                request_patch_variant::dsl::updated_at.eq(now),
            )),
            &mut *$conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        if affected != 1 {
            return Err(RequestPatchVersionedWriteError::RevisionConflict.into());
        }
    }};
}
pub(super) use {
    append_patch_on_connection, create_patch_on_connection, delete_patch_on_connection,
    insert_version, validate_scope,
};

pub struct RequestPatchVersionedWriter;
impl RequestPatchVersionedWriter {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn create(
        database: &DatabaseRuntime,
        aggregate: VersionedRequestPatchVariant,
    ) -> Result<(), RequestPatchVersionedWriteError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            create_patch_on_connection!(conn, aggregate);
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn commit_version(
        database: &DatabaseRuntime,
        root: RequestPatchVariantRoot,
        plan: RequestPatchVersionMutationPlan,
        now: i64,
    ) -> Result<Option<i64>, RequestPatchVersionedWriteError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            Ok(append_patch_on_connection!(conn, root, plan, now))
                        })
                        .await
                    })
                })
            })
            .await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn soft_delete(
        database: &DatabaseRuntime,
        variant_id: i64,
        expected_revision: i64,
        now: i64,
    ) -> Result<(), RequestPatchVersionedWriteError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            delete_patch_on_connection!(conn, variant_id, expected_revision, now);
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await
    }
}
#[cfg(test)]
mod tests;
