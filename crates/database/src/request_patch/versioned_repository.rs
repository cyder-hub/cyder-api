//! Instance/request-contract-owned current Patch reads. Stored user flags and
//! canonical rules are preserved; channel applicability is not written here.

use diesel::Queryable;
use thiserror::Error;

use crate::error::PersistenceError;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use cyder_domain::canonical::ContentDigest;
use cyder_domain::channel::ApiRequestContractId;
use cyder_domain::request_patch::{
    RequestPatchScopeState, RequestPatchVariantRoot, RequestPatchVariantVersion,
    VersionedRequestPatchVariant,
};

mod _postgres_model {}
mod _sqlite_model {}

#[derive(Debug, Error)]
pub enum RequestPatchVersionedReadError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("persisted Request Patch aggregate is inconsistent")]
    Inconsistent,
}

#[derive(Queryable)]
pub(super) struct CurrentPatchRow {
    id: i64,
    provider_id: i64,
    request_contract: String,
    model_id: Option<i64>,
    current_version_id: i64,
    current_suffix: Option<String>,
    revision: i64,
    deleted_at: Option<i64>,
    created_at: i64,
    updated_at: i64,
    version_id: i64,
    variant_id: i64,
    version_no: i64,
    suffix: Option<String>,
    is_enabled: bool,
    expose_in_models: bool,
    rules_schema_version: i16,
    rules_payload: String,
    payload_hash: Vec<u8>,
    version_created_at: i64,
    model_provider_id: Option<i64>,
}

impl CurrentPatchRow {
    pub(super) fn decode(
        self,
    ) -> Result<VersionedRequestPatchVariant, RequestPatchVersionedReadError> {
        let request_contract = match self.request_contract.as_str() {
            "CHAT_COMPLETIONS" => ApiRequestContractId::ChatCompletions,
            "RESPONSES" => ApiRequestContractId::Responses,
            "IMAGES_GENERATIONS" => ApiRequestContractId::ImagesGenerations,
            "IMAGES_EDITS" => ApiRequestContractId::ImagesEdits,
            "ANTHROPIC_MESSAGES" => ApiRequestContractId::AnthropicMessages,
            "GEMINI_GENERATE_CONTENT" => ApiRequestContractId::GeminiGenerateContent,
            "SILICONFLOW_IMAGES" => ApiRequestContractId::SiliconflowImages,
            _ => return Err(RequestPatchVersionedReadError::Inconsistent),
        };
        let rules_schema_version = u32::try_from(self.rules_schema_version)
            .map_err(|_| RequestPatchVersionedReadError::Inconsistent)?;
        let payload_hash = ContentDigest::try_from_slice(&self.payload_hash)
            .map_err(|_| RequestPatchVersionedReadError::Inconsistent)?;
        let scope = RequestPatchScopeState {
            provider_id: self.provider_id,
            model_provider_id: self.model_provider_id,
        };
        let aggregate = VersionedRequestPatchVariant {
            root: RequestPatchVariantRoot {
                id: self.id,
                provider_id: self.provider_id,
                request_contract,
                model_id: self.model_id,
                current_version_id: self.current_version_id,
                current_suffix: self.current_suffix,
                revision: self.revision,
                deleted_at: self.deleted_at,
                created_at: self.created_at,
                updated_at: self.updated_at,
            },
            current: RequestPatchVariantVersion {
                id: self.version_id,
                variant_id: self.variant_id,
                version_no: self.version_no,
                suffix: self.suffix,
                is_enabled: self.is_enabled,
                expose_in_models: self.expose_in_models,
                rules_schema_version,
                rules_payload: self.rules_payload,
                payload_hash,
                created_at: self.version_created_at,
            },
        };
        aggregate
            .validate(scope)
            .map_err(|_| RequestPatchVersionedReadError::Inconsistent)?;
        Ok(aggregate)
    }
}

macro_rules! current_patch_projection {
    () => {
        (
            request_patch_variant::dsl::id,
            request_patch_variant::dsl::provider_id,
            request_patch_variant::dsl::request_contract,
            request_patch_variant::dsl::model_id,
            request_patch_variant::dsl::current_version_id,
            request_patch_variant::dsl::current_suffix,
            request_patch_variant::dsl::revision,
            request_patch_variant::dsl::deleted_at,
            request_patch_variant::dsl::created_at,
            request_patch_variant::dsl::updated_at,
            request_patch_variant_version::dsl::id,
            request_patch_variant_version::dsl::variant_id,
            request_patch_variant_version::dsl::version_no,
            request_patch_variant_version::dsl::suffix,
            request_patch_variant_version::dsl::is_enabled,
            request_patch_variant_version::dsl::expose_in_models,
            request_patch_variant_version::dsl::rules_schema_version,
            request_patch_variant_version::dsl::rules_payload,
            request_patch_variant_version::dsl::payload_hash,
            request_patch_variant_version::dsl::created_at,
            model::dsl::provider_id.nullable(),
        )
    };
}

pub(super) use current_patch_projection;

pub struct RequestPatchVersionedRepository;

impl RequestPatchVersionedRepository {
    pub async fn get(
        database: &DatabaseRuntime,
        variant_id: i64,
    ) -> Result<VersionedRequestPatchVariant, RequestPatchVersionedReadError> {
        load(database, Some(variant_id), None)
            .await?
            .pop()
            .ok_or_else(|| {
                RequestPatchVersionedReadError::Persistence(PersistenceError::NotFound(Some(
                    format!("Request Patch {variant_id} was not found"),
                )))
            })
    }

    /// Includes disabled/unexposed/inapplicable configuration for reservation;
    /// explicit deletion alone removes a row from the current collection.
    pub async fn list_by_provider_ids(
        database: &DatabaseRuntime,
        provider_ids: &[i64],
    ) -> Result<Vec<VersionedRequestPatchVariant>, RequestPatchVersionedReadError> {
        if provider_ids.is_empty() {
            return Ok(Vec::new());
        }
        load(database, None, Some(provider_ids.to_vec())).await
    }
}

async fn load(
    database: &DatabaseRuntime,
    variant_id: Option<i64>,
    provider_ids: Option<Vec<i64>>,
) -> Result<Vec<VersionedRequestPatchVariant>, RequestPatchVersionedReadError> {
    database
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let mut query = request_patch_variant::table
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
                        .filter(request_patch_variant::dsl::deleted_at.is_null())
                        .into_boxed();
                    if let Some(id) = variant_id {
                        query = query.filter(request_patch_variant::dsl::id.eq(id));
                    }
                    if let Some(ids) = provider_ids {
                        query = query.filter(request_patch_variant::dsl::provider_id.eq_any(ids));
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
                    .map(CurrentPatchRow::decode)
                    .collect()
                })
            })
        })
        .await
}

#[cfg(test)]
mod tests;
