use std::collections::BTreeSet;

use cyder_domain::{
    model::{ModelCapability, normalize_initial_upstream_name},
    provider::ProviderRoot,
};
use serde::{Deserialize, Serialize};

use super::*;

pub(crate) const IMPORT_REQUEST_BYTES: usize = 512 * 1024;
pub(crate) const MAX_IMPORT_MODELS: usize = 100;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportModelsRequest {
    pub expected_provider_revision: i64,
    pub upstream_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ImportModelStatus {
    Created,
    Exists,
    Failed,
    CommittedSyncFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ImportModelReason {
    InvalidName,
    PublicNameConflict,
    ProviderNotFound,
    ProviderRevisionConflict,
    Persistence,
    RuntimeSync,
    Unavailable,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ImportModelResult {
    pub upstream_id: String,
    pub status: ImportModelStatus,
    pub reason: Option<ImportModelReason>,
    pub model_id: Option<i64>,
    pub model_revision: Option<i64>,
}

impl ImportModelResult {
    fn failed(id: String, reason: ImportModelReason) -> Self {
        Self {
            upstream_id: id,
            status: ImportModelStatus::Failed,
            reason: Some(reason),
            model_id: None,
            model_revision: None,
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct ImportModelsResponse {
    pub provider_id: i64,
    pub expected_provider_revision: i64,
    pub results: Vec<ImportModelResult>,
}

fn provider_error(
    error: cyder_database::provider::ProviderVersionedRepositoryError,
) -> ImportModelReason {
    match error {
        cyder_database::provider::ProviderVersionedRepositoryError::Persistence(
            cyder_database::error::PersistenceError::NotFound(_),
        ) => ImportModelReason::ProviderNotFound,
        _ => ImportModelReason::Unavailable,
    }
}

fn current_provider_is_expected(
    root: &ProviderRoot,
    expected: i64,
) -> Result<(), ImportModelReason> {
    if root.deleted_at.is_some() {
        return Err(ImportModelReason::ProviderNotFound);
    }
    if root.revision != expected {
        return Err(ImportModelReason::ProviderRevisionConflict);
    }
    Ok(())
}

impl ModelAdminService {
    /// A direct administrator default-create command. No discovery receipt,
    /// credential, upstream existence proof or network call is required.
    pub(crate) async fn import_models(
        &self,
        provider_id: i64,
        request: ImportModelsRequest,
    ) -> Result<ImportModelsResponse, &'static str> {
        if request.expected_provider_revision < 0
            || request.upstream_ids.is_empty()
            || request.upstream_ids.len() > MAX_IMPORT_MODELS
        {
            return Err("select 1 to 100 model IDs and a nonnegative Provider revision");
        }
        let mut seen = BTreeSet::new();
        let ids: Vec<_> = request
            .upstream_ids
            .into_iter()
            .filter(|id| seen.insert(id.clone()))
            .collect();
        let mut results = Vec::with_capacity(ids.len());
        for id in ids {
            // The request future owns only this loop. Once run_models_catalog_write
            // starts, its existing detached writer owns the item through commit
            // and publication. Dropping this caller prevents subsequent items.
            results.push(
                self.import_one(provider_id, request.expected_provider_revision, id)
                    .await,
            );
        }
        Ok(ImportModelsResponse {
            provider_id,
            expected_provider_revision: request.expected_provider_revision,
            results,
        })
    }

    async fn import_one(&self, provider_id: i64, expected: i64, id: String) -> ImportModelResult {
        if normalize_initial_upstream_name(&id, Some(&id)).is_err() {
            return ImportModelResult::failed(id, ImportModelReason::InvalidName);
        }
        let (model, profiles) = match self.prepare_create_model(CreateModelInput {
            provider_id,
            public_name: id.clone(),
            upstream_model_name: id.clone(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([ModelCapability::Conversation]),
            default_image_tool_model_id: None,
            billing_profiles: vec![],
        }) {
            Ok(value) => value,
            Err(_) => return ImportModelResult::failed(id, ImportModelReason::InvalidName),
        };
        let model_id = model.root.id;
        let database = self.mutation_runner.database();
        let input_id = id.clone();
        let outcome = self
            .mutation_runner
            .run_models_catalog_write(
                AdminModelsCatalogWriter::ModelCreate { provider_id },
                async move {
                    // Both the Catalog and Accounting fences have been acquired
                    // before this future is first polled. All current checks are here.
                    let provider = ProviderVersionedRepository::get(&database, provider_id)
                        .await
                        .map_err(provider_error)?;
                    current_provider_is_expected(&provider.root, expected)?;
                    let current =
                        CatalogV2Repository::current_model_directory_names(&database, provider_id)
                            .await
                            .map_err(|_| ImportModelReason::Unavailable)?;
                    if let Some(existing) = current
                        .iter()
                        .find(|model| model.upstream_model_name == input_id)
                    {
                        return Ok(ImportModelResult {
                            upstream_id: input_id,
                            status: ImportModelStatus::Exists,
                            reason: None,
                            model_id: Some(existing.id),
                            model_revision: Some(existing.revision),
                        });
                    }
                    if current.iter().any(|model| model.public_name == input_id) {
                        return Err(ImportModelReason::PublicNameConflict);
                    }
                    CatalogV2Repository::insert_model_with_accounting_profiles(
                        &database, model, profiles,
                    )
                    .await
                    .map_err(|_| ImportModelReason::Persistence)?;
                    Ok(ImportModelResult {
                        upstream_id: input_id,
                        status: ImportModelStatus::Created,
                        reason: None,
                        model_id: Some(model_id),
                        model_revision: Some(0),
                    })
                },
                |result| result.status == ImportModelStatus::Created,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "model",
                        model_id,
                        Some(0),
                    )
                },
            )
            .await;
        match outcome {
            Ok(result) => result,
            Err(AdminCatalogWriteError::Operation(reason)) => ImportModelResult::failed(id, reason),
            Err(AdminCatalogWriteError::RuntimeSync {
                committed_resource, ..
            }) => ImportModelResult {
                upstream_id: id,
                status: ImportModelStatus::CommittedSyncFailed,
                reason: Some(ImportModelReason::RuntimeSync),
                model_id: Some(committed_resource.resource_id),
                model_revision: committed_resource.revision,
            },
            Err(AdminCatalogWriteError::Internal(_)) => {
                ImportModelResult::failed(id, ImportModelReason::Unavailable)
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
