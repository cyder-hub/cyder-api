use std::sync::Arc;

use cyder_database::logical_model::{
    LogicalModelListFilter, LogicalModelRenamePreview, LogicalModelRepository,
    LogicalModelRepositoryError, StoredLogicalModelDetail,
};
use cyder_database::logical_public_name::{
    LogicalPublicNameRepository, LogicalPublicNameRepositoryError,
};
use cyder_domain::logical_model::{
    CreateLogicalModelInput, LogicalPublicNameImpactFingerprint, LogicalPublicNameRegistry,
    RenameLogicalModelInput, UpdateLogicalModelInput,
};

use crate::service::catalog::{CatalogSyncError, ModelsCatalogCommittedResource};

use super::{
    await_cancellation_safe,
    event::{AdminMutationEvent, AdminMutationEventField},
    mutation::{AdminModelsCatalogWriter, AdminMutationEffect, AdminMutationRunner},
};

mod availability;

pub(crate) use availability::{LogicalModelAvailabilityError, LogicalModelAvailabilityView};

#[derive(Debug, thiserror::Error)]
pub enum LogicalModelAdminError {
    #[error(transparent)]
    Repository(#[from] LogicalModelRepositoryError),
    #[error(transparent)]
    PublicNameRepository(#[from] LogicalPublicNameRepositoryError),
    #[error(
        "Logical Model mutation was committed, but its runtime snapshot could not be synchronized"
    )]
    RuntimeSync {
        id: i64,
        revision: i64,
        #[source]
        source: CatalogSyncError,
    },
    #[error("Logical Model administration task failed")]
    Internal,
}

