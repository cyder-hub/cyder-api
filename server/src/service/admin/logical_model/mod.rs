use super::audit::{MutationCommandActor, PreparedMutationAudit, audited_repository_write};
use crate::service::operation_audit::VerifiedOperationActor;
use cyder_domain::operation_audit::{
    AuditSummary, OperationId, OperationKind, OperationLinks, OperationTarget,
};
use std::sync::Arc;

use cyder_database::{
    catalog_v2::{CatalogV2PersistenceError, CatalogV2Repository},
    logical_public_name::{LogicalPublicNameRepository, LogicalPublicNameRepositoryError},
};
use cyder_domain::{
    logical_model::{
        LogicalPublicNameRegistry,
        capability::{
            CapabilityLogicalModelDraft, CapabilityLogicalModelError, CapabilityLogicalModelRoot,
            CapabilityLogicalModelVersion, VersionedCapabilityLogicalModel,
        },
    },
    model::{LogicalCapabilityPolicy, ModelCapability},
};
use serde::Serialize;

use crate::service::catalog::{CatalogSyncError, ModelsCatalogCommittedResource};
use crate::service::user_model_access::{UserModelAccessError, UserModelAccessService};
use cyder_domain::user_group::{ModelAccessTarget, PhysicalModelIdentity};

use super::mutation::{AdminModelsCatalogWriter, AdminMutationRunner};

