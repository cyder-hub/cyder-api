use std::sync::Arc;

use cyder_database::catalog_v2::{
    CatalogV2PersistenceError, CatalogV2Repository,
    rate_card_json::v5::RateCardPricingRepositoryV5 as RateCards,
};
use cyder_domain::{
    cost::rate_card::{
        CurrencyCode,
        v2::{PricingAdjustmentV2, RateCardV2Error},
        v5::*,
    },
    model::BillingScene,
};
use serde::{Deserialize, Serialize};

use super::{
    audit::{MutationCommandActor, PreparedMutationAudit, audited_repository_write},
    mutation::AdminMutationRunner,
};
use crate::service::operation_audit::VerifiedOperationActor;
use cyder_domain::operation_audit::{
    AuditSummary, OperationId, OperationKind, OperationLinks, OperationResult, OperationTarget,
};

#[derive(Debug, thiserror::Error)]
pub enum RateCardAdminError {
    #[error("operation audit preparation failed")]
    AuditUnavailable(#[from] crate::service::operation_audit::OperationAuditServiceError),
    #[error(transparent)]
    Contract(#[from] RateCardV2Error),
    #[error(transparent)]
    ContractV5(#[from] RateCardV5Error),
    #[error(transparent)]
    Lifecycle(#[from] RateCardLifecycleErrorV5),
    #[error(transparent)]
    ScheduleCatalog(#[from] crate::service::catalog::PricingScheduleCatalogError),
    #[error(transparent)]
    Persistence(#[from] CatalogV2PersistenceError),
    #[error("Rate Card input is invalid")]
    InvalidInput(Option<String>),
    #[error("Rate Card resource was not found")]
    NotFound(Option<String>),
    #[error("Rate Card mutation task failed: {0}")]
    Internal(String),
}

#[cfg(test)]
#[path = "rate_card_source_fixture.rs"]
mod source_fixture;
#[cfg(test)]
pub use source_fixture::CreateRateCardInput;

#[derive(Debug, Clone)]
pub struct CreateRateCardV5Input {
    pub name: String,
    pub description: Option<String>,
    pub scene: BillingScene,
    pub currency_code: String,
    pub effective_from: i64,
    pub schedule_id: Option<i64>,
    pub pricing: PricingPayloadV5,
}
#[derive(Debug, Clone)]
pub struct CreateRateCardVersionV5Input {
    pub expected_revision: i64,
    pub effective_from: i64,
    pub schedule_id: Option<i64>,
    pub pricing: PricingPayloadV5,
}
#[derive(Debug, Clone, Serialize)]
pub struct RateCardVersionDetail {
    pub id: i64,
    pub effective_from: i64,
    pub pricing_schema_version: u32,
    pub schedule_id: Option<i64>,
    #[serde(serialize_with = "crate::service::rating_context::wire::serialize")]
    pub pricing: PricingPayloadV5,
    pub payload_hash: String,
    pub cancelled_at: Option<i64>,
    pub cancellation_reason: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RateCardDetail {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub scene: BillingScene,
    pub currency_code: String,
    pub revision: i64,
    pub archived_at: Option<i64>,
    pub versions: Vec<RateCardVersionDetail>,
}

#[derive(Debug, Clone)]
pub struct CreatePricingAdjustmentInput {
    pub model_id: i64,
    pub name: String,
    pub description: Option<String>,
    pub factor_ppm: i64,
    pub starts_at: i64,
    pub ends_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PricingAdjustmentPhase {
    Scheduled,
    Active,
    Stopped,
    Expired,
}

#[derive(Debug, Clone, Serialize)]
pub struct PricingAdjustmentDetail {
    pub id: i64,
    pub model_id: i64,
    pub name: String,
    pub description: Option<String>,
    pub factor_ppm: i64,
    pub starts_at: i64,
    pub ends_at: i64,
    pub stopped_at: Option<i64>,
    pub created_at: i64,
    pub phase: PricingAdjustmentPhase,
}

#[derive(Debug, Clone, Serialize)]
pub struct PricingAdjustmentListPage {
    pub page: usize,
    pub page_size: usize,
    pub total: usize,
    pub items: Vec<PricingAdjustmentDetail>,
}

#[derive(Clone)]
pub struct RateCardAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl RateCardAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    async fn write<T, F>(&self, operation: F) -> Result<T, RateCardAdminError>
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, RateCardAdminError>> + Send + 'static,
    {
        let catalog = self.mutation_runner.catalog();
        tokio::spawn(async move {
            let _publication = catalog.begin_pricing_write().await;
            operation.await
        })
        .await
        .map_err(|error| RateCardAdminError::Internal(error.to_string()))?
    }

    async fn write_audited<T, F>(&self, operation: F) -> Result<T, RateCardAdminError>
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<(T, PreparedMutationAudit), RateCardAdminError>>
            + Send
            + 'static,
    {
        let (value, audit) = self.write(operation).await?;
        audit.record_sync(&self.mutation_runner, true).await;
        Ok(value)
    }

    #[cfg(test)]
    pub async fn create_v5(
        &self,
        input: CreateRateCardV5Input,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        self.create_v5_with_actor(MutationCommandActor::HistoricalFixture, input)
            .await
    }

    pub(crate) async fn create_v5_audited(
        &self,
        actor: &VerifiedOperationActor,
        input: CreateRateCardV5Input,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::RateCardCreate,
                None,
                service.create_v5_with_actor(command_actor, input),
                rate_card_failure,
            )
            .await
        })
        .await
        .map_err(|error| RateCardAdminError::Internal(error.to_string()))?
    }

    async fn create_v5_with_actor(
        &self,
        actor: MutationCommandActor,
        input: CreateRateCardV5Input,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let catalog = self.mutation_runner.catalog();
        let id = database.id_generator().generate_id();
        let version_id = database.id_generator().generate_id();
        let currency_code = CurrencyCode::parse(&input.currency_code)
            .map_err(|error| RateCardAdminError::InvalidInput(Some(error.to_string())))?;
        let pricing =
            ValidatedPricingPayloadV5::try_new(input.scene, input.schedule_id, input.pricing)?;
        let schedule_id = pricing.schedule_id();
        let effective_from = input.effective_from;
        let runner = Arc::clone(&self.mutation_runner);
        self.write_audited(async move {
            let now = chrono::Utc::now().timestamp_millis().max(0);
            let aggregate = RateCardAggregateV5 {
                root: RateCardRootV5 {
                    id,
                    name_key: input.name.trim().to_lowercase(),
                    name: input.name,
                    description: input.description,
                    scene: input.scene,
                    currency_code,
                    archived_at: None,
                    revision: 0,
                    created_at: now,
                    updated_at: now,
                },
                versions: vec![RateCardVersionV5 {
                    id: version_id,
                    rate_card_id: id,
                    effective_from: input.effective_from,
                    pricing_schema_version: PRICING_V5_SCHEMA_VERSION,
                    schedule_id,
                    pricing_payload: pricing.canonical().to_owned(),
                    payload_hash: pricing.digest(),
                    cancelled_at: None,
                    cancellation_reason: None,
                    created_at: now,
                }],
            };
            aggregate.validate(now)?;

            let _schedule_guard = if let Some(schedule_id) = schedule_id {
                let guard = catalog.lock_pricing_schedule_reference(schedule_id).await;
                catalog
                    .get_pricing_schedule_timeline(schedule_id, effective_from)
                    .await?;
                Some(guard)
            } else {
                None
            };
            let audit = actor.prepare(
                &runner,
                OperationKind::RateCardCreate,
                OperationTarget::RateCard { id },
                pricing_summary(
                    Some(version_id),
                    None,
                    Some(aggregate.root.currency_code.clone()),
                    Some(effective_from),
                )?,
                Some(0),
                OperationLinks::default(),
            )?;
            let detail = project_rate_card(aggregate.clone())?;
            audited_repository_write!(
                audit,
                RateCards,
                insert_with_initial_version,
                insert_with_initial_version_audited,
                (&database, aggregate, now)
            )?;
            Ok((detail, audit))
        })
        .await
    }

    pub async fn list(&self) -> Result<Vec<RateCardDetail>, RateCardAdminError> {
        let now = chrono::Utc::now().timestamp_millis().max(0);
        RateCards::list(&self.mutation_runner.database(), now)
            .await?
            .into_iter()
            .map(project_rate_card)
            .collect()
    }

    pub async fn get(&self, id: i64) -> Result<RateCardDetail, RateCardAdminError> {
        let now = chrono::Utc::now().timestamp_millis().max(0);
        project_rate_card(RateCards::get(&self.mutation_runner.database(), id, now).await?)
    }

    #[cfg(test)]
    pub async fn create_version_v5(
        &self,
        id: i64,
        input: CreateRateCardVersionV5Input,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        self.create_version_v5_with_actor(MutationCommandActor::HistoricalFixture, id, input)
            .await
    }

    pub(crate) async fn create_version_v5_audited(
        &self,
        actor: &VerifiedOperationActor,
        id: i64,
        input: CreateRateCardVersionV5Input,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::RateCardVersionCreate,
                Some(id),
                service.create_version_v5_with_actor(command_actor, id, input),
                rate_card_failure,
            )
            .await
        })
        .await
        .map_err(|error| RateCardAdminError::Internal(error.to_string()))?
    }

    async fn create_version_v5_with_actor(
        &self,
        actor: MutationCommandActor,
        id: i64,
        input: CreateRateCardVersionV5Input,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let catalog = self.mutation_runner.catalog();
        let runner = Arc::clone(&self.mutation_runner);
        self.write_audited(async move {
            let now = chrono::Utc::now().timestamp_millis().max(0);
            let mut aggregate = RateCards::get(&database, id, now).await?;
            let pricing = ValidatedPricingPayloadV5::try_new(
                aggregate.root.scene,
                input.schedule_id,
                input.pricing,
            )?;
            let _schedule_guard = if let Some(schedule_id) = pricing.schedule_id() {
                let guard = catalog.lock_pricing_schedule_reference(schedule_id).await;
                catalog
                    .get_pricing_schedule_timeline(schedule_id, input.effective_from)
                    .await?;
                Some(guard)
            } else {
                None
            };
            let plan = aggregate.plan_version(
                input.expected_revision,
                database.id_generator().generate_id(),
                input.effective_from,
                pricing,
                now,
            )?;
            let RateCardVersionPlanV5::Create {
                new_revision,
                ref version,
                ..
            } = plan;
            let audit = actor.prepare(
                &runner,
                OperationKind::RateCardVersionCreate,
                OperationTarget::RateCard { id },
                pricing_summary(
                    Some(version.id),
                    None,
                    Some(aggregate.root.currency_code.clone()),
                    Some(version.effective_from),
                )?,
                Some(new_revision),
                OperationLinks::default(),
            )?;
            aggregate.root.revision = new_revision;
            aggregate.root.updated_at = now;
            aggregate.versions.push(version.clone());
            let detail = project_rate_card(aggregate)?;
            audited_repository_write!(
                audit,
                RateCards,
                commit_version,
                commit_version_audited,
                (&database, id, plan, now)
            )?;
            Ok((detail, audit))
        })
        .await
    }

    #[cfg(test)]
    pub async fn cancel_version(
        &self,
        id: i64,
        version_id: i64,
        expected_revision: i64,
        reason: String,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        self.cancel_version_with_actor(
            MutationCommandActor::HistoricalFixture,
            id,
            version_id,
            expected_revision,
            reason,
        )
        .await
    }

    pub(crate) async fn cancel_version_audited(
        &self,
        actor: &VerifiedOperationActor,
        id: i64,
        version_id: i64,
        expected_revision: i64,
        reason: String,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::RateCardVersionCancel,
                Some(id),
                service.cancel_version_with_actor(
                    command_actor,
                    id,
                    version_id,
                    expected_revision,
                    reason,
                ),
                rate_card_failure,
            )
            .await
        })
        .await
        .map_err(|error| RateCardAdminError::Internal(error.to_string()))?
    }

    async fn cancel_version_with_actor(
        &self,
        actor: MutationCommandActor,
        id: i64,
        version_id: i64,
        expected_revision: i64,
        reason: String,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let runner = Arc::clone(&self.mutation_runner);
        self.write_audited(async move {
            let now = chrono::Utc::now().timestamp_millis().max(0);
            let mut aggregate = RateCards::get(&database, id, now).await?;
            let plan = aggregate.plan_cancel(expected_revision, version_id, now, reason)?;
            let RateCardCancellationPlanV5::Cancel {
                new_revision,
                ref reason,
                ..
            } = plan;
            let version = aggregate
                .versions
                .iter_mut()
                .find(|value| value.id == version_id)
                .ok_or_else(|| RateCardAdminError::NotFound(None))?;
            let effective_from = version.effective_from;
            version.cancelled_at = Some(now);
            version.cancellation_reason = Some(reason.clone());
            aggregate.root.revision = new_revision;
            aggregate.root.updated_at = now;
            let audit = actor.prepare(
                &runner,
                OperationKind::RateCardVersionCancel,
                OperationTarget::RateCard { id },
                pricing_summary(
                    Some(version_id),
                    None,
                    Some(aggregate.root.currency_code.clone()),
                    Some(effective_from),
                )?,
                Some(new_revision),
                OperationLinks::default(),
            )?;
            let detail = project_rate_card(aggregate)?;
            audited_repository_write!(
                audit,
                RateCards,
                cancel_version,
                cancel_version_audited,
                (&database, id, plan)
            )?;
            Ok((detail, audit))
        })
        .await
    }

    pub async fn list_adjustments(
        &self,
        model_id: Option<i64>,
    ) -> Result<Vec<PricingAdjustmentDetail>, RateCardAdminError> {
        let now = chrono::Utc::now().timestamp_millis().max(0);
        Ok(
            CatalogV2Repository::list_adjustments(&self.mutation_runner.database(), model_id)
                .await?
                .into_iter()
                .map(|value| project_adjustment(value, now))
                .collect(),
        )
    }

    #[cfg(test)]
    pub async fn create_adjustment(
        &self,
        input: CreatePricingAdjustmentInput,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        self.create_adjustment_with_actor(MutationCommandActor::HistoricalFixture, input)
            .await
    }

    pub(crate) async fn create_adjustment_audited(
        &self,
        actor: &VerifiedOperationActor,
        input: CreatePricingAdjustmentInput,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::PricingAdjustmentCreate,
                None,
                service.create_adjustment_with_actor(command_actor, input),
                rate_card_failure,
            )
            .await
        })
        .await
        .map_err(|error| RateCardAdminError::Internal(error.to_string()))?
    }

    async fn create_adjustment_with_actor(
        &self,
        actor: MutationCommandActor,
        input: CreatePricingAdjustmentInput,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        CatalogV2Repository::get_model(&database, input.model_id).await?;
        let runner = Arc::clone(&self.mutation_runner);
        self.write_audited(async move {
            let now = chrono::Utc::now().timestamp_millis().max(0);
            let value = PricingAdjustmentV2 {
                id: database.id_generator().generate_id(),
                model_id: input.model_id,
                name: input.name,
                description: input.description,
                factor_ppm: input.factor_ppm,
                starts_at: input.starts_at,
                ends_at: input.ends_at,
                stopped_at: None,
                created_at: now,
            };
            value.validate_current_create()?;
            let audit = actor.prepare(
                &runner,
                OperationKind::PricingAdjustmentCreate,
                OperationTarget::PricingAdjustment {
                    model_id: value.model_id,
                    id: value.id,
                },
                pricing_summary(None, Some(value.factor_ppm), None, Some(value.starts_at))?,
                None,
                OperationLinks::default(),
            )?;
            let detail = project_adjustment(value.clone(), now);
            audited_repository_write!(
                audit,
                CatalogV2Repository,
                insert_adjustment,
                insert_adjustment_audited,
                (&database, value)
            )?;
            Ok((detail, audit))
        })
        .await
    }

    #[cfg(test)]
    pub async fn stop_adjustment(
        &self,
        id: i64,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        self.stop_adjustment_with_actor(MutationCommandActor::HistoricalFixture, id)
            .await
    }

    pub(crate) async fn stop_adjustment_audited(
        &self,
        actor: &VerifiedOperationActor,
        id: i64,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::PricingAdjustmentStop,
                Some(id),
                service.stop_adjustment_with_actor(command_actor, id),
                rate_card_failure,
            )
            .await
        })
        .await
        .map_err(|error| RateCardAdminError::Internal(error.to_string()))?
    }

    async fn stop_adjustment_with_actor(
        &self,
        actor: MutationCommandActor,
        id: i64,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let runner = Arc::clone(&self.mutation_runner);
        self.write_audited(async move {
            let stopped_at = chrono::Utc::now().timestamp_millis().max(0);
            let value = CatalogV2Repository::list_adjustments(&database, None)
                .await?
                .into_iter()
                .find(|value| value.id == id)
                .ok_or_else(|| RateCardAdminError::NotFound(None))?;
            let value = value.plan_stop_at(stopped_at)?;
            let audit = actor.prepare(
                &runner,
                OperationKind::PricingAdjustmentStop,
                OperationTarget::PricingAdjustment {
                    model_id: value.model_id,
                    id,
                },
                pricing_summary(None, Some(value.factor_ppm), None, Some(stopped_at))?,
                None,
                OperationLinks::default(),
            )?;
            let detail = project_adjustment(value, stopped_at);
            audited_repository_write!(
                audit,
                CatalogV2Repository,
                stop_adjustment,
                stop_adjustment_audited,
                (&database, id, stopped_at)
            )?;
            Ok((detail, audit))
        })
        .await
    }

    #[cfg(test)]
    pub async fn delete_adjustment(&self, id: i64) -> Result<(), RateCardAdminError> {
        self.delete_adjustment_with_actor(MutationCommandActor::HistoricalFixture, id)
            .await
    }

    pub(crate) async fn delete_adjustment_audited(
        &self,
        actor: &VerifiedOperationActor,
        id: i64,
    ) -> Result<(), RateCardAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::PricingAdjustmentDelete,
                Some(id),
                service.delete_adjustment_with_actor(command_actor, id),
                rate_card_failure,
            )
            .await
        })
        .await
        .map_err(|error| RateCardAdminError::Internal(error.to_string()))?
    }

    async fn delete_adjustment_with_actor(
        &self,
        actor: MutationCommandActor,
        id: i64,
    ) -> Result<(), RateCardAdminError> {
        let database = self.mutation_runner.database();
        let runner = Arc::clone(&self.mutation_runner);
        self.write_audited(async move {
            let now = chrono::Utc::now().timestamp_millis().max(0);
            let value = CatalogV2Repository::list_adjustments(&database, None)
                .await?
                .into_iter()
                .find(|value| value.id == id)
                .ok_or_else(|| RateCardAdminError::NotFound(None))?;
            let audit = actor.prepare(
                &runner,
                OperationKind::PricingAdjustmentDelete,
                OperationTarget::PricingAdjustment {
                    model_id: value.model_id,
                    id,
                },
                pricing_summary(None, Some(value.factor_ppm), None, Some(value.starts_at))?,
                None,
                OperationLinks::default(),
            )?;
            audited_repository_write!(
                audit,
                CatalogV2Repository,
                delete_adjustment,
                delete_adjustment_audited,
                (&database, id, now)
            )?;
            Ok(((), audit))
        })
        .await
    }
}

