use std::sync::Arc;

use cyder_database::catalog_v2::{CatalogV2PersistenceError, CatalogV2Repository};
use cyder_domain::model::{
    CapabilityContractError, CapabilityModelDraft, CapabilityModelRoot, CapabilityModelVersion,
    ModelCapabilitySet, VersionedCapabilityModel,
};

use crate::service::catalog::ModelsCatalogCommittedResource;

use super::super::mutation::{
    AdminCatalogWriteError, AdminModelsCatalogWriter, AdminMutationRunner,
};

#[derive(Clone, Debug)]
pub struct CreateCapabilityModelInput {
    pub provider_id: i64,
    pub public_name: String,
    pub upstream_model_name: String,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
    pub capabilities: ModelCapabilitySet,
    pub default_image_tool_model_id: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct UpdateCapabilityModelInput {
    pub expected_revision: i64,
    pub draft: CapabilityModelDraft,
}

#[derive(Debug, thiserror::Error)]
pub enum CapabilityModelAdminError {
    #[error(transparent)]
    Contract(#[from] CapabilityContractError),
    #[error(transparent)]
    Persistence(#[from] CatalogV2PersistenceError),
    #[error("capability model committed but the runtime catalog did not synchronize")]
    RuntimeSync,
    #[error("capability model administration task failed")]
    Internal,
}

/// Manager write owner for the R10.2 model aggregate. The catalog mutation
/// fence publishes the new snapshot only after the relational transaction has
/// committed, so readers never observe a partially updated capability set.
pub struct CapabilityModelAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl CapabilityModelAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    pub async fn create(
        &self,
        input: CreateCapabilityModelInput,
    ) -> Result<VersionedCapabilityModel, CapabilityModelAdminError> {
        let database = self.mutation_runner.database();
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let model_id = database.id_generator().generate_id();
        let version_id = database.id_generator().generate_id();
        let aggregate = VersionedCapabilityModel {
            root: CapabilityModelRoot {
                id: model_id,
                provider_id: input.provider_id,
                current_version_id: version_id,
                current_public_name: input.public_name.clone(),
                revision: 0,
                deleted_at: None,
                created_at: now,
                updated_at: now,
            },
            current: CapabilityModelVersion {
                id: version_id,
                model_id,
                provider_id: input.provider_id,
                version_no: 1,
                public_name: input.public_name,
                upstream_model_name: input.upstream_model_name,
                is_enabled: input.is_enabled,
                direct_access_enabled: input.direct_access_enabled,
                capabilities: input.capabilities,
                default_image_tool_model_id: input.default_image_tool_model_id,
                created_at: now,
            },
        };
        aggregate.validate()?;
        self.validate_default_tool(&aggregate).await?;
        let returned = aggregate.clone();
        self.run_write(
            AdminModelsCatalogWriter::ModelCreate {
                provider_id: input.provider_id,
            },
            async move {
                CatalogV2Repository::insert_model(&database, aggregate).await?;
                Ok(returned)
            },
            model_id,
            Some(0),
        )
        .await
    }

    pub async fn get(
        &self,
        model_id: i64,
    ) -> Result<VersionedCapabilityModel, CapabilityModelAdminError> {
        Ok(CatalogV2Repository::get_model(&self.mutation_runner.database(), model_id).await?)
    }

    pub async fn update(
        &self,
        model_id: i64,
        input: UpdateCapabilityModelInput,
    ) -> Result<VersionedCapabilityModel, CapabilityModelAdminError> {
        let database = self.mutation_runner.database();
        let existing = CatalogV2Repository::get_model(&database, model_id).await?;
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let plan = existing.plan_update(
            input.expected_revision,
            database.id_generator().generate_id(),
            now,
            input.draft,
        )?;
        let projected = match &plan {
            cyder_domain::model::CapabilityModelMutationPlan::Noop => existing.clone(),
            cyder_domain::model::CapabilityModelMutationPlan::AppendVersion {
                new_revision,
                version,
                ..
            } => VersionedCapabilityModel {
                root: CapabilityModelRoot {
                    current_version_id: version.id,
                    current_public_name: version.public_name.clone(),
                    revision: *new_revision,
                    updated_at: now,
                    ..existing.root.clone()
                },
                current: version.clone(),
            },
        };
        self.validate_default_tool(&projected).await?;
        let revision = projected.root.revision;
        self.run_write(
            AdminModelsCatalogWriter::Model { model_id },
            async move {
                CatalogV2Repository::commit_model(&database, plan, now).await?;
                Ok(projected)
            },
            model_id,
            Some(revision),
        )
        .await
    }

    pub async fn delete(
        &self,
        model_id: i64,
        expected_revision: i64,
    ) -> Result<(), CapabilityModelAdminError> {
        let database = self.mutation_runner.database();
        let now = chrono::Utc::now().timestamp_millis().max(0);
        self.mutation_runner
            .run_models_catalog_write(
                AdminModelsCatalogWriter::Model { model_id },
                async move {
                    CatalogV2Repository::delete_model(&database, model_id, expected_revision, now)
                        .await
                        .map_err(CapabilityModelAdminError::from)
                },
                |changed| *changed,
                move |_| ModelsCatalogCommittedResource::new("model", model_id, None),
            )
            .await
            .map_err(map_write_error)?;
        Ok(())
    }

    async fn validate_default_tool(
        &self,
        aggregate: &VersionedCapabilityModel,
    ) -> Result<(), CapabilityModelAdminError> {
        let referenced = match aggregate.current.default_image_tool_model_id {
            Some(id) => {
                Some(CatalogV2Repository::get_model(&self.mutation_runner.database(), id).await?)
            }
            None => None,
        };
        aggregate.validate_default_image_tool_reference(referenced.as_ref())?;
        if referenced
            .as_ref()
            .is_some_and(|model| !model.can_participate_as_hosted_image_tool())
        {
            return Err(CapabilityContractError::InvalidDefaultToolOwner.into());
        }
        Ok(())
    }

    async fn run_write<F>(
        &self,
        writer: AdminModelsCatalogWriter,
        operation: F,
        model_id: i64,
        revision: Option<i64>,
    ) -> Result<VersionedCapabilityModel, CapabilityModelAdminError>
    where
        F: std::future::Future<
                Output = Result<VersionedCapabilityModel, CapabilityModelAdminError>,
            > + Send
            + 'static,
    {
        self.mutation_runner
            .run_models_catalog_write(
                writer,
                operation,
                |_| true,
                move |_| ModelsCatalogCommittedResource::new("model", model_id, revision),
            )
            .await
            .map_err(map_write_error)
    }
}

fn map_write_error(
    error: AdminCatalogWriteError<CapabilityModelAdminError>,
) -> CapabilityModelAdminError {
    match error {
        AdminCatalogWriteError::Operation(error) => error,
        AdminCatalogWriteError::RuntimeSync { .. } => CapabilityModelAdminError::RuntimeSync,
        AdminCatalogWriteError::Internal(_) => CapabilityModelAdminError::Internal,
    }
}
