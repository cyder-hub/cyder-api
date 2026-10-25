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

impl ImportModelsRequest {
    fn validate(&self) -> Result<(), ModelCommandError> {
        if self.expected_provider_revision < 0
            || self.upstream_ids.is_empty()
            || self.upstream_ids.len() > MAX_IMPORT_MODELS
        {
            return Err(ModelCommandError::InvalidInput(
                "select 1 to 100 model IDs and a nonnegative Provider revision",
            ));
        }
        Ok(())
    }
}

impl ModelAdminService {
    /// A direct administrator default-create command. No discovery receipt,
    /// credential, upstream existence proof or network call is required.
    #[cfg(test)]
    pub(crate) async fn import_models(
        &self,
        provider_id: i64,
        request: ImportModelsRequest,
    ) -> Result<ImportModelsResponse, ModelCommandError> {
        self.import_models_owned(provider_id, request).await
    }
    pub(crate) async fn import_models_audited(
        &self,
        actor: &VerifiedOperationActor,
        provider_id: i64,
        request: ImportModelsRequest,
    ) -> Result<ImportModelsResponse, ModelCommandError> {
        if actor.permission() != UserOperation::ProviderManagement {
            return Err(ModelCommandError::PermissionDenied);
        }
        request.validate()?;
        let mut seen = BTreeSet::new();
        let targets = request
            .upstream_ids
            .iter()
            .filter(|id| seen.insert((*id).clone()))
            .map(|id| (None, Some(id.clone())))
            .collect();
        self.recorded_batch(
            actor,
            OperationKind::ModelImport,
            Some(provider_id),
            targets,
            move |service| async move { service.import_models_owned(provider_id, request).await },
        )
        .await
    }
    async fn import_models_owned(
        &self,
        provider_id: i64,
        request: ImportModelsRequest,
    ) -> Result<ImportModelsResponse, ModelCommandError> {
        request.validate()?;
        let mut seen = BTreeSet::new();
        let ids: Vec<_> = request
            .upstream_ids
            .into_iter()
            .filter(|id| seen.insert(id.clone()))
            .collect();
        let mut results = Vec::with_capacity(ids.len());
        for (index, id) in ids.into_iter().enumerate() {
            if self
                .batch_record
                .as_ref()
                .is_some_and(|record| record.cancelled_from(index))
            {
                break;
            }
            // A started writer owns its commit/publication; cancellation stops
            // subsequent items while the command collects that actual result.
            let result = self
                .import_one(provider_id, request.expected_provider_revision, id, index)
                .await;
            if let (Some(record), Some(reason)) = (&self.batch_record, result.reason) {
                record.fail(index, record::import_failure(reason));
            }
            results.push(result);
        }
        Ok(ImportModelsResponse {
            provider_id,
            expected_provider_revision: request.expected_provider_revision,
            results,
        })
    }

    async fn import_one(
        &self,
        provider_id: i64,
        expected: i64,
        id: String,
        index: usize,
    ) -> ImportModelResult {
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
        let recording = self.batch_record.clone();
        let outcome = self
            .mutation_runner
            .run_models_catalog_write(
                AdminModelsCatalogWriter::ModelCreate { provider_id },
                async move {
                    // Both the Catalog and Accounting fences have been acquired
                    // before this future is first polled. All current checks are here.
                    let provider = ProviderVersionedRepository::get(&database, provider_id)
                        .await
                        .map_err(|error| {
                            let reason = provider_error(error);
                            if let Some(record) = &recording {
                                record.fail(
                                    index,
                                    if reason == ImportModelReason::ProviderNotFound {
                                        ResultFailure::Failed(FailureReason::NotFound)
                                    } else {
                                        ResultFailure::Failed(FailureReason::DatabaseFailure)
                                    },
                                );
                            }
                            reason
                        })?;
                    current_provider_is_expected(&provider.root, expected)?;
                    let current =
                        CatalogV2Repository::current_model_directory_names(&database, provider_id)
                            .await
                            .map_err(|_| {
                                if let Some(record) = &recording {
                                    record.fail(
                                        index,
                                        ResultFailure::Failed(FailureReason::DatabaseFailure),
                                    );
                                }
                                ImportModelReason::Unavailable
                            })?;
                    if let Some(existing) = current
                        .iter()
                        .find(|model| model.upstream_model_name == input_id)
                    {
                        if let Some(record) = &recording {
                            record.noop(index, existing.id);
                        }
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
                    let selected = recording
                        .as_ref()
                        .map(|_| (model.clone(), profiles.clone()));
                    CatalogV2Repository::insert_model_with_accounting_profiles(
                        &database, model, profiles,
                    )
                    .await
                    .map_err(|error| {
                        if let Some(record) = &recording {
                            record.fail(index, record::catalog_failure(&error));
                        }
                        ImportModelReason::Persistence
                    })?;
                    if let (Some(record), Some((model, profiles))) = (&recording, selected) {
                        record.applied(index, model_id, || {
                            record::import_created(&model, &profiles)
                        });
                    }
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
                if let Some(record) = &self.batch_record {
                    record.fail(index, ResultFailure::Unknown(UnknownReason::CompletionLost));
                }
                ImportModelResult::failed(id, ImportModelReason::Unavailable)
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