#[derive(Debug, thiserror::Error)]
pub enum LogicalModelAdminError {
    #[error(transparent)]
    Contract(#[from] CapabilityLogicalModelError),
    #[error(transparent)]
    Persistence(#[from] CatalogV2PersistenceError),
    #[error(transparent)]
    PublicNameRepository(#[from] LogicalPublicNameRepositoryError),
    #[error("Logical Model revision conflict")]
    RevisionConflict {
        logical_model_id: i64,
        expected_revision: i64,
        actual_revision: i64,
    },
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
    #[error(transparent)]
    Access(#[from] UserModelAccessError),
}

#[derive(Debug, Clone)]
pub struct CreateLogicalModelInput {
    pub public_name: String,
    pub description: Option<String>,
    pub target_model_id: i64,
    pub is_enabled: bool,
    pub capability_policy: LogicalCapabilityPolicy,
}

#[derive(Debug, Clone)]
pub struct UpdateLogicalModelInput {
    pub expected_revision: i64,
    pub draft: CapabilityLogicalModelDraft,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogicalModelOperationView {
    pub operation: cyder_domain::enums::RequestOperation,
    pub executable: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogicalModelView {
    pub id: i64,
    pub version_id: i64,
    pub revision: i64,
    pub public_name: String,
    pub description: Option<String>,
    pub target_model_id: i64,
    pub is_enabled: bool,
    pub capability_policy: LogicalCapabilityPolicy,
    pub effective_capabilities: Vec<ModelCapability>,
    pub operations: Vec<LogicalModelOperationView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LogicalModelAvailabilityView {
    pub logical_model: LogicalModelView,
    pub api_key_id: Option<i64>,
    pub api_key_active: Option<bool>,
    pub group_access_allowed: Option<bool>,
}

#[derive(Clone)]
pub struct LogicalModelAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl LogicalModelAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    #[cfg(test)]
    pub async fn create(
        &self,
        input: CreateLogicalModelInput,
    ) -> Result<LogicalModelView, LogicalModelAdminError> {
        self.create_with_actor(MutationCommandActor::HistoricalFixture, input)
            .await
    }

    pub(crate) async fn create_audited(
        &self,
        actor: &VerifiedOperationActor,
        input: CreateLogicalModelInput,
    ) -> Result<LogicalModelView, LogicalModelAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::LogicalModelCreate,
                None,
                service.create_with_actor(command_actor, input),
                logical_failure,
            )
            .await
        })
        .await
        .map_err(|_| LogicalModelAdminError::Internal)?
    }

    async fn create_with_actor(
        &self,
        actor: MutationCommandActor,
        input: CreateLogicalModelInput,
    ) -> Result<LogicalModelView, LogicalModelAdminError> {
        let database = self.mutation_runner.database();
        let target = CatalogV2Repository::get_model(&database, input.target_model_id).await?;
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let id = database.id_generator().generate_id();
        let version_id = database.id_generator().generate_id();
        let aggregate = VersionedCapabilityLogicalModel {
            root: CapabilityLogicalModelRoot {
                id,
                current_version_id: version_id,
                current_public_name: input.public_name.clone(),
                description: input.description,
                revision: 0,
                deleted_at: None,
                created_at: now,
                updated_at: now,
            },
            current: CapabilityLogicalModelVersion {
                id: version_id,
                logical_model_id: id,
                version_no: 1,
                public_name: input.public_name,
                target_model_id: input.target_model_id,
                is_enabled: input.is_enabled,
                capability_policy: input.capability_policy,
                created_at: now,
            },
        };
        aggregate.validate(&target)?;
        let audit = actor
            .prepare(
                &self.mutation_runner,
                OperationKind::LogicalModelCreate,
                OperationTarget::LogicalModel { id },
                AuditSummary::Model {
                    is_enabled: Some(aggregate.current.is_enabled),
                    billing_changed: false,
                    public_names_changed: true,
                    billing_scene: None,
                    billing_profile_id: None,
                },
                Some(0),
                OperationLinks::default(),
            )
            .map_err(|_| LogicalModelAdminError::Internal)?;
        let persisted_audit = audit.clone();
        let returned = self.project(aggregate.clone(), target.clone())?;
        let persisted_target = target.clone();
        self.run_write(
            AdminModelsCatalogWriter::LogicalModelCreate,
            async move {
                audited_repository_write!(
                    persisted_audit,
                    CatalogV2Repository,
                    insert_logical_model,
                    insert_logical_model_audited,
                    (&database, aggregate, &persisted_target)
                )?;
                Ok(returned)
            },
            id,
            0,
            true,
            audit,
        )
        .await
    }

    pub async fn list(&self) -> Result<Vec<LogicalModelView>, LogicalModelAdminError> {
        let database = self.mutation_runner.database();
        let rows = CatalogV2Repository::list_logical_models(&database, false).await?;
        let mut result = Vec::with_capacity(rows.len());
        for row in rows {
            let target =
                CatalogV2Repository::get_model(&database, row.current.target_model_id).await?;
            result.push(self.project(row, target)?);
        }
        Ok(result)
    }

    pub async fn get(&self, id: i64) -> Result<LogicalModelView, LogicalModelAdminError> {
        let database = self.mutation_runner.database();
        let row = CatalogV2Repository::get_logical_model(&database, id).await?;
        let target = CatalogV2Repository::get_model(&database, row.current.target_model_id).await?;
        self.project(row, target)
    }

    #[cfg(test)]
    pub async fn update(
        &self,
        id: i64,
        input: UpdateLogicalModelInput,
    ) -> Result<LogicalModelView, LogicalModelAdminError> {
        self.update_with_actor(MutationCommandActor::HistoricalFixture, id, input)
            .await
    }

    pub(crate) async fn update_audited(
        &self,
        actor: &VerifiedOperationActor,
        id: i64,
        input: UpdateLogicalModelInput,
    ) -> Result<LogicalModelView, LogicalModelAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::LogicalModelUpdate,
                Some(id),
                service.update_with_actor(command_actor, id, input),
                logical_failure,
            )
            .await
        })
        .await
        .map_err(|_| LogicalModelAdminError::Internal)?
    }

    async fn update_with_actor(
        &self,
        actor: MutationCommandActor,
        id: i64,
        input: UpdateLogicalModelInput,
    ) -> Result<LogicalModelView, LogicalModelAdminError> {
        let database = self.mutation_runner.database();
        let existing = CatalogV2Repository::get_logical_model(&database, id).await?;
        if input.expected_revision != existing.root.revision {
            return Err(LogicalModelAdminError::RevisionConflict {
                logical_model_id: id,
                expected_revision: input.expected_revision,
                actual_revision: existing.root.revision,
            });
        }
        let current_target =
            CatalogV2Repository::get_model(&database, existing.current.target_model_id).await?;
        let target = CatalogV2Repository::get_model(&database, input.draft.target_model_id).await?;
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let plan = existing.plan_update(
            input.expected_revision,
            database.id_generator().generate_id(),
            now,
            input.draft,
            &current_target,
            &target,
        )?;
        let projected = match &plan {
            cyder_domain::logical_model::capability::CapabilityLogicalModelMutationPlan::Noop => existing.clone(),
            cyder_domain::logical_model::capability::CapabilityLogicalModelMutationPlan::UpdateRootNote { new_revision, description, .. } => VersionedCapabilityLogicalModel {
                root: CapabilityLogicalModelRoot { description: description.clone(), revision: *new_revision, updated_at: now, ..existing.root.clone() },
                current: existing.current.clone(),
            },
            cyder_domain::logical_model::capability::CapabilityLogicalModelMutationPlan::AppendVersion { new_revision, description, version, .. } => VersionedCapabilityLogicalModel {
                root: CapabilityLogicalModelRoot {
                    current_version_id: version.id,
                    current_public_name: version.public_name.clone(),
                    description: description.clone(),
                    revision: *new_revision,
                    updated_at: now,
                    ..existing.root.clone()
                },
                current: version.clone(),
            },
        };
        let changed = !matches!(
            plan,
            cyder_domain::logical_model::capability::CapabilityLogicalModelMutationPlan::Noop
        );
        let audit = actor
            .prepare(
                &self.mutation_runner,
                OperationKind::LogicalModelUpdate,
                OperationTarget::LogicalModel { id },
                AuditSummary::Model {
                    is_enabled: Some(projected.current.is_enabled),
                    billing_changed: false,
                    public_names_changed: projected.current.public_name
                        != existing.current.public_name,
                    billing_scene: None,
                    billing_profile_id: None,
                },
                Some(projected.root.revision),
                OperationLinks::default(),
            )
            .map_err(|_| LogicalModelAdminError::Internal)?;
        let persisted_audit = audit.clone();
        let returned = self.project(projected.clone(), target.clone())?;
        let revision = projected.root.revision;
        self.run_write(
            AdminModelsCatalogWriter::LogicalModel {
                logical_model_id: id,
            },
            async move {
                audited_repository_write!(
                    persisted_audit,
                    CatalogV2Repository,
                    commit_logical_model,
                    commit_logical_model_audited,
                    (&database, id, plan, now)
                )?;
                Ok(returned)
            },
            id,
            revision,
            changed,
            audit,
        )
        .await
    }

    #[cfg(test)]
    pub async fn delete(
        &self,
        id: i64,
        expected_revision: i64,
    ) -> Result<(), LogicalModelAdminError> {
        self.delete_with_actor(
            MutationCommandActor::HistoricalFixture,
            id,
            expected_revision,
        )
        .await
    }

    pub(crate) async fn delete_audited(
        &self,
        actor: &VerifiedOperationActor,
        id: i64,
        expected_revision: i64,
    ) -> Result<(), LogicalModelAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::LogicalModelDelete,
                Some(id),
                service.delete_with_actor(command_actor, id, expected_revision),
                logical_failure,
            )
            .await
        })
        .await
        .map_err(|_| LogicalModelAdminError::Internal)?
    }

    async fn delete_with_actor(
        &self,
        actor: MutationCommandActor,
        id: i64,
        expected_revision: i64,
    ) -> Result<(), LogicalModelAdminError> {
        let database = self.mutation_runner.database();
        let revision = expected_revision
            .checked_add(1)
            .ok_or(LogicalModelAdminError::Internal)?;
        let audit = actor
            .prepare(
                &self.mutation_runner,
                OperationKind::LogicalModelDelete,
                OperationTarget::LogicalModel { id },
                AuditSummary::Model {
                    is_enabled: None,
                    billing_changed: false,
                    public_names_changed: true,
                    billing_scene: None,
                    billing_profile_id: None,
                },
                Some(revision),
                OperationLinks::default(),
            )
            .map_err(|_| LogicalModelAdminError::Internal)?;
        let persisted_audit = audit.clone();
        let now = chrono::Utc::now().timestamp_millis().max(0);
        self.run_write(
            AdminModelsCatalogWriter::LogicalModel {
                logical_model_id: id,
            },
            async move {
                audited_repository_write!(
                    persisted_audit,
                    CatalogV2Repository,
                    delete_logical_model,
                    delete_logical_model_audited,
                    (&database, id, expected_revision, now)
                )?;
                Ok(())
            },
            id,
            revision,
            true,
            audit,
        )
        .await
    }

    pub async fn public_name_registry(
        &self,
    ) -> Result<LogicalPublicNameRegistry, LogicalModelAdminError> {
        Ok(LogicalPublicNameRepository::report(&self.mutation_runner.database()).await?)
    }

    pub async fn availability(
        &self,
        access: &UserModelAccessService,
        id: i64,
        api_key_id: Option<i64>,
    ) -> Result<LogicalModelAvailabilityView, LogicalModelAdminError> {
        let logical_model = self.get(id).await?;
        let catalog = self
            .mutation_runner
            .catalog()
            .trusted_models_catalog_snapshot()
            .await
            .map_err(|_| LogicalModelAdminError::Internal)?;
        if !catalog.logical_models.iter().any(|published| {
            published.id == id
                && published.version_id == logical_model.version_id
                && published.target_model_id == logical_model.target_model_id
        }) {
            return Err(LogicalModelAdminError::Internal);
        }
        let Some(api_key_id) = api_key_id else {
            return Ok(LogicalModelAvailabilityView {
                logical_model,
                api_key_id: None,
                api_key_active: None,
                group_access_allowed: None,
            });
        };
        if api_key_id <= 0 {
            return Err(CapabilityLogicalModelError::InvalidValue.into());
        }
        let api_key = self
            .mutation_runner
            .catalog()
            .trusted_availability_api_key_snapshot(api_key_id)
            .await
            .map_err(|_| LogicalModelAdminError::Internal)?
            .ok_or(LogicalModelAdminError::Persistence(
                CatalogV2PersistenceError::Persistence(
                    cyder_database::error::PersistenceError::NotFound(Some(format!(
                        "API Key {api_key_id}"
                    ))),
                ),
            ))?;
        let now = chrono::Utc::now().timestamp_millis();
        let active = api_key.is_active_at(now);
        let (lease, user_id) = access.trusted_key_lease(&api_key).await?;
        let allowed = catalog
            .logical_models
            .iter()
            .find(|model| model.id == id)
            .and_then(|logical| {
                catalog
                    .models
                    .iter()
                    .find(|model| model.id == logical.target_model_id)
            })
            .and_then(|model| {
                catalog
                    .providers
                    .iter()
                    .find(|provider| provider.id == model.provider_id)
                    .map(|provider| (provider, model))
            })
            .and_then(|(provider, model)| {
                PhysicalModelIdentity::try_new(provider.id, model.id).ok()
            })
            .and_then(|physical| ModelAccessTarget::logical(id, physical).ok())
            .is_some_and(|target| lease.evaluate(user_id, target).is_allowed());
        Ok(LogicalModelAvailabilityView {
            logical_model,
            api_key_id: Some(api_key_id),
            api_key_active: Some(active),
            group_access_allowed: Some(allowed),
        })
    }

    fn project(
        &self,
        row: VersionedCapabilityLogicalModel,
        target: cyder_domain::model::VersionedCapabilityModel,
    ) -> Result<LogicalModelView, LogicalModelAdminError> {
        let evaluation = row.evaluate_capabilities(&target)?;
        let effective_capabilities = evaluation.effective_capabilities.iter().collect::<Vec<_>>();
        let operations = cyder_domain::enums::RequestOperation::EXECUTION_ALL
            .into_iter()
            .map(|operation| LogicalModelOperationView {
                operation,
                executable: row.current.is_enabled && evaluation.supports_operation(operation),
            })
            .collect();
        Ok(LogicalModelView {
            id: row.root.id,
            version_id: row.current.id,
            revision: row.root.revision,
            public_name: row.current.public_name,
            description: row.root.description,
            target_model_id: row.current.target_model_id,
            is_enabled: row.current.is_enabled,
            capability_policy: row.current.capability_policy,
            effective_capabilities,
            operations,
        })
    }

    async fn run_write<T, F>(
        &self,
        writer: AdminModelsCatalogWriter,
        operation: F,
        id: i64,
        revision: i64,
        changed: bool,
        audit: PreparedMutationAudit,
    ) -> Result<T, LogicalModelAdminError>
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, LogicalModelAdminError>> + Send + 'static,
    {
        self.mutation_runner
            .run_models_catalog_write_audited(
                writer,
                operation,
                move |_| changed,
                move |_| ModelsCatalogCommittedResource::new("logical_model", id, Some(revision)),
                move |_| audit,
            )
            .await
            .map_err(|error| match error {
                super::mutation::AdminCatalogWriteError::Operation(error) => error,
                super::mutation::AdminCatalogWriteError::RuntimeSync { source, .. } => {
                    LogicalModelAdminError::RuntimeSync {
                        id,
                        revision,
                        source,
                    }
                }
                super::mutation::AdminCatalogWriteError::Internal(_) => {
                    LogicalModelAdminError::Internal
                }
            })
    }
}

fn logical_failure(
    error: &LogicalModelAdminError,
) -> Option<cyder_domain::operation_audit::OperationResult> {
    use cyder_domain::operation_audit::OperationResult;
    match error {
        LogicalModelAdminError::Contract(CapabilityLogicalModelError::RevisionConflict)
        | LogicalModelAdminError::RevisionConflict { .. } => Some(OperationResult::Conflict),
        LogicalModelAdminError::Contract(_) => Some(OperationResult::InvalidInput),
        LogicalModelAdminError::Persistence(error) => super::audit::catalog_failure(error),
        LogicalModelAdminError::PublicNameRepository(error) => {
            super::audit::public_name_failure(error)
        }
        LogicalModelAdminError::Access(_) => Some(OperationResult::StorageUnavailable),
        LogicalModelAdminError::RuntimeSync { .. } | LogicalModelAdminError::Internal => None,
    }
}
