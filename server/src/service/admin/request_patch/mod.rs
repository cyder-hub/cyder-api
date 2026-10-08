use super::audit::{MutationCommandActor, PreparedMutationAudit, audited_repository_write};
use super::mutation::AdminMutationReport;
use crate::service::operation_audit::VerifiedOperationActor;
use cyder_domain::operation_audit::{AuditSummary, OperationKind, OperationLinks, OperationTarget};
use std::sync::Arc;

use cyder_database::{
    error::PersistenceError,
    request_patch::{
        RequestPatchMutationError,
        RequestPatchVariantAggregate as PersistedRequestPatchVariantAggregate,
        RequestPatchVariantRepository,
    },
};
use cyder_domain::{
    channel::ChannelType, logical_model::LogicalPublicNameImpactFingerprint,
    request_patch::RequestPatchVariantInput,
};

use crate::service::catalog::ModelsCatalogCommittedResource;

use super::{
    event::{AdminMutationEvent, AdminMutationEventField},
    mutation::{
        AdminCatalogInvalidation, AdminCatalogWriteError, AdminModelsCatalogWriter,
        AdminMutationEffect, AdminMutationRunner,
    },
};

mod view;

pub use view::{
    RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminVariantAggregate,
    RequestPatchAdminVariantPreview,
};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RequestPatchAdminCommitReceipt {
    pub resource_kind: &'static str,
    pub resource_id: i64,
    pub revision: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum RequestPatchAdminError {
    #[error("Request Patch persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error(transparent)]
    Mutation(#[from] RequestPatchMutationError),
    #[error("Request Patch input is invalid")]
    InvalidInput(Option<String>),
    #[error("Request Patch mutation committed but Models Catalog synchronization failed")]
    RuntimeSync {
        receipt: RequestPatchAdminCommitReceipt,
    },
    #[error("Request Patch administration task failed")]
    Internal,
}

#[derive(Clone, Copy)]
struct RequestPatchAdminOwner {
    provider_id: i64,
    model_id: Option<i64>,
}

impl RequestPatchAdminOwner {
    const fn provider(provider_id: i64) -> Self {
        Self {
            provider_id,
            model_id: None,
        }
    }

    const fn model(provider_id: i64, model_id: i64) -> Self {
        Self {
            provider_id,
            model_id: Some(model_id),
        }
    }

    fn invalidation(self) -> AdminCatalogInvalidation {
        match self.model_id {
            Some(model_id) => AdminCatalogInvalidation::RequestPatchModel { model_id },
            None => AdminCatalogInvalidation::RequestPatchProvider {
                provider_id: self.provider_id,
            },
        }
    }

    fn catalog_writer(self) -> AdminModelsCatalogWriter {
        match self.model_id {
            Some(model_id) => AdminModelsCatalogWriter::RequestPatchModel { model_id },
            None => AdminModelsCatalogWriter::RequestPatchProvider {
                provider_id: self.provider_id,
            },
        }
    }

    fn fields(self) -> Vec<AdminMutationEventField> {
        let mut fields = vec![AdminMutationEventField::new(
            "provider_id",
            self.provider_id,
        )];
        if let Some(model_id) = self.model_id {
            fields.push(AdminMutationEventField::new("model_id", model_id));
        }
        fields
    }
}

#[derive(Clone)]
pub struct RequestPatchAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl RequestPatchAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn list_provider_variants(
        &self,
        provider_id: i64,
    ) -> Result<Vec<RequestPatchAdminVariantAggregate>, RequestPatchAdminError> {
        self.list_variants(RequestPatchAdminOwner::provider(provider_id))
            .await
    }

    pub async fn list_model_variants(
        &self,
        provider_id: i64,
        model_id: i64,
    ) -> Result<Vec<RequestPatchAdminVariantAggregate>, RequestPatchAdminError> {
        self.list_variants(RequestPatchAdminOwner::model(provider_id, model_id))
            .await
    }

    async fn list_variants(
        &self,
        owner: RequestPatchAdminOwner,
    ) -> Result<Vec<RequestPatchAdminVariantAggregate>, RequestPatchAdminError> {
        let channel_type = self.validate_owner_route(owner).await?;
        let database = self.mutation_runner.database();
        let variants = match owner.model_id {
            Some(model_id) => {
                RequestPatchVariantRepository::list_by_model_provider(
                    &database,
                    model_id,
                    owner.provider_id,
                )
                .await?
            }
            None => RequestPatchVariantRepository::list_by_provider(&database, owner.provider_id)
                .await?
                .into_iter()
                .filter(|aggregate| aggregate.variant.model_id.is_none())
                .collect(),
        };
        Ok(variants
            .into_iter()
            .map(|aggregate| {
                RequestPatchAdminVariantAggregate::from_persisted(aggregate, channel_type)
            })
            .collect())
    }

    pub async fn preview_variant(
        &self,
        provider_id: i64,
        model_id: Option<i64>,
        input: RequestPatchVariantInput,
        exclude_variant_id: Option<i64>,
    ) -> Result<RequestPatchAdminVariantPreview, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner {
            provider_id,
            model_id,
        };
        self.validate_owner_route(owner).await?;
        validate_owner_input(owner, &input)?;
        Ok(RequestPatchVariantRepository::preview(
            &self.mutation_runner.database(),
            &input,
            exclude_variant_id,
        )
        .await?
        .into())
    }

    #[cfg(test)]
    pub async fn create_variant(
        &self,
        provider_id: i64,
        model_id: Option<i64>,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let service = self.clone();
        super::await_cancellation_safe(async move {
            service
                .create_variant_with_actor(
                    MutationCommandActor::HistoricalFixture,
                    provider_id,
                    model_id,
                    input,
                )
                .await
        })
        .await
        .map_err(|_| RequestPatchAdminError::Internal)?
    }

    pub(crate) async fn create_variant_audited(
        &self,
        actor: &VerifiedOperationActor,
        provider_id: i64,
        model_id: Option<i64>,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::RequestPatchCreate,
                None,
                service.create_variant_with_actor(command_actor, provider_id, model_id, input),
                patch_failure,
            )
            .await
        })
        .await
        .map_err(|_| RequestPatchAdminError::Internal)?
    }

    async fn create_variant_with_actor(
        &self,
        actor: MutationCommandActor,
        provider_id: i64,
        model_id: Option<i64>,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner {
            provider_id,
            model_id,
        };
        let channel_type = self.validate_owner_route(owner).await?;
        validate_owner_input(owner, &input)?;
        let database = self.mutation_runner.database();
        let variant_id = database.id_generator().generate_id();
        let service = self.clone();
        let (aggregate, audit, changed) = self
            .run_variant_write(owner, async move {
                let (audit, previous_revision) = service
                    .prepare_patch_audit(
                        &actor,
                        owner,
                        variant_id,
                        OperationKind::RequestPatchCreate,
                        Some(&input),
                    )
                    .await?;
                let aggregate = match &audit {
                    PreparedMutationAudit::Required(audit) => {
                        RequestPatchVariantRepository::create_audited(
                            &database,
                            variant_id,
                            &input,
                            audit.clone(),
                        )
                        .await?
                    }
                    #[cfg(test)]
                    PreparedMutationAudit::HistoricalFixture => {
                        RequestPatchVariantRepository::create(&database, &input).await?
                    }
                };
                let changed = previous_revision != Some(aggregate.variant.revision);
                Ok((aggregate, audit, changed))
            })
            .await?;
        self.finish_saved_effects(owner, "create", &aggregate, &audit, changed)
            .await?;
        Ok(RequestPatchAdminVariantAggregate::from_persisted(
            aggregate,
            channel_type,
        ))
    }

    #[cfg(test)]
    pub async fn replace_variant(
        &self,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let service = self.clone();
        super::await_cancellation_safe(async move {
            service
                .replace_variant_with_actor(
                    MutationCommandActor::HistoricalFixture,
                    provider_id,
                    model_id,
                    variant_id,
                    input,
                )
                .await
        })
        .await
        .map_err(|_| RequestPatchAdminError::Internal)?
    }

    pub(crate) async fn replace_variant_audited(
        &self,
        actor: &VerifiedOperationActor,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::RequestPatchReplace,
                Some(variant_id),
                service.replace_variant_with_actor(
                    command_actor,
                    provider_id,
                    model_id,
                    variant_id,
                    input,
                ),
                patch_failure,
            )
            .await
        })
        .await
        .map_err(|_| RequestPatchAdminError::Internal)?
    }

    async fn replace_variant_with_actor(
        &self,
        actor: MutationCommandActor,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner {
            provider_id,
            model_id,
        };
        let channel_type = self.validate_owner_route(owner).await?;
        validate_owner_input(owner, &input)?;
        self.validate_variant_owner(owner, variant_id).await?;
        let database = self.mutation_runner.database();
        let service = self.clone();
        let (aggregate, audit, changed) = self
            .run_variant_write(owner, async move {
                let (audit, previous_revision) = service
                    .prepare_patch_audit(
                        &actor,
                        owner,
                        variant_id,
                        OperationKind::RequestPatchReplace,
                        Some(&input),
                    )
                    .await?;
                let aggregate = audited_repository_write!(
                    audit,
                    RequestPatchVariantRepository,
                    replace,
                    replace_audited,
                    (&database, variant_id, &input)
                )?;
                let changed = previous_revision != Some(aggregate.variant.revision);
                Ok((aggregate, audit, changed))
            })
            .await?;
        self.finish_saved_effects(owner, "update", &aggregate, &audit, changed)
            .await?;
        Ok(RequestPatchAdminVariantAggregate::from_persisted(
            aggregate,
            channel_type,
        ))
    }

    pub async fn preview_create_public_names(
        &self,
        provider_id: i64,
        model_id: Option<i64>,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner {
            provider_id,
            model_id,
        };
        self.validate_owner_route(owner).await?;
        validate_owner_input(owner, &input)?;
        Ok(RequestPatchVariantRepository::preview_create_public_names(
            &self.mutation_runner.database(),
            &input,
        )
        .await?
        .into())
    }

    pub async fn preview_replace_public_names(
        &self,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        input: RequestPatchVariantInput,
    ) -> Result<RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner {
            provider_id,
            model_id,
        };
        self.validate_owner_route(owner).await?;
        validate_owner_input(owner, &input)?;
        self.validate_variant_owner(owner, variant_id).await?;
        Ok(RequestPatchVariantRepository::preview_replace_public_names(
            &self.mutation_runner.database(),
            variant_id,
            &input,
        )
        .await?
        .into())
    }

    pub async fn preview_delete_public_names(
        &self,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
    ) -> Result<RequestPatchAdminPublicNameMutationPreview, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner {
            provider_id,
            model_id,
        };
        self.validate_owner_route(owner).await?;
        self.validate_variant_owner(owner, variant_id).await?;
        Ok(RequestPatchVariantRepository::preview_delete_public_names(
            &self.mutation_runner.database(),
            variant_id,
        )
        .await?
        .into())
    }

    #[cfg(test)]
    pub async fn apply_create(
        &self,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        input: RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let service = self.clone();
        super::await_cancellation_safe(async move {
            service
                .apply_create_with_actor(
                    MutationCommandActor::HistoricalFixture,
                    provider_id,
                    model_id,
                    variant_id,
                    input,
                    contract_version,
                    state_fingerprint,
                )
                .await
        })
        .await
        .map_err(|_| RequestPatchAdminError::Internal)?
    }

    pub(crate) async fn apply_create_audited(
        &self,
        actor: &VerifiedOperationActor,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        input: RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::RequestPatchCreate,
                Some(variant_id),
                service.apply_create_with_actor(
                    command_actor,
                    provider_id,
                    model_id,
                    variant_id,
                    input,
                    contract_version,
                    state_fingerprint,
                ),
                patch_failure,
            )
            .await
        })
        .await
        .map_err(|_| RequestPatchAdminError::Internal)?
    }

    async fn apply_create_with_actor(
        &self,
        actor: MutationCommandActor,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        input: RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner {
            provider_id,
            model_id,
        };
        let channel_type = self.validate_owner_route(owner).await?;
        validate_owner_input(owner, &input)?;
        let database = self.mutation_runner.database();
        let service = self.clone();
        let (aggregate, audit, changed) = self
            .run_variant_write(owner, async move {
                let (audit, previous_revision) = service
                    .prepare_patch_audit(
                        &actor,
                        owner,
                        variant_id,
                        OperationKind::RequestPatchCreate,
                        Some(&input),
                    )
                    .await?;
                let aggregate = audited_repository_write!(
                    audit,
                    RequestPatchVariantRepository,
                    apply_create,
                    apply_create_audited,
                    (
                        &database,
                        variant_id,
                        &input,
                        contract_version,
                        state_fingerprint
                    )
                )?;
                let changed = previous_revision != Some(aggregate.variant.revision);
                Ok((aggregate, audit, changed))
            })
            .await?;
        self.finish_saved_effects(owner, "create", &aggregate, &audit, changed)
            .await?;
        Ok(RequestPatchAdminVariantAggregate::from_persisted(
            aggregate,
            channel_type,
        ))
    }

    #[cfg(test)]
    pub async fn apply_replace(
        &self,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        input: RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let service = self.clone();
        super::await_cancellation_safe(async move {
            service
                .apply_replace_with_actor(
                    MutationCommandActor::HistoricalFixture,
                    provider_id,
                    model_id,
                    variant_id,
                    input,
                    contract_version,
                    state_fingerprint,
                )
                .await
        })
        .await
        .map_err(|_| RequestPatchAdminError::Internal)?
    }

    pub(crate) async fn apply_replace_audited(
        &self,
        actor: &VerifiedOperationActor,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        input: RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::RequestPatchReplace,
                Some(variant_id),
                service.apply_replace_with_actor(
                    command_actor,
                    provider_id,
                    model_id,
                    variant_id,
                    input,
                    contract_version,
                    state_fingerprint,
                ),
                patch_failure,
            )
            .await
        })
        .await
        .map_err(|_| RequestPatchAdminError::Internal)?
    }

    async fn apply_replace_with_actor(
        &self,
        actor: MutationCommandActor,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        input: RequestPatchVariantInput,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner {
            provider_id,
            model_id,
        };
        let channel_type = self.validate_owner_route(owner).await?;
        validate_owner_input(owner, &input)?;
        self.validate_variant_owner(owner, variant_id).await?;
        let database = self.mutation_runner.database();
        let service = self.clone();
        let (aggregate, audit, changed) = self
            .run_variant_write(owner, async move {
                let (audit, previous_revision) = service
                    .prepare_patch_audit(
                        &actor,
                        owner,
                        variant_id,
                        OperationKind::RequestPatchReplace,
                        Some(&input),
                    )
                    .await?;
                let aggregate = audited_repository_write!(
                    audit,
                    RequestPatchVariantRepository,
                    apply_replace,
                    apply_replace_audited,
                    (
                        &database,
                        variant_id,
                        &input,
                        contract_version,
                        state_fingerprint
                    )
                )?;
                let changed = previous_revision != Some(aggregate.variant.revision);
                Ok((aggregate, audit, changed))
            })
            .await?;
        self.finish_saved_effects(owner, "update", &aggregate, &audit, changed)
            .await?;
        Ok(RequestPatchAdminVariantAggregate::from_persisted(
            aggregate,
            channel_type,
        ))
    }

    #[cfg(test)]
    pub async fn apply_delete(
        &self,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let service = self.clone();
        super::await_cancellation_safe(async move {
            service
                .apply_delete_with_actor(
                    MutationCommandActor::HistoricalFixture,
                    provider_id,
                    model_id,
                    variant_id,
                    contract_version,
                    state_fingerprint,
                )
                .await
        })
        .await
        .map_err(|_| RequestPatchAdminError::Internal)?
    }

    pub(crate) async fn apply_delete_audited(
        &self,
        actor: &VerifiedOperationActor,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::RequestPatchDelete,
                Some(variant_id),
                service.apply_delete_with_actor(
                    command_actor,
                    provider_id,
                    model_id,
                    variant_id,
                    contract_version,
                    state_fingerprint,
                ),
                patch_failure,
            )
            .await
        })
        .await
        .map_err(|_| RequestPatchAdminError::Internal)?
    }

    async fn apply_delete_with_actor(
        &self,
        actor: MutationCommandActor,
        provider_id: i64,
        model_id: Option<i64>,
        variant_id: i64,
        contract_version: u16,
        state_fingerprint: LogicalPublicNameImpactFingerprint,
    ) -> Result<RequestPatchAdminVariantAggregate, RequestPatchAdminError> {
        let owner = RequestPatchAdminOwner {
            provider_id,
            model_id,
        };
        let channel_type = self.validate_owner_route(owner).await?;
        self.validate_variant_owner(owner, variant_id).await?;
        let database = self.mutation_runner.database();
        let service = self.clone();
        let (aggregate, audit, changed) = self
            .run_variant_write(owner, async move {
                let (audit, previous_revision) = service
                    .prepare_patch_audit(
                        &actor,
                        owner,
                        variant_id,
                        OperationKind::RequestPatchDelete,
                        None,
                    )
                    .await?;
                let aggregate = audited_repository_write!(
                    audit,
                    RequestPatchVariantRepository,
                    apply_soft_delete,
                    apply_soft_delete_audited,
                    (&database, variant_id, contract_version, state_fingerprint)
                )?;
                let changed = previous_revision != Some(aggregate.variant.revision);
                Ok((aggregate, audit, changed))
            })
            .await?;
        self.finish_saved_effects(owner, "delete", &aggregate, &audit, changed)
            .await?;
        Ok(RequestPatchAdminVariantAggregate::from_persisted(
            aggregate,
            channel_type,
        ))
    }

    async fn validate_owner_route(
        &self,
        owner: RequestPatchAdminOwner,
    ) -> Result<ChannelType, RequestPatchAdminError> {
        let database = self.mutation_runner.database();
        let provider =
            cyder_database::provider::ProviderRepository::get_by_id(&database, owner.provider_id)
                .await?;
        if let Some(model_id) = owner.model_id {
            let model =
                cyder_database::catalog_v2::CatalogV2Repository::get_model(&database, model_id)
                    .await
                    .map_err(|error| {
                        RequestPatchAdminError::InvalidInput(Some(error.to_string()))
                    })?;
            if model.root.provider_id != owner.provider_id {
                return Err(RequestPatchAdminError::InvalidInput(Some(format!(
                    "Model {model_id} does not belong to Provider {}",
                    owner.provider_id
                ))));
            }
        }
        Ok(provider.channel_type)
    }

    async fn validate_variant_owner(
        &self,
        owner: RequestPatchAdminOwner,
        variant_id: i64,
    ) -> Result<PersistedRequestPatchVariantAggregate, RequestPatchAdminError> {
        let aggregate =
            RequestPatchVariantRepository::get(&self.mutation_runner.database(), variant_id)
                .await?;
        validate_owner_input(owner, &input_from_aggregate(&aggregate))?;
        Ok(aggregate)
    }

    async fn prepare_patch_audit(
        &self,
        actor: &MutationCommandActor,
        owner: RequestPatchAdminOwner,
        variant_id: i64,
        kind: OperationKind,
        input: Option<&RequestPatchVariantInput>,
    ) -> Result<(PreparedMutationAudit, Option<i64>), RequestPatchAdminError> {
        let previous = if kind == OperationKind::RequestPatchCreate {
            None
        } else {
            Some(
                RequestPatchVariantRepository::get(&self.mutation_runner.database(), variant_id)
                    .await?
                    .variant
                    .revision,
            )
        };
        let revision = previous
            .map_or(Some(0), |value| value.checked_add(1))
            .ok_or(RequestPatchAdminError::Internal)?;
        let audit = actor
            .prepare(
                &self.mutation_runner,
                kind,
                OperationTarget::RequestPatch {
                    provider_id: owner.provider_id,
                    model_id: owner.model_id,
                    id: variant_id,
                },
                AuditSummary::Patch {
                    rule_count: u32::try_from(input.map_or(0, |value| value.rules.len()))
                        .map_err(|_| RequestPatchAdminError::Internal)?,
                    public_name_count: u32::from(input.is_some_and(|value| value.suffix.is_some())),
                },
                Some(revision),
                OperationLinks::default(),
            )
            .map_err(|_| RequestPatchAdminError::Internal)?;
        Ok((audit, previous))
    }

    async fn finish_saved_effects(
        &self,
        owner: RequestPatchAdminOwner,
        action: &'static str,
        aggregate: &PersistedRequestPatchVariantAggregate,
        audit: &PreparedMutationAudit,
        changed: bool,
    ) -> Result<(), RequestPatchAdminError> {
        if !changed {
            return Ok(());
        }
        let report = self.run_saved_effects(owner, action, aggregate).await;
        audit
            .record_sync(&self.mutation_runner, !report.has_catalog_failures())
            .await;
        if report.has_catalog_failures() {
            return Err(RequestPatchAdminError::RuntimeSync {
                receipt: RequestPatchAdminCommitReceipt {
                    resource_kind: "request_patch_variant",
                    resource_id: aggregate.variant.id,
                    revision: Some(aggregate.variant.revision),
                },
            });
        }
        Ok(())
    }

    async fn run_saved_effects(
        &self,
        owner: RequestPatchAdminOwner,
        action: &'static str,
        aggregate: &PersistedRequestPatchVariantAggregate,
    ) -> AdminMutationReport {
        let mut fields = owner.fields();
        fields.push(AdminMutationEventField::new(
            "request_contract",
            format!("{:?}", aggregate.variant.request_contract),
        ));
        fields.push(AdminMutationEventField::new(
            "variant_id",
            aggregate.variant.id,
        ));
        fields.push(AdminMutationEventField::new(
            "rule_count",
            aggregate.rules.len(),
        ));
        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(owner.invalidation()),
            AdminMutationEffect::event(AdminMutationEvent::with_fields(
                request_patch_event_name(owner, action),
                fields,
            )),
        ])
        .await
    }

    async fn run_variant_write<F>(
        &self,
        owner: RequestPatchAdminOwner,
        operation: F,
    ) -> Result<
        (
            PersistedRequestPatchVariantAggregate,
            PreparedMutationAudit,
            bool,
        ),
        RequestPatchAdminError,
    >
    where
        F: std::future::Future<
                Output = Result<
                    (
                        PersistedRequestPatchVariantAggregate,
                        PreparedMutationAudit,
                        bool,
                    ),
                    RequestPatchAdminError,
                >,
            > + Send
            + 'static,
    {
        let committed_audit = Arc::new(std::sync::Mutex::new(None::<PreparedMutationAudit>));
        let retained = committed_audit.clone();
        let outcome = self
            .mutation_runner
            .run_models_catalog_write(
                owner.catalog_writer(),
                async move {
                    let value = operation.await?;
                    if value.2 {
                        *retained.lock().expect("patch audit receipt lock") = Some(value.1.clone());
                    }
                    Ok::<_, RequestPatchAdminError>(value)
                },
                |(_, _, changed)| *changed,
                |(aggregate, _, _)| {
                    ModelsCatalogCommittedResource::new(
                        "request_patch_variant",
                        aggregate.variant.id,
                        Some(aggregate.variant.revision),
                    )
                },
            )
            .await;
        if matches!(&outcome, Err(AdminCatalogWriteError::RuntimeSync { .. })) {
            let audit = committed_audit
                .lock()
                .expect("patch audit receipt lock")
                .take();
            if let Some(audit) = audit {
                audit.record_sync(&self.mutation_runner, false).await;
            }
        }
        outcome.map_err(|error| match error {
            AdminCatalogWriteError::Operation(error) => error,
            AdminCatalogWriteError::RuntimeSync {
                committed_resource, ..
            } => RequestPatchAdminError::RuntimeSync {
                receipt: RequestPatchAdminCommitReceipt {
                    resource_kind: committed_resource.resource_kind,
                    resource_id: committed_resource.resource_id,
                    revision: committed_resource.revision,
                },
            },
            AdminCatalogWriteError::Internal(_) => RequestPatchAdminError::Internal,
        })
    }

    async fn run_post_commit_effects(
        &self,
        effects: Vec<AdminMutationEffect>,
    ) -> AdminMutationReport {
        self.mutation_runner.execute(&effects).await
    }
}

