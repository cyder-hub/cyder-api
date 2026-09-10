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
    #[error("Request Patch current Source/Model scope is invalid")]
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

macro_rules! validate_scope {
    ($conn:ident, $root:expr) => {{
        let source_provider_id = diesel_async::RunQueryDsl::first::<i64>(
            upstream_source::table
                .filter(upstream_source::dsl::id.eq($root.source_id))
                .filter(upstream_source::dsl::deleted_at.is_null())
                .select(upstream_source::dsl::provider_id),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(PersistenceError::from)?
        .ok_or(RequestPatchVersionedWriteError::InvalidScope)?;
        let scope = if let Some(model_id) = $root.model_id {
            let (model_provider_id, current_version_id, source_selection_mode) =
                diesel_async::RunQueryDsl::first::<(i64, i64, String)>(
                    model::table
                        .inner_join(
                            model_version::table
                                .on(model_version::dsl::id.eq(model::dsl::current_version_id)),
                        )
                        .filter(model::dsl::id.eq(model_id))
                        .filter(model::dsl::deleted_at.is_null())
                        .select((
                            model::dsl::provider_id,
                            model::dsl::current_version_id,
                            model_version::dsl::source_selection_mode,
                        )),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(PersistenceError::from)?
                .ok_or(RequestPatchVersionedWriteError::InvalidScope)?;
            let binding_exists = diesel_async::RunQueryDsl::first::<i64>(
                model_version_source_binding::table
                    .filter(
                        model_version_source_binding::dsl::model_version_id.eq(current_version_id),
                    )
                    .filter(model_version_source_binding::dsl::provider_id.eq(source_provider_id))
                    .filter(model_version_source_binding::dsl::source_id.eq($root.source_id))
                    .select(model_version_source_binding::dsl::source_id),
                &mut *$conn,
            )
            .await
            .optional()
            .map_err(PersistenceError::from)?
            .is_some();
            RequestPatchScopeState {
                source_provider_id,
                model_provider_id: Some(model_provider_id),
                model_has_current_source_binding: source_selection_mode == "INHERIT_ALL"
                    || binding_exists,
            }
        } else {
            RequestPatchScopeState {
                source_provider_id,
                model_provider_id: None,
                model_has_current_source_binding: false,
            }
        };
        scope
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

pub struct RequestPatchVersionedWriter;

impl RequestPatchVersionedWriter {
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
                            let scope = validate_scope!(conn, &aggregate.root);
                            aggregate
                                .validate(scope)
                                .map_err(|_| RequestPatchVersionedWriteError::InvalidAggregate)?;
                            let root = &aggregate.root;
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(request_patch_variant::table).values((
                                    request_patch_variant::dsl::id.eq(root.id),
                                    request_patch_variant::dsl::source_id.eq(root.source_id),
                                    request_patch_variant::dsl::model_id.eq(root.model_id),
                                    request_patch_variant::dsl::current_version_id
                                        .eq(root.current_version_id),
                                    request_patch_variant::dsl::current_suffix
                                        .eq(&root.current_suffix),
                                    request_patch_variant::dsl::revision.eq(root.revision),
                                    request_patch_variant::dsl::deleted_at.eq(root.deleted_at),
                                    request_patch_variant::dsl::created_at.eq(root.created_at),
                                    request_patch_variant::dsl::updated_at.eq(root.updated_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            insert_version!(conn, &aggregate.current)?;
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn commit_version(
        database: &DatabaseRuntime,
        root: RequestPatchVariantRoot,
        plan: RequestPatchVersionMutationPlan,
        now: i64,
    ) -> Result<Option<i64>, RequestPatchVersionedWriteError> {
        let RequestPatchVersionMutationPlan::AppendVersion {
            expected_revision,
            new_revision,
            version,
        } = plan
        else {
            return Ok(None);
        };
        let version_id = version.id;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let scope = validate_scope!(conn, &root);
                            let candidate = VersionedRequestPatchVariant {
                                root: RequestPatchVariantRoot {
                                    current_version_id: version.id,
                                    current_suffix: version.suffix.clone(),
                                    revision: new_revision,
                                    updated_at: now,
                                    ..root.clone()
                                },
                                current: version.clone(),
                            };
                            candidate
                                .validate(scope)
                                .map_err(|_| RequestPatchVersionedWriteError::InvalidAggregate)?;
                            insert_version!(conn, &version)?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    request_patch_variant::table
                                        .filter(request_patch_variant::dsl::id.eq(root.id))
                                        .filter(
                                            request_patch_variant::dsl::revision
                                                .eq(expected_revision),
                                        )
                                        .filter(request_patch_variant::dsl::deleted_at.is_null()),
                                )
                                .set((
                                    request_patch_variant::dsl::current_version_id.eq(version.id),
                                    request_patch_variant::dsl::current_suffix.eq(&version.suffix),
                                    request_patch_variant::dsl::revision.eq(new_revision),
                                    request_patch_variant::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if affected != 1 {
                                return Err(RequestPatchVersionedWriteError::RevisionConflict);
                            }
                            Ok(Some(version_id))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn soft_delete(
        database: &DatabaseRuntime,
        variant_id: i64,
        expected_revision: i64,
        now: i64,
    ) -> Result<(), RequestPatchVersionedWriteError> {
        let new_revision = expected_revision
            .checked_add(1)
            .ok_or(RequestPatchVersionedWriteError::Overflow)?;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                request_patch_variant::table
                                    .filter(request_patch_variant::dsl::id.eq(variant_id))
                                    .filter(
                                        request_patch_variant::dsl::revision.eq(expected_revision),
                                    )
                                    .filter(request_patch_variant::dsl::deleted_at.is_null()),
                            )
                            .set((
                                request_patch_variant::dsl::revision.eq(new_revision),
                                request_patch_variant::dsl::deleted_at.eq(Some(now)),
                                request_patch_variant::dsl::updated_at.eq(now),
                            )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if affected != 1 {
                            return Err(RequestPatchVersionedWriteError::RevisionConflict);
                        }
                        Ok(())
                    })
                })
            })
            .await
    }
}