#[derive(Clone)]
pub struct LogicalModelAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl LogicalModelAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn create(
        &self,
        input: CreateLogicalModelInput,
    ) -> Result<StoredLogicalModelDetail, LogicalModelAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.create_owned(input).await })
            .await
            .map_err(|_| LogicalModelAdminError::Internal)?
    }

    async fn create_owned(
        &self,
        input: CreateLogicalModelInput,
    ) -> Result<StoredLogicalModelDetail, LogicalModelAdminError> {
        let catalog = self.mutation_runner.catalog();
        let fence = self
            .mutation_runner
            .begin_models_catalog_mutation(AdminModelsCatalogWriter::LogicalModelCreate)
            .await;
        let created =
            match LogicalModelRepository::create(&self.mutation_runner.database(), input).await {
                Ok(created) => created,
                Err(error) => {
                    recover_uncommitted(&catalog, fence, None).await;
                    return Err(error.into());
                }
            };
        debug_assert!(
            created.changed,
            "Logical Model create must always change state"
        );
        let logical_model = &created.detail.logical_model;
        let sync_result = catalog
            .finish_models_catalog_mutation_committed(
                fence,
                ModelsCatalogCommittedResource::new(
                    "logical_model",
                    logical_model.id,
                    Some(logical_model.revision),
                ),
            )
            .await;
        self.emit_mutation_event(logical_model_mutation_event("create", &created.detail))
            .await;
        if let Err(source) = sync_result {
            return Err(LogicalModelAdminError::RuntimeSync {
                id: logical_model.id,
                revision: logical_model.revision,
                source,
            });
        }
        Ok(created.detail)
    }

    pub async fn list(
        &self,
        filter: LogicalModelListFilter,
    ) -> Result<Vec<StoredLogicalModelDetail>, LogicalModelAdminError> {
        Ok(LogicalModelRepository::list(&self.mutation_runner.database(), filter).await?)
    }

    pub async fn get(&self, id: i64) -> Result<StoredLogicalModelDetail, LogicalModelAdminError> {
        Ok(LogicalModelRepository::get_by_id(&self.mutation_runner.database(), id).await?)
    }

    /// Loads the repair/report view directly from persistence so it remains
    /// available while the Models Catalog is intentionally fail-closed.
    pub async fn public_name_registry(
        &self,
    ) -> Result<LogicalPublicNameRegistry, LogicalModelAdminError> {
        Ok(LogicalPublicNameRepository::report(&self.mutation_runner.database()).await?)
    }

    pub async fn update(
        &self,
        id: i64,
        input: UpdateLogicalModelInput,
    ) -> Result<StoredLogicalModelDetail, LogicalModelAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move { service.update_owned(id, input).await })
            .await
            .map_err(|_| LogicalModelAdminError::Internal)?
    }

    async fn update_owned(
        &self,
        id: i64,
        input: UpdateLogicalModelInput,
    ) -> Result<StoredLogicalModelDetail, LogicalModelAdminError> {
        let catalog = self.mutation_runner.catalog();
        let fence = self
            .mutation_runner
            .begin_models_catalog_mutation(AdminModelsCatalogWriter::LogicalModel {
                logical_model_id: id,
            })
            .await;
        let updated =
            match LogicalModelRepository::update(&self.mutation_runner.database(), id, input).await
            {
                Ok(updated) => updated,
                Err(error) => {
                    recover_uncommitted(&catalog, fence, Some(id)).await;
                    return Err(error.into());
                }
            };
        if !updated.changed {
            catalog.finish_models_catalog_mutation_noop(fence).await;
            return Ok(updated.detail);
        }

        let logical_model = &updated.detail.logical_model;
        let sync_result = catalog
            .finish_models_catalog_mutation_committed(
                fence,
                ModelsCatalogCommittedResource::new(
                    "logical_model",
                    logical_model.id,
                    Some(logical_model.revision),
                ),
            )
            .await;
        self.emit_mutation_event(logical_model_mutation_event("update", &updated.detail))
            .await;
        if let Err(source) = sync_result {
            return Err(LogicalModelAdminError::RuntimeSync {
                id: logical_model.id,
                revision: logical_model.revision,
                source,
            });
        }
        Ok(updated.detail)
    }

    pub async fn preview_rename(
        &self,
        id: i64,
        input: RenameLogicalModelInput,
    ) -> Result<LogicalModelRenamePreview, LogicalModelAdminError> {
        Ok(
            LogicalModelRepository::preview_rename(&self.mutation_runner.database(), id, input)
                .await?,
        )
    }

    pub async fn apply_rename(
        &self,
        id: i64,
        input: RenameLogicalModelInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<StoredLogicalModelDetail, LogicalModelAdminError> {
        let service = self.clone();
        await_cancellation_safe(async move {
            service
                .apply_rename_owned(id, input, contract_version, state_fingerprint)
                .await
        })
        .await
        .map_err(|_| LogicalModelAdminError::Internal)?
    }

    async fn apply_rename_owned(
        &self,
        id: i64,
        input: RenameLogicalModelInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<StoredLogicalModelDetail, LogicalModelAdminError> {
        let catalog = self.mutation_runner.catalog();
        let fence = self
            .mutation_runner
            .begin_models_catalog_mutation(AdminModelsCatalogWriter::LogicalModel {
                logical_model_id: id,
            })
            .await;
        let renamed = match LogicalModelRepository::apply_rename(
            &self.mutation_runner.database(),
            id,
            input,
            contract_version,
            state_fingerprint,
        )
        .await
        {
            Ok(renamed) => renamed,
            Err(error) => {
                recover_uncommitted(&catalog, fence, Some(id)).await;
                return Err(error.into());
            }
        };
        if !renamed.changed {
            catalog.finish_models_catalog_mutation_noop(fence).await;
            return Ok(renamed.detail);
        }

        let logical_model = &renamed.detail.logical_model;
        let sync_result = catalog
            .finish_models_catalog_mutation_committed(
                fence,
                ModelsCatalogCommittedResource::new(
                    "logical_model",
                    logical_model.id,
                    Some(logical_model.revision),
                ),
            )
            .await;
        self.emit_mutation_event(logical_model_mutation_event("rename", &renamed.detail))
            .await;
        if let Err(source) = sync_result {
            return Err(LogicalModelAdminError::RuntimeSync {
                id: logical_model.id,
                revision: logical_model.revision,
                source,
            });
        }
        Ok(renamed.detail)
    }

    async fn emit_mutation_event(&self, event: AdminMutationEvent) {
        let _ = self
            .mutation_runner
            .execute(&[AdminMutationEffect::event(event)])
            .await;
    }
}

async fn recover_uncommitted(
    catalog: &crate::service::catalog::CatalogService,
    fence: crate::service::catalog::ModelsCatalogMutationFence,
    logical_model_id: Option<i64>,
) {
    if let Err(error) = catalog
        .finish_models_catalog_mutation_uncommitted(fence)
        .await
    {
        crate::warn_event!(
            "cache.models_catalog_uncommitted_recovery_failed",
            logical_model_id = logical_model_id,
            failure_stage = error.stage.as_str(),
        );
    }
}

fn logical_model_mutation_event(
    action: &'static str,
    detail: &StoredLogicalModelDetail,
) -> AdminMutationEvent {
    let logical_model = &detail.logical_model;
    let event_name = match action {
        "create" => "manager.logical_model_created",
        "update" => "manager.logical_model_updated",
        "rename" => "manager.logical_model_renamed",
        _ => unreachable!("unsupported Logical Model event action: {action}"),
    };
    AdminMutationEvent::with_fields(
        event_name,
        [
            AdminMutationEventField::new("action", action),
            AdminMutationEventField::new("logical_model_id", logical_model.id),
            AdminMutationEventField::new("model_id", logical_model.target_model_id),
            AdminMutationEventField::new(
                "model_kind",
                logical_model_kind_name(logical_model.model_kind),
            ),
            AdminMutationEventField::new("is_enabled", logical_model.is_enabled),
            AdminMutationEventField::new("revision", logical_model.revision),
        ],
    )
}

const fn logical_model_kind_name(kind: cyder_domain::enums::ModelKind) -> &'static str {
    match kind {
        cyder_domain::enums::ModelKind::Chat => "CHAT",
        cyder_domain::enums::ModelKind::Embedding => "EMBEDDING",
        cyder_domain::enums::ModelKind::Rerank => "RERANK",
    }
}

#[cfg(test)]
mod tests;