fn input_from_aggregate(
    aggregate: &PersistedRequestPatchVariantAggregate,
) -> RequestPatchVariantInput {
    RequestPatchVariantInput {
        provider_id: aggregate.variant.provider_id,
        request_contract: aggregate.variant.request_contract,
        model_id: aggregate.variant.model_id,
        suffix: aggregate.variant.current_suffix.clone(),
        enabled: aggregate.variant.is_enabled,
        expose_in_models: aggregate.variant.expose_in_models,
        rules: Vec::new(),
    }
}

fn validate_owner_input(
    owner: RequestPatchAdminOwner,
    input: &RequestPatchVariantInput,
) -> Result<(), RequestPatchAdminError> {
    if input.provider_id != owner.provider_id || input.model_id != owner.model_id {
        return Err(RequestPatchAdminError::InvalidInput(Some(
            "Request Patch Variant owner does not match route".to_string(),
        )));
    }
    if !input.request_contract.accepts_patch() {
        return Err(RequestPatchAdminError::InvalidInput(Some(
            "Request Patch Variant must use a generation request contract".to_string(),
        )));
    }
    Ok(())
}

fn request_patch_event_name(owner: RequestPatchAdminOwner, action: &'static str) -> &'static str {
    match (owner.model_id, action) {
        (None, "create") => "manager.provider_request_patch_variant_created",
        (None, "update") => "manager.provider_request_patch_variant_updated",
        (None, "delete") => "manager.provider_request_patch_variant_deleted",
        (Some(_), "create") => "manager.model_request_patch_variant_created",
        (Some(_), "update") => "manager.model_request_patch_variant_updated",
        (Some(_), "delete") => "manager.model_request_patch_variant_deleted",
        _ => unreachable!("unsupported Request Patch Variant event action"),
    }
}

#[cfg(test)]
mod tests;

fn patch_failure(
    error: &RequestPatchAdminError,
) -> Option<cyder_domain::operation_audit::OperationResult> {
    use cyder_domain::operation_audit::OperationResult;
    match error {
        RequestPatchAdminError::Persistence(error)
        | RequestPatchAdminError::Mutation(RequestPatchMutationError::Persistence(error)) => {
            super::audit::persistence_failure(error)
        }
        RequestPatchAdminError::Mutation(RequestPatchMutationError::PublicName(error)) => {
            super::audit::public_name_failure(error)
        }
        RequestPatchAdminError::Mutation(RequestPatchMutationError::PreviewRequired { .. })
        | RequestPatchAdminError::InvalidInput(_) => Some(OperationResult::InvalidInput),
        RequestPatchAdminError::RuntimeSync { .. } | RequestPatchAdminError::Internal => None,
    }
}
