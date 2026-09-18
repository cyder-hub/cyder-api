use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

use serde::Serialize;

use crate::service::cache::types::{CacheModel, CacheProvider};
use cyder_database::{
    error::PersistenceError, model::UpdateModelData, rate_card::RateCardV1Repository,
    request_patch::RequestPatchVariantRepository,
};
use cyder_domain::{
    enums::{BillingMode, ModelKind},
    model::{Model, ModelSummaryItem},
    provider::Provider,
};

use super::{
    event::{AdminMutationEvent, AdminMutationEventField},
    mutation::{
        AdminCatalogInvalidation, AdminCatalogWriteError, AdminModelCacheName,
        AdminModelsCatalogWriter, AdminMutationEffect, AdminMutationRunner,
    },
    rate_card::project_summary,
};

mod query;
pub use query::*;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelAdminCommitReceipt {
    pub resource_kind: &'static str,
    pub resource_id: i64,
    pub revision: Option<i64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ModelAdminError {
    #[error("Model persistence operation failed")]
    Persistence(#[from] PersistenceError),
    #[error("Model {model_id} is still referenced by active Logical Models")]
    LogicalModelReferences {
        model_id: i64,
        logical_model_ids: Vec<i64>,
    },
    #[error("Model administration invariant failed")]
    Invariant(Option<String>),
    #[error("Model mutation committed but Models Catalog synchronization failed")]
    RuntimeSync { receipt: ModelAdminCommitReceipt },
    #[error("Model administration task failed")]
    Internal,
}

#[derive(Debug, Serialize)]
pub struct ModelDetail {
    pub model: Model,
    pub request_patch_variants: Vec<cyder_database::request_patch::RequestPatchVariantAggregate>,
}

#[derive(Debug, Clone)]
pub struct CreateModelInput {
    pub provider_id: i64,
    pub public_name: String,
    pub upstream_model_name: Option<String>,
    pub model_kind: ModelKind,
    pub billing_mode: BillingMode,
    pub is_enabled: bool,
}

#[derive(Debug, Clone)]
pub struct UpdateModelInput {
    pub expected_revision: i64,
    pub public_name: String,
    pub upstream_model_name: String,
    pub billing_mode: BillingMode,
    pub is_enabled: bool,
    pub direct_access_enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModelRateCardWarning {
    NoEffectiveVersion,
    ArchivedBinding,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelRateCardMutationResult {
    pub model_id: i64,
    pub revision: i64,
    pub current_rate_card_id: Option<i64>,
    pub warnings: Vec<ModelRateCardWarning>,
    pub rate_card: Option<crate::service::admin::rate_card::RateCardSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelRateCardSummary {
    pub rate_card_id: i64,
    pub model_revision: i64,
    pub name: String,
    pub currency_code: String,
    pub state: crate::service::admin::rate_card::CardState,
    pub current_version: Option<crate::service::admin::rate_card::RateCardVersionSummary>,
    pub next_future_version: Option<crate::service::admin::rate_card::RateCardVersionSummary>,
    pub warnings: Vec<crate::service::admin::rate_card::RateCardWarning>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModelBillingReadiness {
    Free,
    MeteredReady,
    RateCardNotReady,
    FxNotReady,
}

pub const fn project_model_billing_readiness(
    billing_mode: BillingMode,
    rate_card_ready: bool,
    global_fx_ready: bool,
) -> ModelBillingReadiness {
    match (billing_mode, rate_card_ready, global_fx_ready) {
        (BillingMode::Free, _, _) => ModelBillingReadiness::Free,
        (BillingMode::Metered, false, _) => ModelBillingReadiness::RateCardNotReady,
        (BillingMode::Metered, true, false) => ModelBillingReadiness::FxNotReady,
        (BillingMode::Metered, true, true) => ModelBillingReadiness::MeteredReady,
    }
}

pub const MODEL_RATE_CARD_SUMMARY_QUERY_COUNT: usize = 7;

pub struct ModelAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl ModelAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn create_model(&self, input: CreateModelInput) -> Result<Model, ModelAdminError> {
        let database = self.mutation_runner.database();
        let provider_id = input.provider_id;
        let created = self
            .run_catalog_write(
                AdminModelsCatalogWriter::ModelCreate { provider_id },
                async move {
                    Ok(cyder_database::model::ModelRepository::create(
                        &database,
                        provider_id,
                        &input.public_name,
                        input.upstream_model_name.as_deref(),
                        input.model_kind,
                        input.billing_mode,
                        input.is_enabled,
                    )
                    .await?)
                },
                |_| true,
                move |model| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "model",
                        model.id,
                        Some(model.revision),
                    )
                },
            )
            .await?;
        let provider = cyder_database::provider::ProviderRepository::get_by_id(
            &self.mutation_runner.database(),
            provider_id,
        )
        .await?;
        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Model {
                id: created.id,
                name: Some(model_cache_name(&provider.provider, &created.model_name)),
                previous_name: None,
            }),
            AdminMutationEffect::event(model_mutation_event("create", &created)),
        ])
        .await;
        Ok(created)
    }

    pub async fn list_models(&self) -> Result<Vec<Model>, ModelAdminError> {
        Ok(
            cyder_database::model::ModelRepository::list_all(&self.mutation_runner.database())
                .await?,
        )
    }

    pub async fn list_model_summaries(&self) -> Result<Vec<ModelSummaryItem>, ModelAdminError> {
        Ok(
            cyder_database::model::ModelRepository::list_summary(&self.mutation_runner.database())
                .await?,
        )
    }

    pub async fn get_model_detail(&self, model_id: i64) -> Result<ModelDetail, ModelAdminError> {
        let detail = cyder_database::model::ModelRepository::get_detail_by_id(
            &self.mutation_runner.database(),
            model_id,
        )
        .await?;
        Ok(ModelDetail {
            model: detail.model,
            request_patch_variants: detail.request_patch_variants,
        })
    }

    pub async fn list_models_by_provider_id(
        &self,
        provider_id: i64,
    ) -> Result<Vec<Model>, ModelAdminError> {
        Ok(cyder_database::model::ModelRepository::list_by_provider_id(
            &self.mutation_runner.database(),
            provider_id,
        )
        .await?)
    }

    pub async fn explain_model_channel(
        &self,
        model_id: i64,
    ) -> Result<ModelChannelSummary, ModelAdminError> {
        let database = self.mutation_runner.database();
        let model = cyder_database::model::ModelVersionedRepository::get(&database, model_id)
            .await
            .map_err(|error| ModelAdminError::Invariant(Some(error.to_string())))?;
        let provider = cyder_database::provider::ProviderVersionedRepository::get(
            &database,
            model.root.provider_id,
        )
        .await
        .map_err(|error| ModelAdminError::Invariant(Some(error.to_string())))?;
        let variants =
            RequestPatchVariantRepository::list_by_provider(&database, model.root.provider_id)
                .await?
                .into_iter()
                .map(crate::service::cache::types::catalog_request_patch_variant)
                .collect::<Vec<_>>();
        Ok(build_model_channel_summary(
            &CacheProvider::from(&provider),
            &CacheModel::from_versioned(&model),
            &variants,
        ))
    }

    pub async fn load_rate_card_summaries(
        &self,
        model_ids: &[i64],
    ) -> Result<HashMap<i64, ModelRateCardSummary>, ModelAdminError> {
        if model_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let database = self.mutation_runner.database();
        let requested = model_ids.iter().copied().collect::<BTreeSet<_>>();
        let models = cyder_database::model::ModelVersionedRepository::list(&database)
            .await
            .map_err(|error| ModelAdminError::Invariant(Some(error.to_string())))?;
        let cards = RateCardV1Repository::list(&database)
            .await
            .map_err(|error| ModelAdminError::Invariant(Some(error.to_string())))?
            .into_iter()
            .map(|aggregate| (aggregate.root.id, aggregate))
            .collect::<BTreeMap<_, _>>();
        let now = chrono::Utc::now().timestamp_millis().max(0);
        models
            .into_iter()
            .filter(|model| requested.contains(&model.root.id))
            .filter_map(|model| {
                model
                    .root
                    .current_rate_card_id
                    .map(|rate_card_id| (model, rate_card_id))
            })
            .map(|(model, rate_card_id)| {
                let aggregate = cards.get(&rate_card_id).ok_or_else(|| {
                    ModelAdminError::Invariant(Some(format!(
                        "Rate Card {rate_card_id} bound to Model {} was not loaded",
                        model.root.id
                    )))
                })?;
                let summary = project_summary(aggregate, 0, now);
                Ok((
                    model.root.id,
                    ModelRateCardSummary {
                        rate_card_id: summary.id,
                        model_revision: model.root.revision,
                        name: summary.name,
                        currency_code: summary.currency_code,
                        state: summary.state,
                        current_version: summary.current_version,
                        next_future_version: summary.next_future_version,
                        warnings: summary.warnings,
                    },
                ))
            })
            .collect()
    }

    pub async fn update_model(
        &self,
        id: i64,
        input: UpdateModelInput,
    ) -> Result<Model, ModelAdminError> {
        let database = self.mutation_runner.database();
        let (existing, provider, updated) = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Model { model_id: id },
                async move {
                    let existing =
                        cyder_database::model::ModelRepository::get_by_id(&database, id).await?;
                    if existing.revision != input.expected_revision {
                        return Err(ModelAdminError::Invariant(Some(
                            "Model revision conflict".to_string(),
                        )));
                    }
                    let provider = cyder_database::provider::ProviderRepository::get_by_id(
                        &database,
                        existing.provider_id,
                    )
                    .await?;
                    let updated = cyder_database::model::ModelRepository::update(
                        &database,
                        id,
                        &UpdateModelData {
                            model_name: Some(input.public_name),
                            real_model_name: Some(Some(input.upstream_model_name)),
                            billing_mode: Some(input.billing_mode),
                            is_enabled: Some(input.is_enabled),
                            is_direct_access_enabled: Some(input.direct_access_enabled),
                        },
                    )
                    .await?;
                    Ok((existing, provider, updated))
                },
                |_| true,
                move |(_, _, model)| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "model",
                        id,
                        Some(model.revision),
                    )
                },
            )
            .await?;
        let previous_name = (existing.model_name != updated.model_name)
            .then(|| model_cache_name(&provider.provider, &existing.model_name));
        self.run_post_commit_effects(vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Model {
                id: updated.id,
                name: Some(model_cache_name(&provider.provider, &updated.model_name)),
                previous_name,
            }),
            AdminMutationEffect::event(model_mutation_event("update", &updated)),
        ])
        .await;
        Ok(updated)
    }

    pub async fn update_rate_card_governance(
        &self,
        model_id: i64,
        expected_revision: i64,
        billing_mode: BillingMode,
        current_rate_card_id: Option<i64>,
    ) -> Result<ModelRateCardMutationResult, ModelAdminError> {
        let database = self.mutation_runner.database();
        let (_, updated) = self
            .run_catalog_write(
                AdminModelsCatalogWriter::ModelRateCardGovernance { model_id },
                async move {
                    let aggregate =
                        cyder_database::model::ModelVersionedRepository::get(&database, model_id)
                            .await
                            .map_err(|error| ModelAdminError::Invariant(Some(error.to_string())))?;
                    let plan = aggregate
                        .plan_governance_update(
                            expected_revision,
                            billing_mode,
                            current_rate_card_id,
                        )
                        .map_err(|error| ModelAdminError::Invariant(Some(error.to_string())))?;
                    let changed = cyder_database::model::ModelVersionedWriter::commit_governance(
                        &database,
                        model_id,
                        plan,
                        chrono::Utc::now().timestamp_millis(),
                    )
                    .await
                    .map_err(|error| ModelAdminError::Invariant(Some(error.to_string())))?;
                    let updated =
                        cyder_database::model::ModelVersionedRepository::get(&database, model_id)
                            .await
                            .map_err(|error| ModelAdminError::Invariant(Some(error.to_string())))?;
                    Ok((changed, updated))
                },
                |(changed, _)| *changed,
                move |(_, updated)| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new(
                        "model_rate_card_governance",
                        model_id,
                        Some(updated.root.revision),
                    )
                },
            )
            .await?;
        let rate_card = match updated.root.current_rate_card_id {
            Some(rate_card_id) => {
                let aggregate =
                    RateCardV1Repository::get(&self.mutation_runner.database(), rate_card_id)
                        .await
                        .map_err(|error| ModelAdminError::Invariant(Some(error.to_string())))?;
                Some(project_summary(
                    &aggregate,
                    0,
                    chrono::Utc::now().timestamp_millis(),
                ))
            }
            None => None,
        };
        let mut warnings = Vec::new();
        if let Some(summary) = rate_card.as_ref() {
            if summary.current_version.is_none() {
                warnings.push(ModelRateCardWarning::NoEffectiveVersion);
            }
            if summary.state == super::rate_card::CardState::Archived {
                warnings.push(ModelRateCardWarning::ArchivedBinding);
            }
        }
        Ok(ModelRateCardMutationResult {
            model_id,
            revision: updated.root.revision,
            current_rate_card_id: updated.root.current_rate_card_id,
            warnings,
            rate_card,
        })
    }

    pub async fn delete_model(&self, id: i64) -> Result<(), ModelAdminError> {
        let database = self.mutation_runner.database();
        let (model, provider, result) = self
            .run_catalog_write(
                AdminModelsCatalogWriter::Model { model_id: id },
                async move {
                    let model =
                        cyder_database::model::ModelRepository::get_by_id(&database, id).await?;
                    let provider = cyder_database::provider::ProviderRepository::get_by_id(
                        &database,
                        model.provider_id,
                    )
                    .await?;
                    let result = cyder_database::model::ModelRepository::delete_with_dependents(
                        &database, id,
                    )
                    .await
                    .map_err(|error| match error {
                        cyder_database::model::ModelDeleteError::LogicalModelReferences {
                            model_id,
                            logical_model_ids,
                        } => ModelAdminError::LogicalModelReferences {
                            model_id,
                            logical_model_ids,
                        },
                        cyder_database::model::ModelDeleteError::Persistence(error) => {
                            ModelAdminError::Persistence(error)
                        }
                    })?;
                    Ok((model, provider, result))
                },
                |(_, _, result)| result.updated != 0,
                move |_| {
                    crate::service::catalog::ModelsCatalogCommittedResource::new("model", id, None)
                },
            )
            .await?;
        if result.updated == 0 {
            return Ok(());
        }
        let mut effects = vec![
            AdminMutationEffect::catalog_invalidation(AdminCatalogInvalidation::Model {
                id,
                name: Some(model_cache_name(&provider.provider, &model.model_name)),
                previous_name: None,
            }),
            AdminMutationEffect::event(model_mutation_event("delete", &model)),
        ];
        effects.extend(
            result
                .affected_rate_card_ids
                .into_iter()
                .map(|rate_card_id| {
                    AdminMutationEffect::catalog_invalidation(
                        AdminCatalogInvalidation::RateCardTimeline { rate_card_id },
                    )
                }),
        );
        self.run_post_commit_effects(effects).await;
        Ok(())
    }

    async fn run_post_commit_effects(&self, effects: Vec<AdminMutationEffect>) {
        let _ = self.mutation_runner.execute(&effects).await;
    }

    async fn run_catalog_write<T, F, C, R>(
        &self,
        writer: AdminModelsCatalogWriter,
        operation: F,
        changed: C,
        committed_resource: R,
    ) -> Result<T, ModelAdminError>
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, ModelAdminError>> + Send + 'static,
        C: FnOnce(&T) -> bool + Send + 'static,
        R: FnOnce(&T) -> crate::service::catalog::ModelsCatalogCommittedResource + Send + 'static,
    {
        self.mutation_runner
            .run_models_catalog_write(writer, operation, changed, committed_resource)
            .await
            .map_err(|error| match error {
                AdminCatalogWriteError::Operation(error) => error,
                AdminCatalogWriteError::RuntimeSync {
                    committed_resource, ..
                } => ModelAdminError::RuntimeSync {
                    receipt: ModelAdminCommitReceipt {
                        resource_kind: committed_resource.resource_kind,
                        resource_id: committed_resource.resource_id,
                        revision: committed_resource.revision,
                    },
                },
                AdminCatalogWriteError::Internal(_) => ModelAdminError::Internal,
            })
    }
}

fn model_cache_name(provider: &Provider, model_name: &str) -> AdminModelCacheName {
    AdminModelCacheName::new(provider.provider_key.clone(), model_name.to_string())
}

fn model_mutation_event(action: &'static str, model: &Model) -> AdminMutationEvent {
    let event_name = match action {
        "create" => "manager.model_created",
        "update" => "manager.model_updated",
        "delete" => "manager.model_deleted",
        _ => unreachable!("unsupported model event action: {action}"),
    };
    AdminMutationEvent::with_fields(
        event_name,
        [
            AdminMutationEventField::new("action", action),
            AdminMutationEventField::new("model_id", model.id),
            AdminMutationEventField::new("provider_id", model.provider_id),
            AdminMutationEventField::new("is_enabled", model.is_enabled),
        ],
    )
}

#[cfg(test)]
mod tests;
