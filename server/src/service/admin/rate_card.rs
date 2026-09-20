use std::sync::Arc;

use cyder_database::catalog_v2::{CatalogV2PersistenceError, CatalogV2Repository};
use cyder_domain::{
    cost::rate_card::{
        CurrencyCode,
        v2::{
            PRICING_V2_SCHEMA_VERSION, PricingAdjustmentV2, PricingPayloadV2, RateCardAggregateV2,
            RateCardRootV2, RateCardV2Error, RateCardVersionPlanV2, RateCardVersionV2,
            ValidatedPricingPayloadV2,
        },
    },
    model::BillingScene,
};
use serde::{Deserialize, Serialize};

use super::mutation::AdminMutationRunner;

#[derive(Debug, thiserror::Error)]
pub enum RateCardAdminError {
    #[error(transparent)]
    Contract(#[from] RateCardV2Error),
    #[error(transparent)]
    Persistence(#[from] CatalogV2PersistenceError),
    #[error("Rate Card input is invalid")]
    InvalidInput(Option<String>),
    #[error("Rate Card resource was not found")]
    NotFound(Option<String>),
}

#[derive(Debug, Clone)]
pub struct CreateRateCardInput {
    pub name: String,
    pub description: Option<String>,
    pub scene: BillingScene,
    pub currency_code: String,
    pub effective_from: i64,
    pub pricing: PricingPayloadV2,
}

#[derive(Debug, Clone)]
pub struct CreateRateCardVersionInput {
    pub expected_revision: i64,
    pub effective_from: i64,
    pub pricing: PricingPayloadV2,
}

#[derive(Debug, Clone, Serialize)]
pub struct RateCardVersionDetail {
    pub id: i64,
    pub version_no: i64,
    pub effective_from: i64,
    pub pricing_schema_version: u32,
    pub pricing: PricingPayloadV2,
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

    pub async fn create(
        &self,
        input: CreateRateCardInput,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let id = database.id_generator().generate_id();
        let version_id = database.id_generator().generate_id();
        let currency_code = CurrencyCode::parse(&input.currency_code)
            .map_err(|error| RateCardAdminError::InvalidInput(Some(error.to_string())))?;
        let pricing = ValidatedPricingPayloadV2::try_new(input.scene, input.pricing)?;
        if input.effective_from < now {
            return Err(RateCardV2Error::InvalidTimeline.into());
        }
        let aggregate = RateCardAggregateV2 {
            root: RateCardRootV2 {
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
            versions: vec![RateCardVersionV2 {
                id: version_id,
                rate_card_id: id,
                version_no: 1,
                effective_from: input.effective_from,
                pricing_schema_version: PRICING_V2_SCHEMA_VERSION,
                pricing_payload: pricing.canonical().to_string(),
                payload_hash: pricing.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: now,
            }],
        };
        aggregate.validate(now)?;
        CatalogV2Repository::insert_rate_card(&database, aggregate.clone(), now).await?;
        project_rate_card(aggregate)
    }

    pub async fn list(&self) -> Result<Vec<RateCardDetail>, RateCardAdminError> {
        let now = chrono::Utc::now().timestamp_millis().max(0);
        CatalogV2Repository::list_rate_cards(&self.mutation_runner.database(), now)
            .await?
            .into_iter()
            .map(project_rate_card)
            .collect()
    }

    pub async fn get(&self, id: i64) -> Result<RateCardDetail, RateCardAdminError> {
        let now = chrono::Utc::now().timestamp_millis().max(0);
        project_rate_card(
            CatalogV2Repository::get_rate_card(&self.mutation_runner.database(), id, now).await?,
        )
    }

    pub async fn create_version(
        &self,
        id: i64,
        input: CreateRateCardVersionInput,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let aggregate = CatalogV2Repository::get_rate_card(&database, id, now).await?;
        let pricing = ValidatedPricingPayloadV2::try_new(aggregate.root.scene, input.pricing)?;
        let plan = aggregate.plan_version(
            input.expected_revision,
            database.id_generator().generate_id(),
            input.effective_from,
            pricing,
            now,
        )?;
        CatalogV2Repository::commit_rate_card_version(
            &database,
            id,
            aggregate.root.scene,
            plan,
            now,
        )
        .await?;
        self.get(id).await
    }

    pub async fn cancel_version(
        &self,
        id: i64,
        version_id: i64,
        expected_revision: i64,
        reason: String,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let aggregate = CatalogV2Repository::get_rate_card(&database, id, now).await?;
        let plan = aggregate.plan_cancel(expected_revision, version_id, now, reason)?;
        CatalogV2Repository::cancel_rate_card_version(&database, id, plan, now).await?;
        self.get(id).await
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

    pub async fn create_adjustment(
        &self,
        input: CreatePricingAdjustmentInput,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        CatalogV2Repository::get_model(&database, input.model_id).await?;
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
        value.validate()?;
        CatalogV2Repository::insert_adjustment(&database, value.clone()).await?;
        Ok(project_adjustment(value, now))
    }

    pub async fn stop_adjustment(
        &self,
        id: i64,
        stopped_at: i64,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        CatalogV2Repository::stop_adjustment(&database, id, stopped_at).await?;
        self.list_adjustments(None)
            .await?
            .into_iter()
            .find(|item| item.id == id)
            .ok_or_else(|| RateCardAdminError::NotFound(Some(format!("Pricing Adjustment {id}"))))
    }

    pub async fn delete_adjustment(&self, id: i64) -> Result<(), RateCardAdminError> {
        CatalogV2Repository::delete_adjustment(
            &self.mutation_runner.database(),
            id,
            chrono::Utc::now().timestamp_millis().max(0),
        )
        .await?;
        Ok(())
    }
}

fn project_rate_card(value: RateCardAggregateV2) -> Result<RateCardDetail, RateCardAdminError> {
    let mut versions = Vec::with_capacity(value.versions.len());
    for version in value.versions {
        let pricing = ValidatedPricingPayloadV2::decode(
            value.root.scene,
            &version.pricing_payload,
            version.payload_hash,
        )?;
        versions.push(RateCardVersionDetail {
            id: version.id,
            version_no: version.version_no,
            effective_from: version.effective_from,
            pricing_schema_version: version.pricing_schema_version,
            pricing: pricing.payload().clone(),
            payload_hash: version.payload_hash.to_hex(),
            cancelled_at: version.cancelled_at,
            cancellation_reason: version.cancellation_reason,
            created_at: version.created_at,
        });
    }
    Ok(RateCardDetail {
        id: value.root.id,
        name: value.root.name,
        description: value.root.description,
        scene: value.root.scene,
        currency_code: value.root.currency_code.as_str().to_string(),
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
