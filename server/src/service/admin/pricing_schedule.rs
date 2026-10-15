use std::sync::Arc;

use cyder_database::pricing_schedule::{
    PricingSchedulePersistenceError, PricingScheduleRepository, RateCardReferencePhase,
    ReferencingRateCardVersion,
};
use cyder_domain::cost::pricing_schedule::{
    PRICING_SCHEDULE_SCHEMA_VERSION, PricingScheduleError, PricingSchedulePayloadV1,
    PricingSchedulePreviewV1, ValidatedPricingScheduleV1,
    v2::{
        PricingScheduleAggregateV2, PricingScheduleRootV2, PricingScheduleVersionV2,
        normalize_schedule_name,
    },
};
use serde::Serialize;

use super::{
    audit::{MutationCommandActor, audited_repository_write},
    mutation::AdminMutationRunner,
};
use crate::service::catalog::{CatalogService, PricingScheduleCatalogError};
use crate::service::operation_audit::VerifiedOperationActor;
use cyder_domain::operation_audit::{
    AuditSummary, OperationId, OperationKind, OperationLinks, OperationResult, OperationTarget,
};

#[derive(Debug, thiserror::Error)]
pub enum PricingScheduleAdminError {
    #[error("operation audit preparation failed")]
    AuditUnavailable(#[from] crate::service::operation_audit::OperationAuditServiceError),
    #[error(transparent)]
    Contract(#[from] PricingScheduleError),
    #[error(transparent)]
    Persistence(#[from] PricingSchedulePersistenceError),
    #[error(transparent)]
    Catalog(#[from] PricingScheduleCatalogError),
    #[error("pricing schedule input is invalid: {0}")]
    InvalidInput(String),
    #[error("pricing schedule is referenced by Rate Cards")]
    Referenced(Vec<ReferencingRateCardVersion>),
    #[error("pricing schedule mutation task failed: {0}")]
    Internal(String),
}

#[derive(Clone)]
pub struct CreatePricingScheduleInput {
    pub name: String,
    pub description: Option<String>,
    pub effective_from: i64,
    pub payload: PricingSchedulePayloadV1,
}

#[derive(Clone)]
pub struct UpdatePricingScheduleInput {
    pub expected_revision: i64,
    pub name: String,
    pub description: Option<String>,
    pub archive: bool,
}

#[derive(Clone)]
pub struct PublishPricingScheduleInput {
    pub expected_revision: i64,
    pub effective_from: i64,
    pub payload: PricingSchedulePayloadV1,
}

#[derive(Clone)]
pub struct PreviewPricingScheduleInput {
    pub pricing_at: i64,
    pub payload: Option<PricingSchedulePayloadV1>,
    pub version_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PricingScheduleVersionDetail {
    pub id: i64,
    pub effective_from: i64,
    pub created_at: i64,
    pub cancelled_at: Option<i64>,
    pub cancellation_reason: Option<String>,
    pub schema_version: u32,
    pub payload_sha256: String,
    pub payload: PricingSchedulePayloadV1,
}

#[derive(Debug, Clone, Serialize)]
pub struct PricingScheduleDetail {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub revision: i64,
    pub effective_version_id: Option<i64>,
    pub future_version_id: Option<i64>,
    pub archived_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
    pub versions: Vec<PricingScheduleVersionDetail>,
    pub referencing_rate_cards: Vec<ReferencingRateCardVersion>,
    pub current_reference_count: usize,
    pub future_reference_count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct PricingScheduleListPage {
    pub page: usize,
    pub page_size: usize,
    pub total: usize,
    pub items: Vec<PricingScheduleDetail>,
}

#[derive(Clone)]
pub struct PricingScheduleAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
}

impl PricingScheduleAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self { mutation_runner }
    }

    pub async fn list(
        &self,
        page: usize,
        page_size: usize,
        name: Option<String>,
        include_archived: bool,
    ) -> Result<PricingScheduleListPage, PricingScheduleAdminError> {
        if page == 0 || !(1..=100).contains(&page_size) {
            return Err(PricingScheduleAdminError::InvalidInput(
                "page and page_size are out of range".into(),
            ));
        }
        let now = now();
        let db = self.mutation_runner.database();
        let mut aggregates = PricingScheduleRepository::list(&db, now).await?;
        if let Some(name) = name {
            let name = name.to_lowercase();
            aggregates.retain(|value| value.root.name.to_lowercase().contains(&name));
        }
        if !include_archived {
            aggregates.retain(|value| value.root.archived_at.is_none());
        }
        aggregates.sort_by(|left, right| {
            left.root
                .name
                .cmp(&right.root.name)
                .then(left.root.id.cmp(&right.root.id))
        });
        let total = aggregates.len();
        let start = page.saturating_sub(1).saturating_mul(page_size);
        let mut items = Vec::new();
        for aggregate in aggregates.into_iter().skip(start).take(page_size) {
            items.push(project_detail(&db, aggregate, now).await?);
        }
        Ok(PricingScheduleListPage {
            page,
            page_size,
            total,
            items,
        })
    }

    pub async fn get(
        &self,
        schedule_id: i64,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        let now = now();
        let db = self.mutation_runner.database();
        project_detail(
            &db,
            PricingScheduleRepository::get(&db, schedule_id, now).await?,
            now,
        )
        .await
    }

    #[cfg(test)]
    pub async fn create(
        &self,
        input: CreatePricingScheduleInput,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        self.create_with_actor(MutationCommandActor::HistoricalFixture, input)
            .await
    }

    pub(crate) async fn create_audited(
        &self,
        actor: &VerifiedOperationActor,
        input: CreatePricingScheduleInput,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::PricingScheduleCreate,
                None,
                service.create_with_actor(command_actor, input),
                schedule_failure,
            )
            .await
        })
        .await
        .map_err(|error| PricingScheduleAdminError::Internal(error.to_string()))?
    }