fn project_rate_card(mut value: RateCardAggregateV5) -> Result<RateCardDetail, RateCardAdminError> {
    value
        .versions
        .sort_by_key(|v| (v.effective_from, v.created_at, v.id));
    let versions = value
        .versions
        .iter()
        .map(|version| {
            let pricing = version.validated_pricing(&value.root)?.payload().clone();
            Ok(RateCardVersionDetail {
                id: version.id,
                effective_from: version.effective_from,
                pricing_schema_version: version.pricing_schema_version,
                schedule_id: version.schedule_id,
                pricing,
                payload_hash: version.payload_hash.to_hex(),
                cancelled_at: version.cancelled_at,
                cancellation_reason: version.cancellation_reason.clone(),
                created_at: version.created_at,
            })
        })
        .collect::<Result<Vec<_>, RateCardAdminError>>()?;
    Ok(RateCardDetail {
        id: value.root.id,
        name: value.root.name,
        description: value.root.description,
        scene: value.root.scene,
        currency_code: value.root.currency_code.as_str().into(),
        revision: value.root.revision,
        archived_at: value.root.archived_at,
        versions,
    })
}

fn project_adjustment(value: PricingAdjustmentV2, now: i64) -> PricingAdjustmentDetail {
    let phase = if value.stopped_at.is_some() {
        PricingAdjustmentPhase::Stopped
    } else if now < value.starts_at {
        PricingAdjustmentPhase::Scheduled
    } else if now < value.ends_at {
        PricingAdjustmentPhase::Active
    } else {
        PricingAdjustmentPhase::Expired
    };
    PricingAdjustmentDetail {
        id: value.id,
        model_id: value.model_id,
        name: value.name,
        description: value.description,
        factor_ppm: value.factor_ppm,
        starts_at: value.starts_at,
        ends_at: value.ends_at,
        stopped_at: value.stopped_at,
        created_at: value.created_at,
        phase,
    }
}

