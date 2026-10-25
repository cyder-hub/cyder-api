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

use super::mutation::AdminMutationRunner;
use crate::service::operation_audit::{
    CommittedChanges, ResultFailure, ResultRecord, VerifiedOperationActor,
};
use cyder_domain::operation_audit::records::*;
use cyder_domain::user::UserOperation;

#[derive(Debug, thiserror::Error)]
pub enum RateCardAdminError {
    #[error("pricing management permission is required")]
    PermissionDenied,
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
    record: Option<CommittedChanges>,
}

impl RateCardAdminService {
    pub(crate) fn new(mutation_runner: Arc<AdminMutationRunner>) -> Self {
        Self {
            mutation_runner,
            record: None,
        }
    }
    async fn recorded<T, F, Fut>(
        &self,
        actor: &VerifiedOperationActor,
        kind: OperationKind,
        target_id: Option<i64>,
        operation: F,
    ) -> Result<T, RateCardAdminError>
    where
        T: Send + 'static,
        F: FnOnce(Self) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<T, RateCardAdminError>> + Send + 'static,
    {
        let record = ResultRecord::new(
            self.mutation_runner.operation_records(),
            actor,
            kind,
            target_id,
        );
        let mut service = self.clone();
        service.record = Some(record.committed.clone());
        super::await_cancellation_safe(async move {
            let result = operation(service).await;
            record
                .finish(result.as_ref().err().map(record_failure))
                .await;
            result
        })
        .await
        .map_err(|error| RateCardAdminError::Internal(error.to_string()))?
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

    #[cfg(test)]
    pub async fn create_v5(
        &self,
        input: CreateRateCardV5Input,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        self.create_v5_owned(input).await
    }
    #[cfg(test)]
    pub async fn create_adjustment(
        &self,
        input: CreatePricingAdjustmentInput,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        self.create_adjustment_owned(input).await
    }

    pub(crate) async fn create_v5_audited(
        &self,
        actor: &VerifiedOperationActor,
        input: CreateRateCardV5Input,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        if actor.permission() != UserOperation::PricingManagement {
            return Err(RateCardAdminError::PermissionDenied);
        }
        self.recorded(
            actor,
            OperationKind::RateCardCreate,
            None,
            move |service| async move { service.create_v5_owned(input).await },
        )
        .await
    }

    async fn create_v5_owned(
        &self,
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
        let record = self.record.clone();
        self.write(async move {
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
            let detail = project_rate_card(aggregate.clone())?;
            RateCards::insert_with_initial_version(&database, aggregate, now).await?;
            if let Some(record) = &record {
                record.applied(Some(id), || {
                    Ok(Changes {
                        fields: vec![FieldChange::Name(ValueChange {
                            before: None,
                            after: Some(detail.name.clone()),
                        })],
                        versions: vec![VersionReference::Advanced {
                            version_kind: VersionKind::RateCard,
                            before: None,
                            after: EntityId::new(version_id)?,
                        }],
                        lifecycle: vec![LifecycleChange::Created],
                        ..Default::default()
                    })
                });
            }
            Ok(detail)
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

    pub(crate) async fn create_version_v5_audited(
        &self,
        actor: &VerifiedOperationActor,
        id: i64,
        input: CreateRateCardVersionV5Input,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        if actor.permission() != UserOperation::PricingManagement {
            return Err(RateCardAdminError::PermissionDenied);
        }
        self.recorded(
            actor,
            OperationKind::RateCardVersionCreate,
            Some(id),
            move |service| async move { service.create_version_v5_owned(id, input).await },
        )
        .await
    }

    async fn create_version_v5_owned(
        &self,
        id: i64,
        input: CreateRateCardVersionV5Input,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let catalog = self.mutation_runner.catalog();
        let record = self.record.clone();
        self.write(async move {
            let now = chrono::Utc::now().timestamp_millis().max(0);
            let mut aggregate = RateCards::get(&database, id, now).await?;
            let previous = aggregate
                .versions
                .iter()
                .filter(|version| version.cancelled_at.is_none())
                .max_by_key(|version| (version.effective_from, version.id))
                .map(|version| version.id);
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
            let version_id = version.id;
            aggregate.root.revision = new_revision;
            aggregate.root.updated_at = now;
            aggregate.versions.push(version.clone());
            let detail = project_rate_card(aggregate)?;
            RateCards::commit_version(&database, id, plan, now).await?;
            if let Some(record) = &record {
                record.applied(Some(id), || {
                    Ok(Changes {
                        versions: vec![VersionReference::Advanced {
                            version_kind: VersionKind::RateCard,
                            before: previous.map(EntityId::new).transpose()?,
                            after: EntityId::new(version_id)?,
                        }],
                        ..Default::default()
                    })
                });
            }
            Ok(detail)
        })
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
        if actor.permission() != UserOperation::PricingManagement {
            return Err(RateCardAdminError::PermissionDenied);
        }
        self.recorded(
            actor,
            OperationKind::RateCardVersionCancel,
            Some(id),
            move |service| async move {
                service
                    .cancel_version_owned(id, version_id, expected_revision, reason)
                    .await
            },
        )
        .await
    }

    async fn cancel_version_owned(
        &self,
        id: i64,
        version_id: i64,
        expected_revision: i64,
        reason: String,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let record = self.record.clone();
        self.write(async move {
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
            version.cancelled_at = Some(now);
            version.cancellation_reason = Some(reason.clone());
            aggregate.root.revision = new_revision;
            aggregate.root.updated_at = now;
            let detail = project_rate_card(aggregate)?;
            RateCards::cancel_version(&database, id, plan).await?;
            if let Some(record) = &record {
                record.applied(Some(id), || {
                    Ok(Changes {
                        versions: vec![VersionReference::Retained {
                            version_kind: VersionKind::RateCard,
                            id: EntityId::new(version_id)?,
                        }],
                        lifecycle: vec![LifecycleChange::VersionCancelled],
                        ..Default::default()
                    })
                });
            }
            Ok(detail)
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

    pub(crate) async fn create_adjustment_audited(
        &self,
        actor: &VerifiedOperationActor,
        input: CreatePricingAdjustmentInput,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        if actor.permission() != UserOperation::PricingManagement {
            return Err(RateCardAdminError::PermissionDenied);
        }
        self.recorded(
            actor,
            OperationKind::PricingAdjustmentCreate,
            None,
            move |service| async move { service.create_adjustment_owned(input).await },
        )
        .await
    }

    async fn create_adjustment_owned(
        &self,
        input: CreatePricingAdjustmentInput,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        CatalogV2Repository::get_model(&database, input.model_id).await?;
        let record = self.record.clone();
        self.write(async move {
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
            let detail = project_adjustment(value.clone(), now);
            CatalogV2Repository::insert_adjustment(&database, value).await?;
            if let Some(record) = &record {
                record.applied(Some(detail.id), || {
                    Ok(Changes {
                        owner: Some(RelatedOwner::PhysicalModel(EntityId::new(detail.model_id)?)),
                        fields: vec![
                            FieldChange::AdjustmentFactorPpm(ValueChange {
                                before: None,
                                after: Some(
                                    u32::try_from(detail.factor_ppm)
                                        .map_err(|_| RecordError::InvalidChange)?,
                                ),
                            }),
                            FieldChange::StartsAt(ValueChange {
                                before: None,
                                after: Some(detail.starts_at),
                            }),
                            FieldChange::EndsAt(ValueChange {
                                before: None,
                                after: Some(detail.ends_at),
                            }),
                        ],
                        lifecycle: vec![LifecycleChange::Created],
                        ..Default::default()
                    })
                });
            }
            Ok(detail)
        })
        .await
    }

    pub(crate) async fn stop_adjustment_audited(
        &self,
        actor: &VerifiedOperationActor,
        id: i64,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        if actor.permission() != UserOperation::PricingManagement {
            return Err(RateCardAdminError::PermissionDenied);
        }
        self.recorded(
            actor,
            OperationKind::PricingAdjustmentStop,
            Some(id),
            move |service| async move { service.stop_adjustment_owned(id).await },
        )
        .await
    }

    async fn stop_adjustment_owned(
        &self,
        id: i64,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let record = self.record.clone();
        self.write(async move {
            let stopped_at = chrono::Utc::now().timestamp_millis().max(0);
            let value = CatalogV2Repository::list_adjustments(&database, None)
                .await?
                .into_iter()
                .find(|value| value.id == id)
                .ok_or_else(|| RateCardAdminError::NotFound(None))?;
            let value = value.plan_stop_at(stopped_at)?;
            let detail = project_adjustment(value, stopped_at);
            CatalogV2Repository::stop_adjustment(&database, id, stopped_at).await?;
            if let Some(record) = &record {
                record.applied(Some(id), || {
                    Ok(Changes {
                        owner: Some(RelatedOwner::PhysicalModel(EntityId::new(detail.model_id)?)),
                        lifecycle: vec![LifecycleChange::Stopped],
                        ..Default::default()
                    })
                });
            }
            Ok(detail)
        })
        .await
    }

    pub(crate) async fn delete_adjustment_audited(
        &self,
        actor: &VerifiedOperationActor,
        id: i64,
    ) -> Result<(), RateCardAdminError> {
        if actor.permission() != UserOperation::PricingManagement {
            return Err(RateCardAdminError::PermissionDenied);
        }
        self.recorded(
            actor,
            OperationKind::PricingAdjustmentDelete,
            Some(id),
            move |service| async move { service.delete_adjustment_owned(id).await },
        )
        .await
    }

    async fn delete_adjustment_owned(&self, id: i64) -> Result<(), RateCardAdminError> {
        let database = self.mutation_runner.database();
        let record = self.record.clone();
        self.write(async move {
            let now = chrono::Utc::now().timestamp_millis().max(0);
            let _value = CatalogV2Repository::list_adjustments(&database, None)
                .await?
                .into_iter()
                .find(|value| value.id == id)
                .ok_or_else(|| RateCardAdminError::NotFound(None))?;
            CatalogV2Repository::delete_adjustment(&database, id, now).await?;
            if let Some(record) = &record {
                record.applied(Some(id), || {
                    Ok(Changes {
                        owner: Some(RelatedOwner::PhysicalModel(EntityId::new(_value.model_id)?)),
                        lifecycle: vec![LifecycleChange::Deleted],
                        ..Default::default()
                    })
                });
            }
            Ok(())
        })
        .await
    }
}

fn record_failure(error: &RateCardAdminError) -> ResultFailure {
    match error {
        RateCardAdminError::Lifecycle(RateCardLifecycleErrorV5::RevisionConflict)
        | RateCardAdminError::Contract(RateCardV2Error::RevisionConflict)
        | RateCardAdminError::Persistence(CatalogV2PersistenceError::RevisionConflict) => {
            ResultFailure::Failed(FailureReason::Conflict)
        }
        RateCardAdminError::Persistence(CatalogV2PersistenceError::Persistence(error)) => {
            ResultFailure::persistence(error)
        }
        RateCardAdminError::Persistence(CatalogV2PersistenceError::Inconsistent) => {
            ResultFailure::Unknown(UnknownReason::ResultUnavailable)
        }
        RateCardAdminError::NotFound(_) => ResultFailure::Failed(FailureReason::NotFound),
        RateCardAdminError::Internal(_) => ResultFailure::Unknown(UnknownReason::CompletionLost),
        _ => ResultFailure::Failed(FailureReason::BusinessRejected),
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