    async fn create_with_actor(
        &self,
        actor: MutationCommandActor,
        input: CreatePricingScheduleInput,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        let runner = Arc::clone(&self.mutation_runner);
        let catalog = self.mutation_runner.catalog();
        let db = self.mutation_runner.database();
        tokio::spawn(async move {
            let now = now();
            let id = db.id_generator().generate_id();
            let version_id = db.id_generator().generate_id();
            let payload = ValidatedPricingScheduleV1::try_new(input.payload)?;
            let aggregate = PricingScheduleAggregateV2 {
                root: PricingScheduleRootV2 {
                    id,

                    name: normalize_schedule_name(&input.name)?,
                    description: input.description,

                    revision: 0,
                    created_at: now,
                    updated_at: now,
                    archived_at: None,
                },
                versions: vec![PricingScheduleVersionV2 {
                    id: version_id,
                    schedule_id: id,

                    effective_from: input.effective_from,
                    created_at: now,
                    cancelled_at: None,
                    cancellation_reason: None,
                    schema_version: PRICING_SCHEDULE_SCHEMA_VERSION,
                    canonical_payload: payload.canonical().to_owned(),
                    payload_digest: payload.digest(),
                }],
            };
            aggregate.validate(now)?;
            let audit = actor.prepare(
                &runner,
                OperationKind::PricingScheduleCreate,
                OperationTarget::PricingSchedule { id: id },
                AuditSummary::Pricing {
                    version_id: Some(OperationId::new(version_id).expect("generated ID")),
                    factor_ppm: None,
                    currency: None,
                    effective_from: Some(input.effective_from),
                },
                Some(0),
                OperationLinks::default(),
            )?;
            let detail = project_detail(&db, aggregate.clone(), now).await?;
            let fence = catalog.begin_pricing_schedule_mutation(id).await;
            if let Err(error) = audited_repository_write!(
                audit,
                PricingScheduleRepository,
                insert_with_initial_version,
                insert_with_initial_version_audited,
                (&db, aggregate, now)
            ) {
                catalog
                    .recover_pricing_schedule_after_error(fence, now, &error)
                    .await;
                return Err(error.into());
            }
            let sync = catalog
                .finish_pricing_schedule_mutation_committed(fence, now)
                .await;
            audit.record_sync(&runner, sync.is_ok()).await;
            sync?;
            Ok(detail)
        })
        .await
        .map_err(|error| PricingScheduleAdminError::Internal(error.to_string()))?
    }

    #[cfg(test)]
    pub async fn update(
        &self,
        id: i64,
        input: UpdatePricingScheduleInput,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        self.update_with_actor(MutationCommandActor::HistoricalFixture, id, input)
            .await
    }

