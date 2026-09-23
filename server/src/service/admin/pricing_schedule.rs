use std::sync::Arc;

use cyder_database::pricing_schedule::{
    PricingSchedulePersistenceError, PricingScheduleRepository, RateCardReferencePhase,
    ReferencingRateCardVersion,
};
use cyder_domain::cost::pricing_schedule::{
    PRICING_SCHEDULE_SCHEMA_VERSION, PricingScheduleAggregateV1, PricingScheduleError,
    PricingSchedulePayloadV1, PricingSchedulePreviewV1, PricingScheduleRootV1,
    PricingScheduleVersionV1, ValidatedPricingScheduleV1,
};
use serde::Serialize;

use super::mutation::AdminMutationRunner;
use crate::service::catalog::{CatalogService, PricingScheduleCatalogError};

#[derive(Debug, thiserror::Error)]
pub enum PricingScheduleAdminError {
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
    pub name_key: String,
    pub name: String,
    pub description: Option<String>,
    pub effective_from: i64,
    pub payload: PricingSchedulePayloadV1,
}

#[derive(Clone)]
pub struct UpdatePricingScheduleInput {
    pub expected_revision: i64,
    pub name_key: String,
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
    pub version_no: i64,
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
    pub name_key: String,
    pub name: String,
    pub description: Option<String>,
    pub revision: i64,
    pub current_version_id: Option<i64>,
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
            aggregates.retain(|value| {
                value.root.name.to_lowercase().contains(&name)
                    || value.root.name_key.contains(&name)
            });
        }
        if !include_archived {
            aggregates.retain(|value| value.root.archived_at.is_none());
        }
        aggregates.sort_by(|left, right| {
            left.root
                .name_key
                .cmp(&right.root.name_key)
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

    pub async fn create(
        &self,
        input: CreatePricingScheduleInput,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        let catalog = self.mutation_runner.catalog();
        let db = self.mutation_runner.database();
        tokio::spawn(async move {
            let now = now();
            let id = db.id_generator().generate_id();
            let version_id = db.id_generator().generate_id();
            let payload = ValidatedPricingScheduleV1::try_new(input.payload)?;
            let aggregate = PricingScheduleAggregateV1 {
                root: PricingScheduleRootV1 {
                    id,
                    name_key: input.name_key,
                    name: input.name,
                    description: input.description,
                    current_version_id: Some(version_id),
                    revision: 0,
                    created_at: now,
                    updated_at: now,
                    archived_at: None,
                },
                versions: vec![PricingScheduleVersionV1 {
                    id: version_id,
                    schedule_id: id,
                    version_no: 1,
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
            let fence = catalog.begin_pricing_schedule_mutation(id).await;
            if let Err(error) =
                PricingScheduleRepository::insert_with_initial_version(&db, aggregate, now).await
            {
                catalog
                    .recover_pricing_schedule_after_error(fence, now, &error)
                    .await;
                return Err(error.into());
            }
            catalog
                .finish_pricing_schedule_mutation_committed(fence, now)
                .await?;
            project_detail(
                &db,
                PricingScheduleRepository::get(&db, id, now).await?,
                now,
            )
            .await
        })
        .await
        .map_err(|error| PricingScheduleAdminError::Internal(error.to_string()))?
    }

    pub async fn update(
        &self,
        id: i64,
        input: UpdatePricingScheduleInput,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        let catalog = self.mutation_runner.catalog();
        let db = self.mutation_runner.database();
        tokio::spawn(async move {
            let now = now();
            let new_revision = input.expected_revision.checked_add(1).ok_or_else(|| {
                PricingScheduleAdminError::InvalidInput("revision overflow".into())
            })?;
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
            let root = PricingScheduleRootV1 {
                name_key: input.name_key,
                name: input.name,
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
            if let Err(error) =
                PricingScheduleRepository::update_root(&db, root, input.expected_revision, now)
                    .await
            {
                catalog
                    .recover_pricing_schedule_after_error(fence, now, &error)
                    .await;
                return Err(error.into());
            }
            catalog
                .finish_pricing_schedule_mutation_committed(fence, now)
                .await?;
            project_detail(
                &db,
                PricingScheduleRepository::get(&db, id, now).await?,
                now,
            )
            .await
        })
        .await
        .map_err(|error| PricingScheduleAdminError::Internal(error.to_string()))?
    }

    pub async fn publish(
        &self,
        id: i64,
        input: PublishPricingScheduleInput,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        let catalog = self.mutation_runner.catalog();
        let db = self.mutation_runner.database();
        tokio::spawn(async move {
            let now = now();
            let payload = ValidatedPricingScheduleV1::try_new(input.payload)?;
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
            let plan = match aggregate.plan_version(
                input.expected_revision,
                db.id_generator().generate_id(),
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
            if let Err(error) = PricingScheduleRepository::commit_version(&db, id, plan, now).await
            {
                catalog
                    .recover_pricing_schedule_after_error(fence, now, &error)
                    .await;
                return Err(error.into());
            }
            catalog
                .finish_pricing_schedule_mutation_committed(fence, now)
                .await?;
            project_detail(
                &db,
                PricingScheduleRepository::get(&db, id, now).await?,
                now,
            )
            .await
        })
        .await
        .map_err(|error| PricingScheduleAdminError::Internal(error.to_string()))?
    }

    pub async fn cancel(
        &self,
        id: i64,
        version_id: i64,
        expected_revision: i64,
        reason: String,
    ) -> Result<PricingScheduleDetail, PricingScheduleAdminError> {
        let catalog = self.mutation_runner.catalog();
        let db = self.mutation_runner.database();
        tokio::spawn(async move {
            let now = now();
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
            let plan = match aggregate.plan_cancel(expected_revision, version_id, now, reason) {
                Ok(plan) => plan,
                Err(error) => {
                    catalog
                        .finish_pricing_schedule_mutation_uncommitted(fence)
                        .await;
                    return Err(error.into());
                }
            };
            if let Err(error) = PricingScheduleRepository::cancel_version(&db, id, plan).await {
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
            catalog
                .finish_pricing_schedule_mutation_committed(fence, now)
                .await?;
            project_detail(
                &db,
                PricingScheduleRepository::get(&db, id, now).await?,
                now,
            )
            .await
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
    aggregate: PricingScheduleAggregateV1,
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
    let versions = aggregate
        .versions
        .into_iter()
        .map(|version| {
            let payload = version.validated_payload()?.payload().clone();
            Ok(PricingScheduleVersionDetail {
                id: version.id,
                version_no: version.version_no,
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
        name_key: aggregate.root.name_key,
        name: aggregate.root.name,
        description: aggregate.root.description,
        revision: aggregate.root.revision,
        current_version_id: aggregate.root.current_version_id,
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

#[cfg(test)]
mod tests {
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
        let db = TestDatabase::new_sqlite_default("admin-pricing-schedule.sqlite").await;
        let catalog = Arc::new(CatalogService::new(db.runtime(), true).await);
        let service = PricingScheduleAdminService::new(Arc::new(AdminMutationRunner::new(
            Arc::clone(&catalog),
        )));
        let first_effective = chrono::Utc::now().timestamp_millis() + 1000;
        let created = service
            .create(CreatePricingScheduleInput {
                name_key: "shared".into(),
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
                version_id: Some(created.current_version_id.unwrap()),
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
                    name_key: "renamed".into(),
                    name: "Renamed".into(),
                    description: Some("Archived".into()),
                    archive: true,
                },
            )
            .await
            .unwrap();
        assert!(archived.archived_at.is_some());
        assert_eq!(catalog.pricing_generation(), 8);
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