fn pricing_summary(
    version_id: Option<i64>,
    factor_ppm: Option<i64>,
    currency: Option<CurrencyCode>,
    effective_from: Option<i64>,
) -> Result<AuditSummary, RateCardAdminError> {
    Ok(AuditSummary::Pricing {
        version_id: version_id
            .map(OperationId::new)
            .transpose()
            .map_err(|_| RateCardAdminError::InvalidInput(None))?,
        factor_ppm: factor_ppm
            .map(u32::try_from)
            .transpose()
            .map_err(|_| RateCardAdminError::InvalidInput(None))?,
        currency,
        effective_from,
    })
}
fn rate_card_failure(error: &RateCardAdminError) -> Option<OperationResult> {
    match error {
        RateCardAdminError::Persistence(error) => super::audit::catalog_failure(error),
        RateCardAdminError::Contract(RateCardV2Error::RevisionConflict)
        | RateCardAdminError::Lifecycle(RateCardLifecycleErrorV5::RevisionConflict) => {
            Some(OperationResult::Conflict)
        }
        RateCardAdminError::Contract(_)
        | RateCardAdminError::ContractV5(_)
        | RateCardAdminError::Lifecycle(_)
        | RateCardAdminError::InvalidInput(_) => Some(OperationResult::InvalidInput),
        RateCardAdminError::NotFound(_) => Some(OperationResult::NotFound),
        RateCardAdminError::AuditUnavailable(_) => Some(OperationResult::StorageUnavailable),
        RateCardAdminError::ScheduleCatalog(
            crate::service::catalog::PricingScheduleCatalogError::CommittedSync { .. },
        )
        | RateCardAdminError::Internal(_) => None,
        RateCardAdminError::ScheduleCatalog(_) => Some(OperationResult::StorageUnavailable),
    }
}