    pub(crate) async fn update_audited(
        &self,
        actor: &VerifiedOperationActor,
        id: i64,
        input: UpdatePricingScheduleInput,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::PricingScheduleUpdate,
                Some(id),
                service.update_with_actor(command_actor, id, input),
                schedule_failure,
            )
            .await
        })
        .await
        .map_err(|error| PricingScheduleAdminError::Internal(error.to_string()))?
    }

    async fn update_with_actor(
        &self,
        actor: MutationCommandActor,
        id: i64,
        input: UpdatePricingScheduleInput,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        let runner = Arc::clone(&self.mutation_runner);
        let catalog = self.mutation_runner.catalog();
        let db = self.mutation_runner.database();
        tokio::spawn(async move {
            let normalized_name = normalize_schedule_name(&input.name)?;
            let now = now();
            let new_revision = input.expected_revision.checked_add(1).ok_or_else(|| {
                PricingScheduleAdminError::InvalidInput("revision overflow".into())
            })?;
            let audit = actor.prepare(
                &runner,
                OperationKind::PricingScheduleUpdate,
                OperationTarget::PricingSchedule { id: id },
                AuditSummary::Pricing {
                    version_id: None,
                    factor_ppm: None,
                    currency: None,
                    effective_from: None,
                },
                Some(new_revision),
                OperationLinks::default(),
            )?;
            let fence = catalog.begin_pricing_schedule_mutation(id).await;
            let aggregate = match PricingScheduleRepository::get(&db, id, now).await {
                Ok(value) => value,
                Err(error) => {
                    catalog
                        .finish_pricing_schedule_mutation_uncommitted(fence)
                        .await;
                    return Err(error.into());
                }
            };
            if input.archive {
                if let Err(error) = aggregate.validate_archive(input.expected_revision, now) {
                    catalog
                        .finish_pricing_schedule_mutation_uncommitted(fence)
                        .await;
                    return Err(error.into());
                }
            }
            let root = PricingScheduleRootV2 {
                name: normalized_name,
                description: input.description,
                revision: new_revision,
                updated_at: now,
                archived_at: if input.archive {
                    Some(now)
                } else {
                    aggregate.root.archived_at
                },
                ..aggregate.root
            };
            let projected = PricingScheduleAggregateV2 {
                root: root.clone(),
                versions: aggregate.versions,
            };
            let detail = match project_detail(&db, projected, now).await {
                Ok(value) => value,
                Err(error) => {
                    catalog
                        .finish_pricing_schedule_mutation_uncommitted(fence)
                        .await;
                    return Err(error);
                }
            };
            if let Err(error) = audited_repository_write!(
                audit,
                PricingScheduleRepository,
                update_root,
                update_root_audited,
                (&db, root, input.expected_revision, now)
            ) {
                catalog
                    .recover_pricing_schedule_after_error(fence, now, &error)
                    .await;
                return Err(error.into());
            }
            let sync = catalog
                .finish_pricing_schedule_mutation_committed(fence, now)
                .await;
            audit.record_sync(&runner, sync.is_ok()).await;
            sync?;
            Ok(detail)
        })
        .await
        .map_err(|error| PricingScheduleAdminError::Internal(error.to_string()))?
    }

    #[cfg(test)]
    pub async fn publish(
        &self,
        id: i64,
        input: PublishPricingScheduleInput,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        self.publish_with_actor(MutationCommandActor::HistoricalFixture, id, input)
            .await
    }

    pub(crate) async fn publish_audited(
        &self,
        actor: &VerifiedOperationActor,
        id: i64,
        input: PublishPricingScheduleInput,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::PricingScheduleVersionCreate,
                Some(id),
                service.publish_with_actor(command_actor, id, input),
                schedule_failure,
            )
            .await
        })
        .await
        .map_err(|error| PricingScheduleAdminError::Internal(error.to_string()))?
    }

    async fn publish_with_actor(
        &self,
        actor: MutationCommandActor,
        id: i64,
        input: PublishPricingScheduleInput,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        let runner = Arc::clone(&self.mutation_runner);
        let catalog = self.mutation_runner.catalog();
        let db = self.mutation_runner.database();
        tokio::spawn(async move {
            let now = now();
            let payload = ValidatedPricingScheduleV1::try_new(input.payload)?;
            let version_id = db.id_generator().generate_id();
            let new_revision = input.expected_revision.checked_add(1).ok_or_else(|| {
                PricingScheduleAdminError::InvalidInput("revision overflow".into())
            })?;
            let audit = actor.prepare(
                &runner,
                OperationKind::PricingScheduleVersionCreate,
                OperationTarget::PricingSchedule { id: id },
                AuditSummary::Pricing {
                    version_id: Some(OperationId::new(version_id).expect("generated ID")),
                    factor_ppm: None,
                    currency: None,
                    effective_from: Some(input.effective_from),
                },
                Some(new_revision),
                OperationLinks::default(),
            )?;
            let fence = catalog.begin_pricing_schedule_mutation(id).await;
            let mut aggregate = match PricingScheduleRepository::get(&db, id, now).await {
                Ok(value) => value,
                Err(error) => {
                    catalog
                        .finish_pricing_schedule_mutation_uncommitted(fence)
                        .await;
                    return Err(error.into());
                }
            };
            let plan = match aggregate.plan_version(
                input.expected_revision,
                version_id,
                input.effective_from,
                payload,
                now,
            ) {
                Ok(plan) => plan,
                Err(error) => {
                    catalog
                        .finish_pricing_schedule_mutation_uncommitted(fence)
                        .await;
                    return Err(error.into());
                }
            };
            let cyder_domain::cost::pricing_schedule::v2::PricingScheduleVersionPlanV2::Create {
                ref version,
                ..
            } = plan;
            aggregate.root.revision = new_revision;
            aggregate.root.updated_at = now;
            aggregate.versions.push(version.clone());
            let detail = match project_detail(&db, aggregate, now).await {
                Ok(value) => value,
                Err(error) => {
                    catalog
                        .finish_pricing_schedule_mutation_uncommitted(fence)
                        .await;
                    return Err(error);
                }
            };
            if let Err(error) = audited_repository_write!(
                audit,
                PricingScheduleRepository,
                commit_version,
                commit_version_audited,
                (&db, id, plan, now)
            ) {
                catalog
                    .recover_pricing_schedule_after_error(fence, now, &error)
                    .await;
                return Err(error.into());
            }
            let sync = catalog
                .finish_pricing_schedule_mutation_committed(fence, now)
                .await;
            audit.record_sync(&runner, sync.is_ok()).await;
            sync?;
            Ok(detail)
        })
        .await
        .map_err(|error| PricingScheduleAdminError::Internal(error.to_string()))?
    }

    #[cfg(test)]
    pub async fn cancel(
        &self,
        id: i64,
        version_id: i64,
        expected_revision: i64,
        reason: String,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        self.cancel_with_actor(
            MutationCommandActor::HistoricalFixture,
            id,
            version_id,
            expected_revision,
            reason,
        )
        .await
    }

    pub(crate) async fn cancel_audited(
        &self,
        actor: &VerifiedOperationActor,
        id: i64,
        version_id: i64,
        expected_revision: i64,
        reason: String,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        actor.mark_command_started();
        let evidence_actor = actor.clone();
        let command_actor = MutationCommandActor::Verified(actor.clone());
        let service = self.clone();
        super::await_cancellation_safe(async move {
            super::audit::record_failed_command(
                &service.mutation_runner,
                &evidence_actor,
                OperationKind::PricingScheduleVersionCancel,
                Some(id),
                service.cancel_with_actor(command_actor, id, version_id, expected_revision, reason),
                schedule_failure,
            )
            .await
        })
        .await
        .map_err(|error| PricingScheduleAdminError::Internal(error.to_string()))?
    }

    async fn cancel_with_actor(
        &self,
        actor: MutationCommandActor,
        id: i64,
        version_id: i64,
        expected_revision: i64,
        reason: String,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        let runner = Arc::clone(&self.mutation_runner);
        let catalog = self.mutation_runner.catalog();
        let db = self.mutation_runner.database();
        tokio::spawn(async move {
            let now = now();
            let fence = catalog.begin_pricing_schedule_mutation(id).await;
            let mut aggregate = match PricingScheduleRepository::get(&db, id, now).await {
                Ok(value) => value,
                Err(error) => {
                    catalog
                        .finish_pricing_schedule_mutation_uncommitted(fence)
                        .await;
                    return Err(error.into());
                }
            };
            let plan = match aggregate.plan_cancel(expected_revision, version_id, now, reason) {
                Ok(plan) => plan,
                Err(error) => {
                    catalog
                        .finish_pricing_schedule_mutation_uncommitted(fence)
                        .await;
                    return Err(error.into());
                }
            };
            let cyder_domain::cost::pricing_schedule::v2::PricingScheduleCancellationPlanV2::Cancel {
                new_revision,
                ref reason,
                ..
            } = plan;
            // plan_cancel already resolved the version in this fenced snapshot.
            let version = aggregate
                .versions
                .iter_mut()
                .find(|value| value.id == version_id)
                .expect("validated cancellation version");
            let effective_from = version.effective_from;
            version.cancelled_at = Some(now);
            version.cancellation_reason = Some(reason.clone());
            aggregate.root.revision = new_revision;
            aggregate.root.updated_at = now;
            let audit = match actor.prepare(
                &runner,
                OperationKind::PricingScheduleVersionCancel,
                OperationTarget::PricingSchedule { id: id },
                AuditSummary::Pricing {
                    version_id: Some(OperationId::new(version_id).expect("validated version ID")),
                    factor_ppm: None,
                    currency: None,
                    effective_from: Some(effective_from),
                },
                Some(new_revision),
                OperationLinks::default(),
            ) {
                Ok(value) => value,
                Err(error) => {
                    catalog
                        .finish_pricing_schedule_mutation_uncommitted(fence)
                        .await;
                    return Err(error.into());
                }
            };
            let detail = match project_detail(&db, aggregate, now).await {
                Ok(value) => value,
                Err(error) => {
                    catalog
                        .finish_pricing_schedule_mutation_uncommitted(fence)
                        .await;
                    return Err(error);
                }
            };
            if let Err(error) = audited_repository_write!(
                audit,
                PricingScheduleRepository,
                cancel_version,
                cancel_version_audited,
                (&db, id, plan)
            ) {
                catalog
                    .recover_pricing_schedule_after_error(fence, now, &error)
                    .await;
                if matches!(error, PricingSchedulePersistenceError::Referenced) {
                    return Err(PricingScheduleAdminError::Referenced(
                        PricingScheduleRepository::list_referencing_rate_cards(&db, id, now)
                            .await?,
                    ));
                }
                return Err(error.into());
            }
            let sync = catalog
                .finish_pricing_schedule_mutation_committed(fence, now)
                .await;
            audit.record_sync(&runner, sync.is_ok()).await;
            sync?;
            Ok(detail)
        })
        .await
        .map_err(|error| PricingScheduleAdminError::Internal(error.to_string()))?
    }

    pub async fn preview(
        &self,
        input: PreviewPricingScheduleInput,
    ) -> Result<PricingSchedulePreviewV1, PricingScheduleAdminError> {
        match (input.payload, input.version_id) {
            (Some(payload), None) => Ok(ValidatedPricingScheduleV1::try_new(payload)?.preview_at(
                input.pricing_at,
                None,
                None,
            )?),
            (None, Some(version_id)) => {
                let (_, version) = PricingScheduleRepository::get_version(
                    &self.mutation_runner.database(),
                    version_id,
                    now(),
                )
                .await?;
                Ok(version.preview_at(input.pricing_at)?)
            }
            _ => Err(PricingScheduleAdminError::InvalidInput(
                "provide exactly one of payload or version_id".into(),
            )),
        }
    }

    pub fn catalog(&self) -> Arc<CatalogService> {
        self.mutation_runner.catalog()
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis().max(0)
}

