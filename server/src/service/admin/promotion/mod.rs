use std::{collections::HashMap, sync::Arc};

use chrono::Utc;
use serde::Serialize;
use thiserror::Error;

use {
    crate::service::{
        app_state::AppStoreError, cache::types::CacheModelsCatalog,
        catalog::CatalogPromotionWinnerScope,
    },
    cyder_database::promotion::{
        CreatePromotionInput, PersistedPromotion, PromotionLifecycleInput, PromotionListFilter,
        PromotionRepository, PromotionRepositoryError, UpdatePromotionInput,
    },
    cyder_domain::cost::promotion::{
        PromotionMetadata, PromotionMultiplier, PromotionPhase, PromotionScope, PromotionSnapshot,
        PromotionTarget, PromotionValidationError,
    },
};

use super::{
    event::{AdminMutationEvent, AdminMutationEventField},
    mutation::{AdminCatalogInvalidation, AdminMutationEffect, AdminMutationRunner},
};

#[derive(Debug, Error)]
pub enum PromotionAdminError {
    #[error(transparent)]
    Validation(#[from] PromotionValidationError),
    #[error(transparent)]
    Repository(#[from] PromotionRepositoryError),
    #[error("Promotion {promotion_id} was not found")]
    NotFound { promotion_id: i64 },
    #[error("{kind:?} {id} was not found")]
    CatalogTargetNotFound {
        kind: PromotionCatalogTargetKind,
        id: i64,
    },
    #[error("model_id does not belong to provider_id")]
    ModelProviderMismatch,
    #[error("Promotion catalog operation failed: {0}")]
    Catalog(#[from] AppStoreError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromotionCatalogTargetKind {
    Provider,
    Model,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PromotionAdminConflictKind {
    Revision,
    Timeline,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PromotionAdminFailure {
    Validation(String),
    NotFound(String),
    Conflict {
        kind: PromotionAdminConflictKind,
        message: String,
    },
    Internal,
}

impl PromotionAdminError {
    pub fn into_failure(self) -> PromotionAdminFailure {
        match self {
            Self::Validation(error) => PromotionAdminFailure::Validation(error.to_string()),
            Self::NotFound { promotion_id } => {
                PromotionAdminFailure::NotFound(format!("Promotion {promotion_id} was not found"))
            }
            Self::CatalogTargetNotFound { kind, id } => {
                PromotionAdminFailure::NotFound(match kind {
                    PromotionCatalogTargetKind::Provider => format!("Provider {id} was not found"),
                    PromotionCatalogTargetKind::Model => format!("Model {id} was not found"),
                })
            }
            Self::ModelProviderMismatch => {
                PromotionAdminFailure::Validation("model_id does not belong to provider_id".into())
            }
            Self::Catalog(_) => PromotionAdminFailure::Internal,
            Self::Repository(error) => match error {
                PromotionRepositoryError::Validation(error) => {
                    PromotionAdminFailure::Validation(error.to_string())
                }
                PromotionRepositoryError::NotFound(target) => PromotionAdminFailure::NotFound(
                    format!("Promotion resource {target:?} was not found"),
                ),
                PromotionRepositoryError::RevisionConflict {
                    promotion_id,
                    expected,
                } => PromotionAdminFailure::Conflict {
                    kind: PromotionAdminConflictKind::Revision,
                    message: format!(
                        "Promotion {promotion_id} revision conflict; expected {expected}"
                    ),
                },
                error @ (PromotionRepositoryError::TimelineConflict { .. }
                | PromotionRepositoryError::StateConflict { .. }) => {
                    PromotionAdminFailure::Conflict {
                        kind: PromotionAdminConflictKind::Timeline,
                        message: error.to_string(),
                    }
                }
                PromotionRepositoryError::BackdatedStart => {
                    PromotionAdminFailure::Validation(error.to_string())
                }
                PromotionRepositoryError::Database { .. }
                | PromotionRepositoryError::Persistence(_) => PromotionAdminFailure::Internal,
            },
        }
    }
}

#[derive(Clone, Debug)]
pub struct CreatePromotionCommand {
    pub name: String,
    pub description: Option<String>,
    pub target: PromotionTarget,
    pub multiplier: PromotionMultiplier,
    pub starts_at: Option<i64>,
    pub ends_at: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct UpdatePromotionCommand {
    pub promotion_id: i64,
    pub expected_revision: i64,
    pub name: String,
    pub description: Option<String>,
    pub multiplier: PromotionMultiplier,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
}

#[derive(Clone, Copy, Debug)]
pub struct PromotionLifecycleCommand {
    pub promotion_id: i64,
    pub expected_revision: i64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ListPromotionsCommand {
    pub scope: Option<PromotionScope>,
    pub target: Option<PromotionTarget>,
    pub phase: Option<PromotionPhase>,
    pub active_at: Option<i64>,
    pub offset: i64,
    pub limit: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PromotionCapabilities {
    pub can_update: bool,
    pub can_cancel: bool,
    pub can_terminate: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PromotionDetail {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub target: PromotionTarget,
    pub multiplier: PromotionMultiplier,
    pub starts_at: i64,
    pub ends_at: Option<i64>,
    pub revision: i64,
    pub cancelled_at: Option<i64>,
    pub terminated_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub phase_evaluated_at: i64,
    pub phase: PromotionPhase,
    pub capabilities: PromotionCapabilities,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PromotionListPage {
    pub total: i64,
    pub items: Vec<PromotionDetail>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "scope", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PromotionTargetSummary {
    Provider {
        provider_id: i64,
        target_exists: bool,
        provider_key: Option<String>,
        provider_name: Option<String>,
    },
    Model {
        model_id: i64,
        target_exists: bool,
        model_name: Option<String>,
        provider_id: Option<i64>,
        provider_key: Option<String>,
        provider_name: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PromotionDetailView {
    #[serde(flatten)]
    pub detail: PromotionDetail,
    pub target_summary: PromotionTargetSummary,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromotionListViewPage {
    pub total: i64,
    pub items: Vec<PromotionDetailView>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EffectivePromotionSelection {
    pub provider_candidate: Option<PromotionSnapshot>,
    pub model_candidate: Option<PromotionSnapshot>,
    pub winner_scope: Option<CatalogPromotionWinnerScope>,
    pub winner: Option<PromotionSnapshot>,
}

pub struct PromotionAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl PromotionAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn create(
        &self,
        command: CreatePromotionCommand,
    ) -> Result<PromotionDetail, PromotionAdminError> {
        let metadata = PromotionMetadata::try_new(command.name, command.description)?;
        let promotion_id = crate::service::id_generator::generate_id();
        let receipt = PromotionRepository::create(
            &self.mutation_runner.database(),
            CreatePromotionInput {
                promotion_id,
                metadata,
                target: command.target,
                multiplier: command.multiplier,
                starts_at: command.starts_at,
                ends_at: command.ends_at,
            },
        )
        .await?;
        self.run_write_effects(
            "create",
            receipt.promotion_id,
            receipt.target,
            receipt.revision,
        )
        .await;
        self.detail(promotion_id).await
    }

    pub async fn update(
        &self,
        command: UpdatePromotionCommand,
    ) -> Result<PromotionDetail, PromotionAdminError> {
        let metadata = PromotionMetadata::try_new(command.name, command.description)?;
        let receipt = PromotionRepository::update(
            &self.mutation_runner.database(),
            UpdatePromotionInput {
                promotion_id: command.promotion_id,
                expected_revision: command.expected_revision,
                metadata,
                multiplier: command.multiplier,
                starts_at: command.starts_at,
                ends_at: command.ends_at,
            },
        )
        .await?;
        self.run_write_effects(
            "update",
            receipt.promotion_id,
            receipt.target,
            receipt.revision,
        )
        .await;
        self.detail(command.promotion_id).await
    }

    pub async fn cancel(
        &self,
        command: PromotionLifecycleCommand,
    ) -> Result<PromotionDetail, PromotionAdminError> {
        let receipt = PromotionRepository::cancel(
            &self.mutation_runner.database(),
            PromotionLifecycleInput {
                promotion_id: command.promotion_id,
                expected_revision: command.expected_revision,
            },
        )
        .await?;
        self.run_write_effects(
            "cancel",
            receipt.promotion_id,
            receipt.target,
            receipt.revision,
        )
        .await;
        self.detail(command.promotion_id).await
    }

    pub async fn terminate(
        &self,
        command: PromotionLifecycleCommand,
    ) -> Result<PromotionDetail, PromotionAdminError> {
        let receipt = PromotionRepository::terminate(
            &self.mutation_runner.database(),
            PromotionLifecycleInput {
                promotion_id: command.promotion_id,
                expected_revision: command.expected_revision,
            },
        )
        .await?;
        self.run_write_effects(
            "terminate",
            receipt.promotion_id,
            receipt.target,
            receipt.revision,
        )
        .await;
        self.detail(command.promotion_id).await
    }

    pub async fn detail(&self, promotion_id: i64) -> Result<PromotionDetail, PromotionAdminError> {
        let row = PromotionRepository::get(&self.mutation_runner.database(), promotion_id)
            .await?
            .ok_or(PromotionAdminError::NotFound { promotion_id })?;
        project_detail(row, current_time_ms())
    }

    pub async fn enrich_detail(
        &self,
        detail: PromotionDetail,
    ) -> Result<PromotionDetailView, PromotionAdminError> {
        let target_summary = match detail.target {
            PromotionTarget::Provider { provider_id } => {
                let provider = self
                    .mutation_runner
                    .catalog()
                    .get_provider_by_id(provider_id)
                    .await?;
                PromotionTargetSummary::Provider {
                    provider_id,
                    target_exists: provider.is_some(),
                    provider_key: provider.as_ref().map(|value| value.provider_key.clone()),
                    provider_name: provider.as_ref().map(|value| value.name.clone()),
                }
            }
            PromotionTarget::Model { model_id } => {
                let model = self
                    .mutation_runner
                    .catalog()
                    .get_model_by_id(model_id)
                    .await?;
                let provider = if let Some(model) = &model {
                    self.mutation_runner
                        .catalog()
                        .get_provider_by_id(model.provider_id)
                        .await?
                } else {
                    None
                };
                PromotionTargetSummary::Model {
                    model_id,
                    target_exists: model.is_some(),
                    model_name: model.as_ref().map(|value| value.model_name.clone()),
                    provider_id: model.as_ref().map(|value| value.provider_id),
                    provider_key: provider.as_ref().map(|value| value.provider_key.clone()),
                    provider_name: provider.as_ref().map(|value| value.name.clone()),
                }
            }
        };
        Ok(PromotionDetailView {
            detail,
            target_summary,
        })
    }

    pub async fn list(
        &self,
        command: ListPromotionsCommand,
    ) -> Result<PromotionListPage, PromotionAdminError> {
        let now = current_time_ms();
        let page = PromotionRepository::list(
            &self.mutation_runner.database(),
            PromotionListFilter {
                scope: command.scope,
                target: command.target,
                phase: command.phase,
                active_at: command.active_at,
                offset: command.offset,
                limit: command.limit,
            },
            now,
        )
        .await?;
        let items = page
            .items
            .into_iter()
            .map(|row| project_detail(row, now))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PromotionListPage {
            total: page.total,
            items,
        })
    }

    pub async fn list_views(
        &self,
        command: ListPromotionsCommand,
    ) -> Result<PromotionListViewPage, PromotionAdminError> {
        let PromotionListPage { total, items } = self.list(command).await?;
        let catalog = self.mutation_runner.catalog().get_models_catalog().await?;
        Ok(PromotionListViewPage {
            total,
            items: project_list_views(items, &catalog),
        })
    }

    pub async fn effective(
        &self,
        provider_id: i64,
        model_id: i64,
        pricing_at: i64,
    ) -> Result<EffectivePromotionSelection, PromotionAdminError> {
        let provider = self
            .mutation_runner
            .catalog()
            .get_provider_by_id(provider_id)
            .await?
            .ok_or(PromotionAdminError::CatalogTargetNotFound {
                kind: PromotionCatalogTargetKind::Provider,
                id: provider_id,
            })?;
        let model = self
            .mutation_runner
            .catalog()
            .get_model_by_id(model_id)
            .await?
            .ok_or(PromotionAdminError::CatalogTargetNotFound {
                kind: PromotionCatalogTargetKind::Model,
                id: model_id,
            })?;
        if model.provider_id != provider.id {
            return Err(PromotionAdminError::ModelProviderMismatch);
        }
        let resolution = self
            .mutation_runner
            .catalog()
            .resolve_effective_promotion(provider_id, model_id, pricing_at)
            .await?;
        Ok(EffectivePromotionSelection {
            provider_candidate: resolution.provider_candidate,
            model_candidate: resolution.model_candidate,
            winner_scope: resolution.winner_scope,
            winner: resolution.winner,
        })
    }

    async fn run_write_effects(
        &self,
        action: &'static str,
        promotion_id: i64,
        target: PromotionTarget,
        revision: i64,
    ) {
        let mut fields = vec![
            AdminMutationEventField::new("action", action),
            AdminMutationEventField::new("promotion_id", promotion_id),
            AdminMutationEventField::new("revision", revision),
        ];
        match target {
            PromotionTarget::Provider { provider_id } => {
                fields.push(AdminMutationEventField::new("target_scope", "PROVIDER"));
                fields.push(AdminMutationEventField::new("provider_id", provider_id));
            }
            PromotionTarget::Model { model_id } => {
                fields.push(AdminMutationEventField::new("target_scope", "MODEL"));
                fields.push(AdminMutationEventField::new("model_id", model_id));
            }
        }
        let effects = [
            AdminMutationEffect::catalog_invalidation(
                AdminCatalogInvalidation::PromotionTimeline { target },
            ),
            AdminMutationEffect::event(AdminMutationEvent::with_fields(
                match action {
                    "create" => "manager.promotion_created",
                    "update" => "manager.promotion_updated",
                    "cancel" => "manager.promotion_cancelled",
                    "terminate" => "manager.promotion_terminated",
                    _ => unreachable!("unknown Promotion mutation action"),
                },
                fields,
            )),
        ];
        let _ = self.mutation_runner.execute(&effects).await;
    }
}

fn project_list_views(
    items: Vec<PromotionDetail>,
    catalog: &CacheModelsCatalog,
) -> Vec<PromotionDetailView> {
    let providers = catalog
        .providers
        .iter()
        .map(|provider| (provider.id, provider))
        .collect::<HashMap<_, _>>();
    let models = catalog
        .models
        .iter()
        .map(|model| (model.id, model))
        .collect::<HashMap<_, _>>();
    items
        .into_iter()
        .map(|detail| {
            let target_summary = match detail.target {
                PromotionTarget::Provider { provider_id } => {
                    let provider = providers.get(&provider_id).copied();
                    PromotionTargetSummary::Provider {
                        provider_id,
                        target_exists: provider.is_some(),
                        provider_key: provider.map(|value| value.provider_key.clone()),
                        provider_name: provider.map(|value| value.name.clone()),
                    }
                }
                PromotionTarget::Model { model_id } => {
                    let model = models.get(&model_id).copied();
                    let provider =
                        model.and_then(|model| providers.get(&model.provider_id).copied());
                    PromotionTargetSummary::Model {
                        model_id,
                        target_exists: model.is_some(),
                        model_name: model.map(|value| value.model_name.clone()),
                        provider_id: model.map(|value| value.provider_id),
                        provider_key: provider.map(|value| value.provider_key.clone()),
                        provider_name: provider.map(|value| value.name.clone()),
                    }
                }
            };
            PromotionDetailView {
                detail,
                target_summary,
            }
        })
        .collect()
}

fn current_time_ms() -> i64 {
    Utc::now().timestamp_millis().max(0)
}

fn project_detail(
    row: PersistedPromotion,
    now: i64,
) -> Result<PromotionDetail, PromotionAdminError> {
    let phase = row.phase_at(now)?;
    Ok(PromotionDetail {
        id: row.id,
        name: row.name,
        description: row.description,
        target: row.target,
        multiplier: row.multiplier,
        starts_at: row.starts_at,
        ends_at: row.ends_at,
        revision: row.revision,
        cancelled_at: row.cancelled_at,
        terminated_at: row.terminated_at,
        created_at: row.created_at,
        updated_at: row.updated_at,
        phase_evaluated_at: now,
        phase,
        capabilities: PromotionCapabilities {
            can_update: phase == PromotionPhase::Future,
            can_cancel: phase == PromotionPhase::Future,
            can_terminate: phase == PromotionPhase::Current,
        },
    })
}

#[cfg(test)]
mod tests;
