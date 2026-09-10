use std::{collections::BTreeSet, future::Future, sync::Arc};

use cyder_database::{
    api_key::ApiKeyRepository,
    error::PersistenceError,
    logical_model_lifecycle::{
        LifecycleApplyResult, LifecyclePreview, LifecycleRepositoryError,
        LogicalModelLifecycleRepository, QuickPublishRepositoryOutcome,
    },
};
use cyder_domain::logical_model::lifecycle::{
    LifecycleApplyReceipt, LifecycleDependentKind, LifecycleOperation, LifecycleRoot,
    LifecycleRootKind, LifecycleStateFingerprint,
};
use serde::Serialize;

use crate::service::catalog::{
    ApiKeyAclMutationTarget, CatalogSyncStage, ModelsCatalogCommittedResource,
};

use super::{
    await_cancellation_safe,
    event::{AdminMutationEvent, AdminMutationEventField},
    mutation::{
        AdminCatalogInvalidation, AdminModelCacheName, AdminModelsCatalogWriter,
        AdminMutationEffect, AdminMutationRunner,
    },
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LifecycleAdminCommitReceipt {
    QuickPublish {
        logical_model_id: i64,
        revision: i64,
        committed_at: i64,
    },
    Lifecycle {
        #[serde(flatten)]
        receipt: LifecycleApplyReceipt,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "component", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LifecycleRuntimeSyncFailure {
    ModelsCatalog {
        stage: CatalogSyncStage,
    },
    ApiKeyAcl {
        api_key_id: i64,
        stage: CatalogSyncStage,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum LifecycleAdminError {
    #[error(transparent)]
    Repository(#[from] LifecycleRepositoryError),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("lifecycle mutation was committed, but runtime synchronization failed")]
    RuntimeSync {
        receipt: LifecycleAdminCommitReceipt,
        failures: Vec<LifecycleRuntimeSyncFailure>,
    },
    #[error("lifecycle administration task failed")]
    Internal,
}

#[derive(Clone)]
pub struct LifecycleAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl LifecycleAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn quick_publish(
        &self,
        target_model_id: i64,
        requested_name: Option<String>,
    ) -> Result<QuickPublishRepositoryOutcome, LifecycleAdminError> {
        let runner = Arc::clone(&self.mutation_runner);
        await_cancellation_safe(async move {
            quick_publish_owned(runner, target_model_id, requested_name).await
        })
        .await
        .map_err(|_| LifecycleAdminError::Internal)?
    }

    pub async fn preview_target_switch(
        &self,
        logical_model_id: i64,
        target_model_id: i64,
        expected_revision: i64,
    ) -> Result<LifecyclePreview, LifecycleAdminError> {
        Ok(LogicalModelLifecycleRepository::preview_target_switch(
            &self.mutation_runner.database(),
            logical_model_id,
            target_model_id,
            expected_revision,
        )
        .await?)
    }

    pub async fn apply_target_switch(
        &self,
        logical_model_id: i64,
        target_model_id: i64,
        expected_revision: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
    ) -> Result<LifecycleApplyResult, LifecycleAdminError> {
        let runner = Arc::clone(&self.mutation_runner);
        await_cancellation_safe(async move {
            let _lifecycle_acl_guard = runner.catalog().begin_lifecycle_acl_coordination().await;
            let database = runner.database();
            let preview = LogicalModelLifecycleRepository::preview_target_switch_for_apply(
                &database,
                logical_model_id,
                target_model_id,
                expected_revision,
            )
            .await?;
            run_lifecycle_apply_owned(
                runner,
                AdminModelsCatalogWriter::LogicalModel { logical_model_id },
                preview,
                LogicalModelLifecycleRepository::apply_target_switch(
                    &database,
                    logical_model_id,
                    target_model_id,
                    expected_revision,
                    contract_version,
                    state_fingerprint,
                ),
            )
            .await
        })
        .await
        .map_err(|_| LifecycleAdminError::Internal)?
    }

    pub async fn preview_delete_logical_model(
        &self,
        logical_model_id: i64,
    ) -> Result<LifecyclePreview, LifecycleAdminError> {
        Ok(
            LogicalModelLifecycleRepository::preview_delete_logical_model(
                &self.mutation_runner.database(),
                logical_model_id,
            )
            .await?,
        )
    }

    pub async fn apply_delete_logical_model(
        &self,
        logical_model_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
    ) -> Result<LifecycleApplyResult, LifecycleAdminError> {
        let runner = Arc::clone(&self.mutation_runner);
        await_cancellation_safe(async move {
            let _lifecycle_acl_guard = runner.catalog().begin_lifecycle_acl_coordination().await;
            let database = runner.database();
            let preview = LogicalModelLifecycleRepository::preview_delete_logical_model(
                &database,
                logical_model_id,
            )
            .await?;
            run_lifecycle_apply_owned(
                runner,
                AdminModelsCatalogWriter::LogicalModel { logical_model_id },
                preview,
                LogicalModelLifecycleRepository::apply_delete_logical_model(
                    &database,
                    logical_model_id,
                    contract_version,
                    state_fingerprint,
                ),
            )
            .await
        })
        .await
        .map_err(|_| LifecycleAdminError::Internal)?
    }

    pub async fn preview_delete_model(
        &self,
        model_id: i64,
    ) -> Result<LifecyclePreview, LifecycleAdminError> {
        Ok(LogicalModelLifecycleRepository::preview_delete_model(
            &self.mutation_runner.database(),
            model_id,
        )
        .await?)
    }

    pub async fn apply_delete_model(
        &self,
        model_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
    ) -> Result<LifecycleApplyResult, LifecycleAdminError> {
        let runner = Arc::clone(&self.mutation_runner);
        await_cancellation_safe(async move {
            let _lifecycle_acl_guard = runner.catalog().begin_lifecycle_acl_coordination().await;
            let database = runner.database();
            let preview =
                LogicalModelLifecycleRepository::preview_delete_model(&database, model_id).await?;
            run_lifecycle_apply_owned(
                runner,
                AdminModelsCatalogWriter::Model { model_id },
                preview,
                LogicalModelLifecycleRepository::apply_delete_model(
                    &database,
                    model_id,
                    contract_version,
                    state_fingerprint,
                ),
            )
            .await
        })
        .await
        .map_err(|_| LifecycleAdminError::Internal)?
    }

    pub async fn preview_delete_provider(
        &self,
        provider_id: i64,
    ) -> Result<LifecyclePreview, LifecycleAdminError> {
        Ok(LogicalModelLifecycleRepository::preview_delete_provider(
            &self.mutation_runner.database(),
            provider_id,
        )
        .await?)
    }

    pub async fn apply_delete_provider(
        &self,
        provider_id: i64,
        contract_version: u16,
        state_fingerprint: LifecycleStateFingerprint,
    ) -> Result<LifecycleApplyResult, LifecycleAdminError> {
        let runner = Arc::clone(&self.mutation_runner);
        await_cancellation_safe(async move {
            let _lifecycle_acl_guard = runner.catalog().begin_lifecycle_acl_coordination().await;
            let database = runner.database();
            let preview =
                LogicalModelLifecycleRepository::preview_delete_provider(&database, provider_id)
                    .await?;
            run_lifecycle_apply_owned(
                runner,
                AdminModelsCatalogWriter::Provider { provider_id },
                preview,
                LogicalModelLifecycleRepository::apply_delete_provider(
                    &database,
                    provider_id,
                    contract_version,
                    state_fingerprint,
                ),
            )
            .await
        })
        .await
        .map_err(|_| LifecycleAdminError::Internal)?
    }
}

async fn quick_publish_owned(
    runner: Arc<AdminMutationRunner>,
    target_model_id: i64,
    requested_name: Option<String>,
) -> Result<QuickPublishRepositoryOutcome, LifecycleAdminError> {
    let catalog = runner.catalog();
    let fence = runner
        .begin_models_catalog_mutation(AdminModelsCatalogWriter::LogicalModelCreate)
        .await;
    let outcome = match LogicalModelLifecycleRepository::quick_publish(
        &runner.database(),
        target_model_id,
        requested_name,
    )
    .await
    {
        Ok(outcome) => outcome,
        Err(error) => {
            recover_models_uncommitted(&catalog, fence, LifecycleOperation::QuickPublish).await;
            return Err(error.into());
        }
    };
    let QuickPublishRepositoryOutcome::Created { logical_model } = &outcome else {
        catalog.finish_models_catalog_mutation_noop(fence).await;
        return Ok(outcome);
    };
    let receipt = LifecycleAdminCommitReceipt::QuickPublish {
        logical_model_id: logical_model.id,
        revision: logical_model.revision,
        committed_at: logical_model.updated_at,
    };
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
    let _ = runner
        .execute(&[AdminMutationEffect::event(quick_publish_mutation_event(
            logical_model.id,
            logical_model.revision,
        ))])
        .await;
    if let Err(error) = sync_result {
        return Err(LifecycleAdminError::RuntimeSync {
            receipt,
            failures: vec![LifecycleRuntimeSyncFailure::ModelsCatalog { stage: error.stage }],
        });
    }
    Ok(outcome)
}

async fn run_lifecycle_apply_owned<F>(
    runner: Arc<AdminMutationRunner>,
    writer: AdminModelsCatalogWriter,
    preview: LifecyclePreview,
    operation: F,
) -> Result<LifecycleApplyResult, LifecycleAdminError>
where
    F: Future<Output = Result<LifecycleApplyResult, LifecycleRepositoryError>> + Send,
{
    let operation_kind = preview.projection.operation();
    let acl_targets = prefetch_acl_targets(&runner, &preview).await?;
    let catalog = runner.catalog();
    let models_fence = runner.begin_models_catalog_mutation(writer).await;
    let acl_fences = match catalog.begin_api_key_acl_mutations(acl_targets).await {
        Ok(fences) => fences,
        Err(_) => {
            recover_models_uncommitted(&catalog, models_fence, operation_kind).await;
            return Err(LifecycleAdminError::Internal);
        }
    };
    let result = match operation.await {
        Ok(result) => result,
        Err(error) => {
            recover_acl_uncommitted(&catalog, acl_fences, operation_kind).await;
            recover_models_uncommitted(&catalog, models_fence, operation_kind).await;
            return Err(error.into());
        }
    };
    if !result.changed {
        catalog.finish_api_key_acl_mutations_noop(acl_fences).await;
        catalog
            .finish_models_catalog_mutation_noop(models_fence)
            .await;
        return Ok(result);
    }

    let committed_resource = committed_resource(&result.receipt);
    let prepared_models = catalog
        .prepare_models_catalog_mutation_committed(committed_resource)
        .await;
    let acl_failures = catalog
        .finish_api_key_acl_mutations_committed(acl_fences, result.receipt.committed_at)
        .await;
    let models_sync = catalog
        .finish_prepared_models_catalog_mutation(models_fence, prepared_models)
        .await;

    let mut effects = lifecycle_invalidation_effects(&preview);
    effects.push(AdminMutationEffect::event(lifecycle_mutation_event(
        &preview,
        &result.receipt,
    )));
    let _ = runner.execute(&effects).await;

    let mut failures = Vec::with_capacity(acl_failures.len() + usize::from(models_sync.is_err()));
    if let Err(error) = models_sync {
        failures.push(LifecycleRuntimeSyncFailure::ModelsCatalog { stage: error.stage });
    }
    failures.extend(acl_failures.into_iter().map(|failure| {
        LifecycleRuntimeSyncFailure::ApiKeyAcl {
            api_key_id: failure.api_key_id,
            stage: failure.error.stage,
        }
    }));
    if !failures.is_empty() {
        return Err(LifecycleAdminError::RuntimeSync {
            receipt: LifecycleAdminCommitReceipt::Lifecycle {
                receipt: result.receipt.clone(),
            },
            failures,
        });
    }
    Ok(result)
}

async fn prefetch_acl_targets(
    runner: &AdminMutationRunner,
    preview: &LifecyclePreview,
) -> Result<Vec<ApiKeyAclMutationTarget>, LifecycleAdminError> {
    let mut targets = Vec::with_capacity(preview.projection.api_keys().len());
    for api_key in preview.projection.api_keys() {
        match ApiKeyRepository::get_by_id(&runner.database(), api_key.id).await {
            Ok(value) => targets.push(ApiKeyAclMutationTarget {
                api_key_id: value.id,
                api_key_hash: value.api_key_hash,
            }),
            Err(PersistenceError::NotFound(_)) => {
                return Err(LifecycleRepositoryError::LifecycleStateConflict {
                    operation: preview.projection.operation(),
                    root: preview.projection.root().clone(),
                }
                .into());
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(targets)
}

async fn recover_acl_uncommitted(
    catalog: &crate::service::catalog::CatalogService,
    fences: crate::service::catalog::ApiKeyAclMutationFenceSet,
    operation: LifecycleOperation,
) {
    for failure in catalog
        .finish_api_key_acl_mutations_uncommitted(fences)
        .await
    {
        crate::warn_event!(
            "cache.lifecycle_acl_uncommitted_recovery_failed",
            operation = operation_name(operation),
            api_key_id = failure.api_key_id,
            failure_stage = failure.error.stage.as_str(),
        );
    }
}

async fn recover_models_uncommitted(
    catalog: &crate::service::catalog::CatalogService,
    fence: crate::service::catalog::ModelsCatalogMutationFence,
    operation: LifecycleOperation,
) {
    if let Err(error) = catalog
        .finish_models_catalog_mutation_uncommitted(fence)
        .await
    {
        crate::warn_event!(
            "cache.lifecycle_models_uncommitted_recovery_failed",
            operation = operation_name(operation),
            failure_stage = error.stage.as_str(),
        );
    }
}

fn committed_resource(receipt: &LifecycleApplyReceipt) -> ModelsCatalogCommittedResource {
    let resource_kind = match receipt.root.kind {
        LifecycleRootKind::LogicalModel => "logical_model",
        LifecycleRootKind::Model => "model",
        LifecycleRootKind::Provider => "provider",
    };
    ModelsCatalogCommittedResource::new(
        resource_kind,
        receipt.root.id,
        receipt.resulting_logical_revision,
    )
}

fn lifecycle_invalidation_effects(preview: &LifecyclePreview) -> Vec<AdminMutationEffect> {
    let projection = &preview.projection;
    let provider_keys = projection
        .providers()
        .iter()
        .map(|provider| (provider.id, provider.provider_key.as_str()))
        .collect::<std::collections::BTreeMap<_, _>>();
    let mut effects = Vec::new();
    for provider in projection.providers() {
        effects.push(AdminMutationEffect::catalog_invalidation(
            AdminCatalogInvalidation::Provider {
                id: provider.id,
                key: Some(provider.provider_key.clone()),
            },
        ));
    }
    for model in projection.physical_models() {
        let name = provider_keys.get(&model.provider_id).map(|provider_key| {
            AdminModelCacheName::new((*provider_key).to_string(), model.model_name.clone())
        });
        effects.push(AdminMutationEffect::catalog_invalidation(
            AdminCatalogInvalidation::Model {
                id: model.id,
                name,
                previous_name: None,
            },
        ));
    }

    let mut provider_api_key_owners = BTreeSet::new();
    let mut patch_sources = BTreeSet::new();
    let mut patch_models = BTreeSet::new();
    let mut rate_cards = BTreeSet::new();
    for dependent in projection.dependents() {
        match dependent.kind {
            LifecycleDependentKind::ProviderCredential => {
                provider_api_key_owners.insert(dependent.owner_id);
            }
            LifecycleDependentKind::RequestPatchVariant => {
                patch_sources.insert(dependent.owner_id);
                if let Some(model_id) = dependent.related_id {
                    patch_models.insert(model_id);
                }
            }
            LifecycleDependentKind::ModelRateCardReference => {
                if let Some(rate_card_id) = dependent.related_id {
                    rate_cards.insert(rate_card_id);
                }
            }
            LifecycleDependentKind::ProviderSource | LifecycleDependentKind::RequestPatchRule => {}
        }
    }
    effects.extend(provider_api_key_owners.into_iter().map(|provider_id| {
        AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::ProviderApiKeys {
            provider_id,
        })
    }));
    effects.extend(patch_sources.into_iter().map(|source_id| {
        AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::RequestPatchSource {
            source_id,
        })
    }));
    effects.extend(patch_models.into_iter().map(|model_id| {
        AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::RequestPatchModel {
            model_id,
        })
    }));
    effects.extend(rate_cards.into_iter().map(|rate_card_id| {
        AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::RateCardTimeline {
            rate_card_id,
        })
    }));
    effects
}

fn quick_publish_mutation_event(logical_model_id: i64, revision: i64) -> AdminMutationEvent {
    AdminMutationEvent::with_fields(
        "manager.logical_model_quick_published",
        [
            AdminMutationEventField::new(
                "operation",
                operation_name(LifecycleOperation::QuickPublish),
            ),
            AdminMutationEventField::new("root_kind", "logical_model"),
            AdminMutationEventField::new("root_id", logical_model_id),
            AdminMutationEventField::new("resulting_revision", revision),
            AdminMutationEventField::new("provider_count", 0),
            AdminMutationEventField::new("model_count", 1),
            AdminMutationEventField::new("logical_model_count", 1),
            AdminMutationEventField::new("acl_rule_count", 0),
            AdminMutationEventField::new("api_key_count", 0),
            AdminMutationEventField::new("dependent_count", 0),
            AdminMutationEventField::new("stage", "committed"),
        ],
    )
}

fn lifecycle_mutation_event(
    preview: &LifecyclePreview,
    receipt: &LifecycleApplyReceipt,
) -> AdminMutationEvent {
    let projection = &preview.projection;
    let event_name = match receipt.operation {
        LifecycleOperation::TargetSwitch => "manager.logical_model_target_switched",
        LifecycleOperation::DeleteLogicalModel => "manager.logical_model_lifecycle_deleted",
        LifecycleOperation::DeleteModel => "manager.model_lifecycle_deleted",
        LifecycleOperation::DeleteProvider => "manager.provider_lifecycle_deleted",
        LifecycleOperation::QuickPublish => {
            unreachable!("quick publish uses its dedicated event contract")
        }
    };
    let old_revision = projection
        .logical_models()
        .iter()
        .find(|logical| logical.id == receipt.root.id)
        .map(|logical| logical.revision);
    let mut fields = vec![
        AdminMutationEventField::new("operation", operation_name(receipt.operation)),
        AdminMutationEventField::new("root_kind", root_kind_name(receipt.root.clone())),
        AdminMutationEventField::new("root_id", receipt.root.id),
        AdminMutationEventField::new("provider_count", projection.providers().len()),
        AdminMutationEventField::new("model_count", projection.physical_models().len()),
        AdminMutationEventField::new("logical_model_count", projection.logical_models().len()),
        AdminMutationEventField::new("acl_rule_count", projection.acl_rule_count()),
        AdminMutationEventField::new(
            "enabled_acl_rule_count",
            projection.enabled_acl_rule_count(),
        ),
        AdminMutationEventField::new("api_key_count", projection.affected_api_key_count()),
        AdminMutationEventField::new("dependent_count", projection.dependents().len()),
        AdminMutationEventField::new("stage", "committed"),
    ];
    fields.extend(AdminMutationEventField::optional(
        "old_revision",
        old_revision,
    ));
    fields.extend(AdminMutationEventField::optional(
        "resulting_revision",
        receipt.resulting_logical_revision,
    ));
    AdminMutationEvent::with_fields(event_name, fields)
}

const fn operation_name(operation: LifecycleOperation) -> &'static str {
    match operation {
        LifecycleOperation::QuickPublish => "QUICK_PUBLISH",
        LifecycleOperation::TargetSwitch => "TARGET_SWITCH",
        LifecycleOperation::DeleteLogicalModel => "DELETE_LOGICAL_MODEL",
        LifecycleOperation::DeleteModel => "DELETE_MODEL",
        LifecycleOperation::DeleteProvider => "DELETE_PROVIDER",
    }
}

const fn root_kind_name(root: LifecycleRoot) -> &'static str {
    match root.kind {
        LifecycleRootKind::LogicalModel => "LOGICAL_MODEL",
        LifecycleRootKind::Model => "MODEL",
        LifecycleRootKind::Provider => "PROVIDER",
    }
}

#[cfg(test)]
mod tests;