async fn project_detail(
    db: &cyder_database::runtime::DatabaseRuntime,
    mut aggregate: PricingScheduleAggregateV2,
    now: i64,
) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
    let references =
        PricingScheduleRepository::list_referencing_rate_cards(db, aggregate.root.id, now).await?;
    let effective_version_id = aggregate.effective_version(now).ok().map(|value| value.id);
    let future_version_id = aggregate
        .versions
        .iter()
        .find(|value| value.cancelled_at.is_none() && value.effective_from > now)
        .map(|value| value.id);
    let current_reference_count = references
        .iter()
        .filter(|value| value.phase == RateCardReferencePhase::Current)
        .count();
    let future_reference_count = references
        .iter()
        .filter(|value| value.phase == RateCardReferencePhase::Future)
        .count();
    aggregate
        .versions
        .sort_by_key(|version| (version.effective_from, version.id));
    let versions = aggregate
        .versions
        .into_iter()
        .map(|version| {
            let payload = version.validated_payload()?.payload().clone();
            Ok(PricingScheduleVersionDetail {
                id: version.id,

                effective_from: version.effective_from,
                created_at: version.created_at,
                cancelled_at: version.cancelled_at,
                cancellation_reason: version.cancellation_reason,
                schema_version: version.schema_version,
                payload_sha256: version.payload_digest.to_hex(),
                payload,
            })
        })
        .collect::<Result<Vec<_>, PricingScheduleAdminError>>()?;
    Ok(PricingScheduleDetail {
        id: aggregate.root.id,

        name: aggregate.root.name,
        description: aggregate.root.description,
        revision: aggregate.root.revision,

        effective_version_id,
        future_version_id,
        archived_at: aggregate.root.archived_at,
        created_at: aggregate.root.created_at,
        updated_at: aggregate.root.updated_at,
        versions,
        referencing_rate_cards: references,
        current_reference_count,
        future_reference_count,
    })
}

