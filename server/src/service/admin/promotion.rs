use std::sync::Arc;

use chrono::Utc;
use serde::Serialize;
use thiserror::Error;

use crate::{
    cost::promotion::{
        PromotionMetadata, PromotionMultiplier, PromotionPhase, PromotionScope, PromotionSnapshot,
        PromotionTarget, PromotionValidationError,
    },
    database::promotion::{
        CreatePromotionInput, PersistedPromotion, PromotionLifecycleInput, PromotionListFilter,
        PromotionRepository, PromotionRepositoryError, UpdatePromotionInput,
    },
    service::{app_state::AppStoreError, catalog::CatalogPromotionWinnerScope},
    utils::ID_GENERATOR,
};

use super::{
    audit::{AdminAuditEvent, AdminAuditField},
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
    #[error("Promotion catalog operation failed: {0}")]
    Catalog(#[from] AppStoreError),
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
        let promotion_id = ID_GENERATOR.generate_id();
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

    pub async fn effective(
        &self,
        provider_id: i64,
        model_id: i64,
        pricing_at: i64,
    ) -> Result<EffectivePromotionSelection, PromotionAdminError> {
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
        let effects = [
            AdminMutationEffect::catalog_invalidation(
                AdminCatalogInvalidation::PromotionTimeline { target },
            ),
            AdminMutationEffect::audit(AdminAuditEvent::with_fields(
                match action {
                    "create" => "manager.promotion_created",
                    "update" => "manager.promotion_updated",
                    "cancel" => "manager.promotion_cancelled",
                    "terminate" => "manager.promotion_terminated",
                    _ => unreachable!("unknown Promotion mutation action"),
                },
                [
                    AdminAuditField::new("action", action),
                    AdminAuditField::new("promotion_id", promotion_id),
                    AdminAuditField::new("target_scope", format!("{:?}", target.scope())),
                    AdminAuditField::new("target_id", target.target_id()),
                    AdminAuditField::new("revision", revision),
                ],
            )),
        ];
        let _ = self.mutation_runner.execute(&effects).await;
    }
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
mod tests {
    use super::*;
    use crate::{
        database::test_support::TestDatabase,
        service::{admin::mutation::AdminMutationRunner, catalog::CatalogService},
    };

    #[tokio::test]
    async fn admin_service_owns_lifecycle_audit_and_timeline_invalidation() {
        let database = TestDatabase::new_sqlite_default("promotion-admin-service.sqlite").await;
        database
            .execute_sqlite_batch(
                "INSERT INTO provider (
                    id, provider_key, name, is_enabled, deleted_at,
                    created_at, updated_at, provider_api_key_mode
                 ) VALUES (91001, 'promotion-admin', 'Promotion Admin', 1, NULL,
                           1, 1, 'QUEUE');",
            )
            .await
            .unwrap();
        let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
        let runner = Arc::new(AdminMutationRunner::new(Arc::clone(&catalog)));
        let service = PromotionAdminService::new(Arc::clone(&runner));
        let target = PromotionTarget::provider(91_001).unwrap();
        assert!(
            catalog
                .get_promotion_timeline(target)
                .await
                .unwrap()
                .is_none()
        );

        let now = current_time_ms();
        let created = service
            .create(CreatePromotionCommand {
                name: "  Operator promotion  ".to_string(),
                description: Some("planned window".to_string()),
                target,
                multiplier: PromotionMultiplier::from_ppm(850_000).unwrap(),
                starts_at: Some(now + 60_000),
                ends_at: Some(now + 180_000),
            })
            .await
            .unwrap();
        assert_eq!(created.name, "Operator promotion");
        assert_eq!(created.phase, PromotionPhase::Future);
        assert!(created.capabilities.can_update);
        assert!(
            catalog
                .get_promotion_timeline(target)
                .await
                .unwrap()
                .is_some()
        );

        let updated = service
            .update(UpdatePromotionCommand {
                promotion_id: created.id,
                expected_revision: created.revision,
                name: "Updated promotion".to_string(),
                description: None,
                multiplier: PromotionMultiplier::from_ppm(750_000).unwrap(),
                starts_at: now + 90_000,
                ends_at: Some(now + 210_000),
            })
            .await
            .unwrap();
        assert_eq!(updated.revision, 1);
        let page = service
            .list(ListPromotionsCommand {
                target: Some(target),
                phase: Some(PromotionPhase::Future),
                limit: 100,
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].id, created.id);

        let effective = service
            .effective(91_001, 91_101, now + 100_000)
            .await
            .unwrap();
        assert_eq!(
            effective.winner_scope,
            Some(CatalogPromotionWinnerScope::Provider)
        );
        assert_eq!(effective.winner.unwrap().id(), created.id);

        let cancelled = service
            .cancel(PromotionLifecycleCommand {
                promotion_id: created.id,
                expected_revision: updated.revision,
            })
            .await
            .unwrap();
        assert_eq!(cancelled.phase, PromotionPhase::Cancelled);
        assert!(!cancelled.capabilities.can_update);
        assert!(
            catalog
                .get_promotion_timeline(target)
                .await
                .unwrap()
                .is_none()
        );

        let events = runner.drain_audit_events();
        assert_eq!(
            events
                .iter()
                .map(AdminAuditEvent::event_name)
                .collect::<Vec<_>>(),
            vec![
                "manager.promotion_created",
                "manager.promotion_updated",
                "manager.promotion_cancelled",
            ]
        );
    }
}