fn schedule_failure(error: &PricingScheduleAdminError) -> Option<OperationResult> {
    match error {
        PricingScheduleAdminError::Persistence(PricingSchedulePersistenceError::Persistence(
            error,
        )) => super::audit::persistence_failure(error),
        PricingScheduleAdminError::Persistence(
            PricingSchedulePersistenceError::RevisionConflict,
        )
        | PricingScheduleAdminError::Contract(PricingScheduleError::RevisionConflict)
        | PricingScheduleAdminError::Persistence(PricingSchedulePersistenceError::Referenced)
        | PricingScheduleAdminError::Referenced(_) => Some(OperationResult::Conflict),
        PricingScheduleAdminError::Persistence(PricingSchedulePersistenceError::Inconsistent)
        | PricingScheduleAdminError::Contract(_)
        | PricingScheduleAdminError::InvalidInput(_) => Some(OperationResult::InvalidInput),
        PricingScheduleAdminError::AuditUnavailable(_) => Some(OperationResult::StorageUnavailable),
        PricingScheduleAdminError::Catalog(PricingScheduleCatalogError::CommittedSync {
            ..
        })
        | PricingScheduleAdminError::Internal(_) => None,
        PricingScheduleAdminError::Catalog(_) => Some(OperationResult::StorageUnavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::now;
    use cyder_domain::cost::pricing_schedule::PricingScheduleError;
    use std::sync::Arc;

    use cyder_database::TestDatabase;
    use cyder_domain::cost::pricing_schedule::{
        BaseDayKindV1, BaseRuleV1, MatchReasonV1, MinuteIntervalV1, PricingSchedulePayloadV1,
    };

    use crate::service::catalog::CatalogService;

    use super::{
        AdminMutationRunner, CreatePricingScheduleInput, PreviewPricingScheduleInput,
        PricingScheduleAdminError, PricingScheduleAdminService, PublishPricingScheduleInput,
        UpdatePricingScheduleInput,
    };

    fn payload() -> PricingSchedulePayloadV1 {
        PricingSchedulePayloadV1 {
            timezone: "Asia/Shanghai".into(),
            rules: vec![BaseRuleV1 {
                rule_key: "every".into(),
                name: "Every day".into(),
                day_kind: BaseDayKindV1::EveryDay,
                intervals: vec![MinuteIntervalV1 {
                    start_minute: 0,
                    end_minute: 1440,
                }],
            }],
            include_dates: vec![],
            exclude_dates: vec![],
        }
    }

    #[tokio::test]
    async fn manager_publication_preview_cas_and_archive_keep_runtime_trusted() {
        let db = TestDatabase::new_sqlite_phase1_for_test(
            "admin-pricing-schedule.sqlite",
            1_700_000_000_000,
        )
        .await;
        let catalog = Arc::new(CatalogService::new(db.runtime(), true).await);
        let service = PricingScheduleAdminService::new(Arc::new(AdminMutationRunner::new(
            Arc::clone(&catalog),
        )));
        let first_effective = chrono::Utc::now().timestamp_millis() + 1000;
        let created = service
            .create(CreatePricingScheduleInput {
                name: "Shared".into(),
                description: None,
                effective_from: first_effective,
                payload: payload(),
            })
            .await
            .unwrap();
        assert_eq!(created.revision, 0);
        assert_eq!(created.versions.len(), 1);
        assert_eq!(catalog.pricing_generation(), 2);
        let draft = service
            .preview(PreviewPricingScheduleInput {
                pricing_at: first_effective,
                payload: Some(payload()),
                version_id: None,
            })
            .await
            .unwrap();
        assert_eq!(draft.reason, MatchReasonV1::BaseRule);
        let published = service
            .preview(PreviewPricingScheduleInput {
                pricing_at: first_effective,
                payload: None,
                version_id: Some(created.versions[0].id),
            })
            .await
            .unwrap();
        assert_eq!(published.reason, MatchReasonV1::BaseRule);
        assert_eq!(published.schedule_id, Some(created.id));
        assert!(matches!(
            service
                .preview(PreviewPricingScheduleInput {
                    pricing_at: first_effective,
                    payload: Some(payload()),
                    version_id: Some(1),
                })
                .await,
            Err(PricingScheduleAdminError::InvalidInput(_))
        ));
        let page = service
            .list(1, 20, Some("shared".into()), false)
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].id, created.id);
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
        let future = chrono::Utc::now().timestamp_millis() + 1000;
        let second = service
            .publish(
                created.id,
                PublishPricingScheduleInput {
                    expected_revision: 0,
                    effective_from: future,
                    payload: payload(),
                },
            )
            .await
            .unwrap();
        assert_eq!(second.revision, 1);
        assert_eq!(second.versions.len(), 2);
        assert_eq!(catalog.pricing_generation(), 4);
        assert!(matches!(
            service
                .publish(
                    created.id,
                    PublishPricingScheduleInput {
                        expected_revision: 0,
                        effective_from: future + 1000,
                        payload: payload(),
                    }
                )
                .await,
            Err(PricingScheduleAdminError::Contract(_))
        ));
        assert_eq!(catalog.pricing_generation(), 6);
        let (timeline, _) = catalog
            .get_pricing_schedule_timeline(created.id, chrono::Utc::now().timestamp_millis())
            .await
            .unwrap();
        assert_eq!(timeline.versions.len(), 2);
        let archived = service
            .update(
                created.id,
                UpdatePricingScheduleInput {
                    expected_revision: 1,

                    name: "Renamed".into(),
                    description: Some("Archived".into()),
                    archive: true,
                },
            )
            .await
            .unwrap();
        assert!(archived.archived_at.is_some());
        assert_eq!(catalog.pricing_generation(), 8);
        assert!(matches!(
            service
                .update(
                    created.id,
                    UpdatePricingScheduleInput {
                        expected_revision: 2,
                        name: archived.name.clone(),
                        description: archived.description.clone(),
                        archive: true
                    }
                )
                .await,
            Err(PricingScheduleAdminError::Contract(
                PricingScheduleError::Archived
            ))
        ));
        assert_eq!(
            catalog
                .get_pricing_schedule_timeline(created.id, now())
                .await
                .unwrap()
                .0
                .root
                .archived_at,
            archived.archived_at
        );
        let generation = catalog.pricing_generation();
        assert!(matches!(
            service
                .update(
                    created.id,
                    UpdatePricingScheduleInput {
                        expected_revision: 2,
                        name: "   ".into(),
                        description: None,
                        archive: false
                    }
                )
                .await,
            Err(PricingScheduleAdminError::Contract(
                PricingScheduleError::InvalidMetadata
            ))
        ));
        assert_eq!(catalog.pricing_generation(), generation);
        assert!(
            catalog
                .get_pricing_schedule_timeline(created.id, now())
                .await
                .is_ok()
        );

        assert_eq!(service.list(1, 20, None, false).await.unwrap().total, 0);
        assert!(matches!(
            service
                .publish(
                    created.id,
                    PublishPricingScheduleInput {
                        expected_revision: 2,
                        effective_from: future + 2000,
                        payload: payload(),
                    }
                )
                .await,
            Err(PricingScheduleAdminError::Contract(_))
        ));
        db.runtime().close_and_drain().await;
    }
}
