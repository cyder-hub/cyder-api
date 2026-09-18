use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use cyder_database::model::ModelVersionedRepository;
use cyder_database::rate_card::{
    PricingAdjustmentWriter, RateCardV1ReadError, RateCardV1Repository, RateCardV1WriteError,
    RateCardV1Writer,
};
use cyder_domain::channel::{
    ApiRequestContractId, CHANNEL_RULES_VERSION, ChannelApiId, ChannelApiIdentity, ChannelType,
    FrozenChannelApiIdentity, FrozenChannelApiIdentityInput,
};
use cyder_domain::cost::rate_card::{
    CurrencyCode, PricingAdjustmentV1, PricingPayloadV1, RateCardAggregateV1, RateCardRootV1,
    RateCardV1Error, RateCardVersionV1, RequestOutcome, ValidatedPricingPayloadV1,
};
use cyder_domain::cost::rating::{
    CostFactDetailV2, RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextSnapshot,
    RatingContextState, RatingEngineInput, RatingIssueCode, RatingRequestOutcome, RatingStatus,
    SelectedPriceProfile, rate_cost_fact,
};
use cyder_domain::enums::{BillingMode, ModelKind};
use cyder_domain::usage::{
    UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter, UsageObservation,
    UsageProducerProfile,
};

use super::mutation::{AdminCatalogInvalidation, AdminMutationEffect, AdminMutationRunner};

#[derive(Debug, Error)]
pub enum RateCardAdminError {
    #[error(transparent)]
    Read(#[from] RateCardV1ReadError),
    #[error(transparent)]
    Write(#[from] RateCardV1WriteError),
    #[error(transparent)]
    Contract(#[from] RateCardV1Error),
    #[error("Rate Card input is invalid")]
    InvalidInput(Option<String>),
    #[error("Rate Card resource was not found")]
    NotFound(Option<String>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CardState {
    Active,
    Archived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VersionPhase {
    Future,
    Current,
    Historical,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateCardVersionFeature {
    HasCurrent,
    HasFuture,
    HasHistory,
    NoVersion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RateCardWarning {
    Archived,
    NoCurrentVersion,
    FutureOnly,
    ReloadOnRevisionConflict,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardVersionSummary {
    pub id: i64,
    pub version_no: i64,
    pub phase: VersionPhase,
    pub effective_from: i64,
    pub pricing_schema_version: u32,
    pub payload_hash: String,
    pub cancelled_at: Option<i64>,
    pub cancellation_reason: Option<String>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardVersionDetail {
    #[serde(flatten)]
    pub summary: RateCardVersionSummary,
    pub pricing: PricingPayloadV1,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardBindingDetail {
    pub model_id: i64,
    pub model_revision: i64,
    pub billing_mode: BillingMode,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardSummary {
    pub id: i64,
    pub name_key: String,
    pub name: String,
    pub description: Option<String>,
    pub model_kind: ModelKind,
    pub currency_code: String,
    pub state: CardState,
    pub revision: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub binding_count: usize,
    pub current_version: Option<RateCardVersionSummary>,
    pub next_future_version: Option<RateCardVersionSummary>,
    pub warnings: Vec<RateCardWarning>,
    #[serde(skip)]
    pub version_features: Vec<RateCardVersionFeature>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardDetail {
    #[serde(flatten)]
    pub summary: RateCardSummary,
    pub versions: Vec<RateCardVersionDetail>,
    pub bindings: Vec<RateCardBindingDetail>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RateCardListPage {
    pub page: usize,
    pub page_size: usize,
    pub total: usize,
    pub items: Vec<RateCardSummary>,
}

#[derive(Clone, Debug)]
pub struct CreateRateCardInput {
    pub name: String,
    pub description: Option<String>,
    pub model_kind: ModelKind,
    pub currency_code: String,
}

#[derive(Clone, Debug)]
pub struct UpdateRateCardInput {
    pub expected_revision: i64,
    pub name: String,
    pub description: Option<String>,
}

#[derive(Clone, Debug)]
pub struct CreateRateCardVersionInput {
    pub expected_revision: i64,
    pub effective_from: i64,
    pub pricing_schema_version: u32,
    pub pricing: PricingPayloadV1,
}

#[derive(Clone, Debug)]
pub struct CreateRateCardWithVersionInput {
    pub name: String,
    pub description: Option<String>,
    pub model_kind: ModelKind,
    pub currency_code: String,
    pub effective_from: i64,
    pub pricing_schema_version: u32,
    pub pricing: PricingPayloadV1,
}

#[derive(Clone, Debug)]
pub enum PreviewRateCardSourceInput {
    PersistedVersion {
        rate_card_id: i64,
        version_id: i64,
    },
    InlinePricing {
        model_kind: ModelKind,
        currency_code: String,
        pricing_schema_version: u32,
        pricing: PricingPayloadV1,
    },
}

#[derive(Clone, Debug)]
pub struct PreviewRateCardInput {
    pub source: PreviewRateCardSourceInput,
    pub usage: BTreeMap<UsageMeter, Option<i64>>,
    pub pricing_at: Option<i64>,
    pub request_outcome: RequestOutcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PricingPreviewSource {
    PersistedVersion,
    InlinePricing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PricingPreviewProfile {
    Standard,
    Default,
    Alternate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PricingPreviewCoverage {
    RequestOnly,
    UsageAware,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PricingPreviewIssueKind {
    MissingPrice,
    MissingUsage,
    TierBasisUnavailable,
    Overflow,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PricingPreviewIssue {
    pub kind: PricingPreviewIssueKind,
    pub meter: Option<UsageMeter>,
    pub overflow_stage: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PricingPreviewSelectedBand {
    pub min_total_input_tokens: i64,
    pub is_tier: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PricingPreviewFormula {
    pub usage_quantity: i64,
    pub quoted_amount_picos: i64,
    pub pricing_quantity: i64,
    pub adjustment_factor_ppm: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PricingPreviewLine {
    pub meter: UsageMeter,
    pub observed_usage_quantity: Option<i64>,
    pub charge_trigger: Option<cyder_domain::cost::rate_card::ChargeTrigger>,
    pub trigger_matched: Option<bool>,
    pub formula: Option<PricingPreviewFormula>,
    pub amount_picos: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PricingPreviewResult {
    pub source: PricingPreviewSource,
    pub rate_card_id: Option<i64>,
    pub version_id: Option<i64>,
    pub version_no: Option<i64>,
    pub currency: String,
    pub pricing_at: i64,
    pub selected_profile: PricingPreviewProfile,
    pub coverage: PricingPreviewCoverage,
    pub complete: bool,
    pub tier_basis_total_input_tokens: Option<i64>,
    pub selected_band: Option<PricingPreviewSelectedBand>,
    pub pricing_adjustment_id: Option<i64>,
    pub adjustment_factor_ppm: i64,
    pub lines: Vec<PricingPreviewLine>,
    pub total_amount_picos: Option<i64>,
    pub issues: Vec<PricingPreviewIssue>,
}

#[derive(Clone, Debug)]
pub struct CreatePricingAdjustmentInput {
    pub model_id: i64,
    pub name: String,
    pub description: Option<String>,
    pub factor_ppm: i64,
    pub starts_at: i64,
    pub ends_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PricingAdjustmentPhase {
    Future,
    Current,
    Historical,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PricingAdjustmentDetail {
    pub id: i64,
    pub model_id: i64,
    pub model_public_name: Option<String>,
    pub name: String,
    pub description: Option<String>,
    pub factor_ppm: i64,
    pub starts_at: i64,
    pub ends_at: i64,
    pub stopped_at: Option<i64>,
    pub created_at: i64,
    pub phase: PricingAdjustmentPhase,
    pub can_stop: bool,
    pub can_delete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn list(&self) -> Result<Vec<RateCardSummary>, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let cards = RateCardV1Repository::list(&database).await?;
        let models = ModelVersionedRepository::list(&database)
            .await
            .map_err(|error| RateCardAdminError::InvalidInput(Some(error.to_string())))?;
        let counts = models
            .iter()
            .filter_map(|model| {
                model
                    .root
                    .current_rate_card_id
                    .map(|rate_card_id| rate_card_id)
            })
            .fold(HashMap::<i64, usize>::new(), |mut counts, id| {
                *counts.entry(id).or_default() += 1;
                counts
            });
        let now = Utc::now().timestamp_millis();
        Ok(cards
            .iter()
            .map(|card| project_summary(card, *counts.get(&card.root.id).unwrap_or(&0), now))
            .collect())
    }

    pub async fn get(&self, id: i64) -> Result<RateCardDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let card = RateCardV1Repository::get(&database, id).await?;
        let models = ModelVersionedRepository::list(&database)
            .await
            .map_err(|error| RateCardAdminError::InvalidInput(Some(error.to_string())))?;
        let bindings = models
            .into_iter()
            .filter(|model| model.root.current_rate_card_id == Some(id))
            .map(|model| RateCardBindingDetail {
                model_id: model.root.id,
                model_revision: model.root.revision,
                billing_mode: model.root.billing_mode,
            })
            .collect::<Vec<_>>();
        project_detail(&card, bindings, Utc::now().timestamp_millis())
    }

    pub async fn create(
        &self,
        input: CreateRateCardInput,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let now = Utc::now().timestamp_millis();
        let name = normalize_name(&input.name)?;
        let root = RateCardRootV1 {
            id: self.mutation_runner.database().id_generator().generate_id(),
            name_key: name.to_lowercase(),
            name,
            description: normalize_description(input.description)?,
            model_kind: input.model_kind,
            currency_code: CurrencyCode::parse(&input.currency_code).map_err(|_| {
                RateCardAdminError::InvalidInput(Some("invalid currency_code".into()))
            })?,
            archived_at: None,
            revision: 0,
            created_at: now,
            updated_at: now,
        };
        RateCardV1Writer::create_root(&self.mutation_runner.database(), root.clone()).await?;
        self.invalidate_card(root.id, None).await;
        self.get(root.id).await
    }

    pub async fn create_with_version(
        &self,
        input: CreateRateCardWithVersionInput,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        if input.pricing_schema_version != cyder_domain::cost::rate_card::PRICING_SCHEMA_VERSION {
            return Err(RateCardAdminError::InvalidInput(Some(
                "unsupported pricing_schema_version".into(),
            )));
        }
        let now = Utc::now().timestamp_millis().max(0);
        let name = normalize_name(&input.name)?;
        let root = RateCardRootV1 {
            id: self.mutation_runner.database().id_generator().generate_id(),
            name_key: name.to_lowercase(),
            name,
            description: normalize_description(input.description)?,
            model_kind: input.model_kind,
            currency_code: CurrencyCode::parse(&input.currency_code).map_err(|_| {
                RateCardAdminError::InvalidInput(Some("invalid currency_code".into()))
            })?,
            archived_at: None,
            revision: 0,
            created_at: now,
            updated_at: now,
        };
        let pricing = ValidatedPricingPayloadV1::try_new(root.model_kind, input.pricing)?;
        let aggregate = RateCardAggregateV1 {
            root: root.clone(),
            versions: Vec::new(),
        };
        let plan = aggregate.plan_version(
            0,
            self.mutation_runner.database().id_generator().generate_id(),
            input.effective_from,
            pricing,
            now,
        )?;
        let version_id = RateCardV1Writer::create_root_with_version(
            &self.mutation_runner.database(),
            root.clone(),
            plan,
        )
        .await?;
        self.invalidate_card(root.id, Some(version_id)).await;
        self.get(root.id).await
    }

    pub async fn update(
        &self,
        id: i64,
        input: UpdateRateCardInput,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let name = normalize_name(&input.name)?;
        let description = normalize_description(input.description)?;
        RateCardV1Writer::update_metadata(
            &self.mutation_runner.database(),
            id,
            input.expected_revision,
            name.to_lowercase(),
            name,
            description,
            Utc::now().timestamp_millis(),
        )
        .await?;
        self.invalidate_card(id, None).await;
        self.get(id).await
    }

    pub async fn create_version(
        &self,
        id: i64,
        input: CreateRateCardVersionInput,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        self.create_version_at(id, input, Utc::now().timestamp_millis())
            .await
    }

    #[cfg(test)]
    pub(crate) async fn create_version_effective_now_for_test(
        &self,
        id: i64,
        expected_revision: i64,
        pricing_schema_version: u32,
        pricing: PricingPayloadV1,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let now = Utc::now().timestamp_millis();
        self.create_version_at(
            id,
            CreateRateCardVersionInput {
                expected_revision,
                effective_from: now,
                pricing_schema_version,
                pricing,
            },
            now,
        )
        .await
    }

    async fn create_version_at(
        &self,
        id: i64,
        input: CreateRateCardVersionInput,
        now: i64,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        if input.pricing_schema_version != cyder_domain::cost::rate_card::PRICING_SCHEMA_VERSION {
            return Err(RateCardAdminError::InvalidInput(Some(
                "unsupported pricing_schema_version".into(),
            )));
        }
        let database = self.mutation_runner.database();
        let aggregate = RateCardV1Repository::get(&database, id).await?;
        let pricing = ValidatedPricingPayloadV1::try_new(aggregate.root.model_kind, input.pricing)?;
        let plan = aggregate.plan_version(
            input.expected_revision,
            database.id_generator().generate_id(),
            input.effective_from,
            pricing,
            now,
        )?;
        let version_id = RateCardV1Writer::create_version(&database, id, plan).await?;
        self.invalidate_card(id, Some(version_id)).await;
        self.get(id).await
    }

    pub async fn preview(
        &self,
        input: PreviewRateCardInput,
    ) -> Result<PricingPreviewResult, RateCardAdminError> {
        let now = Utc::now().timestamp_millis().max(0);
        let (
            source,
            rate_card_id,
            version_id,
            version_no,
            model_kind,
            pricing,
            currency,
            effective_from,
            pricing_at,
        ) = match input.source {
            PreviewRateCardSourceInput::PersistedVersion {
                rate_card_id,
                version_id,
            } => {
                let aggregate =
                    RateCardV1Repository::get(&self.mutation_runner.database(), rate_card_id)
                        .await?;
                let version = aggregate
                    .versions
                    .iter()
                    .find(|version| version.id == version_id)
                    .ok_or_else(|| {
                        RateCardAdminError::NotFound(Some(format!(
                            "Rate Card Version {version_id}"
                        )))
                    })?;
                let pricing_at = input
                    .pricing_at
                    .unwrap_or_else(|| now.max(version.effective_from));
                if pricing_at < version.effective_from {
                    return Err(RateCardAdminError::InvalidInput(Some(
                        "pricing_at precedes the selected Rate Card Version".into(),
                    )));
                }
                let pricing = ValidatedPricingPayloadV1::decode(
                    aggregate.root.model_kind,
                    &version.pricing_payload,
                    version.payload_hash,
                )?
                .payload()
                .clone();
                (
                    PricingPreviewSource::PersistedVersion,
                    Some(rate_card_id),
                    Some(version_id),
                    Some(version.version_no),
                    aggregate.root.model_kind,
                    pricing,
                    aggregate.root.currency_code,
                    version.effective_from,
                    pricing_at,
                )
            }
            PreviewRateCardSourceInput::InlinePricing {
                model_kind,
                currency_code,
                pricing_schema_version,
                pricing,
            } => {
                if pricing_schema_version != cyder_domain::cost::rate_card::PRICING_SCHEMA_VERSION {
                    return Err(RateCardAdminError::InvalidInput(Some(
                        "unsupported pricing_schema_version".into(),
                    )));
                }
                let pricing_at = input.pricing_at.unwrap_or(now);
                let pricing = ValidatedPricingPayloadV1::try_new(model_kind, pricing)?
                    .payload()
                    .clone();
                (
                    PricingPreviewSource::InlinePricing,
                    None,
                    None,
                    None,
                    model_kind,
                    pricing,
                    CurrencyCode::parse(&currency_code).map_err(|_| {
                        RateCardAdminError::InvalidInput(Some("invalid currency_code".into()))
                    })?,
                    pricing_at,
                    pricing_at,
                )
            }
        };

        let validated = ValidatedPricingPayloadV1::try_new(model_kind, pricing.clone())?;
        let snapshot = RateCardVersionSnapshot::try_new(
            rate_card_id.unwrap_or(1),
            version_id.unwrap_or(1),
            version_no.unwrap_or(1),
            model_kind,
            currency.clone(),
            effective_from,
            validated,
        )
        .map_err(preview_contract_error)?;
        let (api, request_contract) = match model_kind {
            ModelKind::Chat => (
                ChannelApiIdentity {
                    channel_type: ChannelType::Openai,
                    api_id: ChannelApiId::Responses,
                },
                ApiRequestContractId::Responses,
            ),
            ModelKind::Embedding => (
                ChannelApiIdentity {
                    channel_type: ChannelType::Openai,
                    api_id: ChannelApiId::Embeddings,
                },
                ApiRequestContractId::OpenaiEmbeddings,
            ),
            ModelKind::Rerank => (
                ChannelApiIdentity {
                    channel_type: ChannelType::OpenaiCompatible,
                    api_id: ChannelApiId::Rerank,
                },
                ApiRequestContractId::CompatibleRerank,
            ),
        };
        let channel_api = FrozenChannelApiIdentity::try_from(FrozenChannelApiIdentityInput {
            provider_id: 1,
            provider_version_id: 1,
            model_id: 1,
            model_version_id: 1,
            api,
            request_contract,
            rules_version: CHANNEL_RULES_VERSION,
        })
        .map_err(preview_contract_error)?;
        let context = RatingContextSnapshot::try_new(
            pricing_at,
            channel_api,
            Some(
                RateCardBindingSnapshot::try_new(1, 0, snapshot.rate_card_id())
                    .map_err(preview_contract_error)?,
            ),
            Some(snapshot),
            None,
            RatingContextState::Resolved,
        )
        .map_err(preview_contract_error)?;
        let usage = build_preview_usage(model_kind, &input.usage)?;
        let request_outcome = match input.request_outcome {
            RequestOutcome::UpstreamSuccess => RatingRequestOutcome::Succeeded,
            RequestOutcome::UpstreamDispatchedOnly => RatingRequestOutcome::Failed,
        };
        let fact = rate_cost_fact(RatingEngineInput {
            request_outcome,
            usage: &usage,
            context: Some(&context),
        })
        .map_err(preview_contract_error)?;
        project_pricing_preview(
            source,
            rate_card_id,
            version_id,
            version_no,
            pricing_at,
            &pricing,
            &usage,
            &fact,
        )
    }

    pub async fn cancel_version(
        &self,
        id: i64,
        version_id: i64,
        expected_revision: i64,
        reason: String,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let now = Utc::now().timestamp_millis();
        let aggregate = RateCardV1Repository::get(&database, id).await?;
        let plan = aggregate.plan_cancel(expected_revision, version_id, now, reason)?;
        RateCardV1Writer::cancel_version(&database, id, plan).await?;
        self.invalidate_card(id, Some(version_id)).await;
        self.get(id).await
    }

    pub async fn archive(
        &self,
        id: i64,
        expected_revision: i64,
    ) -> Result<RateCardDetail, RateCardAdminError> {
        RateCardV1Writer::archive(
            &self.mutation_runner.database(),
            id,
            expected_revision,
            Utc::now().timestamp_millis(),
        )
        .await?;
        self.invalidate_card(id, None).await;
        self.get(id).await
    }

    pub async fn delete(&self, id: i64, expected_revision: i64) -> Result<(), RateCardAdminError> {
        RateCardV1Writer::delete_never_effective(
            &self.mutation_runner.database(),
            id,
            expected_revision,
            Utc::now().timestamp_millis(),
        )
        .await?;
        self.invalidate_card(id, None).await;
        Ok(())
    }

    pub async fn list_adjustments(
        &self,
        model_id: Option<i64>,
    ) -> Result<Vec<PricingAdjustmentDetail>, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let adjustments = RateCardV1Repository::list_adjustments(&database, model_id).await?;
        let names = ModelVersionedRepository::list(&database)
            .await
            .map_err(|error| RateCardAdminError::InvalidInput(Some(error.to_string())))?
            .into_iter()
            .map(|model| (model.root.id, model.current.public_name))
            .collect::<HashMap<_, _>>();
        let now = Utc::now().timestamp_millis();
        Ok(adjustments
            .into_iter()
            .map(|adjustment| {
                let model_name = names.get(&adjustment.model_id).cloned();
                project_adjustment(adjustment, model_name, now)
            })
            .collect())
    }

    pub async fn create_adjustment(
        &self,
        input: CreatePricingAdjustmentInput,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        let now = Utc::now().timestamp_millis();
        let database = self.mutation_runner.database();
        let model = ModelVersionedRepository::get(&database, input.model_id)
            .await
            .map_err(|error| RateCardAdminError::InvalidInput(Some(error.to_string())))?;
        let adjustment = PricingAdjustmentV1 {
            id: database.id_generator().generate_id(),
            model_id: input.model_id,
            name: normalize_name(&input.name)?,
            description: normalize_description(input.description)?,
            factor_ppm: input.factor_ppm,
            starts_at: input.starts_at,
            ends_at: input.ends_at,
            stopped_at: None,
            created_at: now,
        };
        adjustment.validate()?;
        PricingAdjustmentWriter::create(&database, adjustment.clone()).await?;
        self.invalidate_adjustments(input.model_id).await;
        Ok(project_adjustment(
            adjustment,
            Some(model.current.public_name),
            now,
        ))
    }

    pub async fn stop_adjustment(
        &self,
        id: i64,
        stopped_at: i64,
    ) -> Result<PricingAdjustmentDetail, RateCardAdminError> {
        let adjustment =
            RateCardV1Repository::list_adjustments(&self.mutation_runner.database(), None)
                .await?
                .into_iter()
                .find(|adjustment| adjustment.id == id)
                .ok_or_else(|| {
                    RateCardAdminError::NotFound(Some(format!("Pricing Adjustment {id}")))
                })?;
        let stopped_at = adjustment.plan_stop(stopped_at)?;
        PricingAdjustmentWriter::stop(&self.mutation_runner.database(), id, stopped_at).await?;
        self.invalidate_adjustments(adjustment.model_id).await;
        self.list_adjustments(Some(adjustment.model_id))
            .await?
            .into_iter()
            .find(|item| item.id == id)
            .ok_or_else(|| RateCardAdminError::NotFound(Some(format!("Pricing Adjustment {id}"))))
    }

    pub async fn delete_adjustment(&self, id: i64) -> Result<(), RateCardAdminError> {
        let adjustment =
            RateCardV1Repository::list_adjustments(&self.mutation_runner.database(), None)
                .await?
                .into_iter()
                .find(|adjustment| adjustment.id == id)
                .ok_or_else(|| {
                    RateCardAdminError::NotFound(Some(format!("Pricing Adjustment {id}")))
                })?;
        let now = Utc::now().timestamp_millis();
        adjustment.validate_physical_delete(now)?;
        PricingAdjustmentWriter::delete_before_start(&self.mutation_runner.database(), id, now)
            .await?;
        self.invalidate_adjustments(adjustment.model_id).await;
        Ok(())
    }

    async fn invalidate_card(&self, rate_card_id: i64, version_id: Option<i64>) {
        let mut effects = vec![AdminMutationEffect::catalog_invalidation(
            AdminCatalogInvalidation::RateCardTimeline { rate_card_id },
        )];
        if let Some(version_id) = version_id {
            effects.push(AdminMutationEffect::catalog_invalidation(
                AdminCatalogInvalidation::PublishedRateCardVersion { version_id },
            ));
        }
        self.mutation_runner.execute(&effects).await;
    }

    async fn invalidate_adjustments(&self, model_id: i64) {
        self.mutation_runner
            .execute(&[AdminMutationEffect::catalog_invalidation(
                AdminCatalogInvalidation::PricingAdjustmentTimeline { model_id },
            )])
            .await;
    }
}

pub fn project_summary(
    aggregate: &RateCardAggregateV1,
    binding_count: usize,
    now: i64,
) -> RateCardSummary {
    let current_id = aggregate.effective_version(now).map(|version| version.id);
    let version_summary =
        |version: &RateCardVersionV1| project_version_summary(version, current_id, now);
    let current_version = aggregate.effective_version(now).map(version_summary);
    let next_future_version = aggregate
        .versions
        .iter()
        .filter(|version| version.cancelled_at.is_none() && version.effective_from > now)
        .min_by_key(|version| (version.effective_from, version.id))
        .map(version_summary);
    let mut warnings = Vec::new();
    if aggregate.root.archived_at.is_some() {
        warnings.push(RateCardWarning::Archived);
    }
    if current_version.is_none() {
        warnings.push(RateCardWarning::NoCurrentVersion);
        if next_future_version.is_some() {
            warnings.push(RateCardWarning::FutureOnly);
        }
    }
    let mut version_features = Vec::new();
    if current_version.is_some() {
        version_features.push(RateCardVersionFeature::HasCurrent);
    }
    if next_future_version.is_some() {
        version_features.push(RateCardVersionFeature::HasFuture);
    }
    if aggregate.versions.iter().any(|version| {
        matches!(
            project_version_summary(version, current_id, now).phase,
            VersionPhase::Historical | VersionPhase::Cancelled
        )
    }) {
        version_features.push(RateCardVersionFeature::HasHistory);
    }
    if aggregate.versions.is_empty() {
        version_features.push(RateCardVersionFeature::NoVersion);
    }
    RateCardSummary {
        id: aggregate.root.id,
        name_key: aggregate.root.name_key.clone(),
        name: aggregate.root.name.clone(),
        description: aggregate.root.description.clone(),
        model_kind: aggregate.root.model_kind,
        currency_code: aggregate.root.currency_code.as_str().to_string(),
        state: if aggregate.root.archived_at.is_some() {
            CardState::Archived
        } else {
            CardState::Active
        },
        revision: aggregate.root.revision,
        created_at: aggregate.root.created_at,
        updated_at: aggregate.root.updated_at,
        binding_count,
        current_version,
        next_future_version,
        warnings,
        version_features,
    }
}

fn project_detail(
    aggregate: &RateCardAggregateV1,
    bindings: Vec<RateCardBindingDetail>,
    now: i64,
) -> Result<RateCardDetail, RateCardAdminError> {
    let current_id = aggregate.effective_version(now).map(|version| version.id);
    let versions = aggregate
        .versions
        .iter()
        .rev()
        .map(|version| {
            let pricing = ValidatedPricingPayloadV1::decode(
                aggregate.root.model_kind,
                &version.pricing_payload,
                version.payload_hash,
            )?
            .payload()
            .clone();
            Ok(RateCardVersionDetail {
                summary: project_version_summary(version, current_id, now),
                pricing,
            })
        })
        .collect::<Result<Vec<_>, RateCardAdminError>>()?;
    Ok(RateCardDetail {
        summary: project_summary(aggregate, bindings.len(), now),
        versions,
        bindings,
    })
}

fn project_version_summary(
    version: &RateCardVersionV1,
    current_id: Option<i64>,
    now: i64,
) -> RateCardVersionSummary {
    let phase = if version.cancelled_at.is_some() {
        VersionPhase::Cancelled
    } else if version.effective_from > now {
        VersionPhase::Future
    } else if current_id == Some(version.id) {
        VersionPhase::Current
    } else {
        VersionPhase::Historical
    };
    RateCardVersionSummary {
        id: version.id,
        version_no: version.version_no,
        phase,
        effective_from: version.effective_from,
        pricing_schema_version: version.pricing_schema_version,
        payload_hash: version.payload_hash.to_hex(),
        cancelled_at: version.cancelled_at,
        cancellation_reason: version.cancellation_reason.clone(),
        created_at: version.created_at,
    }
}

fn project_adjustment(
    adjustment: PricingAdjustmentV1,
    model_public_name: Option<String>,
    now: i64,
) -> PricingAdjustmentDetail {
    let phase = if adjustment.stopped_at.is_some() {
        PricingAdjustmentPhase::Stopped
    } else if now < adjustment.starts_at {
        PricingAdjustmentPhase::Future
    } else if now < adjustment.ends_at {
        PricingAdjustmentPhase::Current
    } else {
        PricingAdjustmentPhase::Historical
    };
    PricingAdjustmentDetail {
        id: adjustment.id,
        model_id: adjustment.model_id,
        model_public_name,
        name: adjustment.name,
        description: adjustment.description,
        factor_ppm: adjustment.factor_ppm,
        starts_at: adjustment.starts_at,
        ends_at: adjustment.ends_at,
        stopped_at: adjustment.stopped_at,
        created_at: adjustment.created_at,
        phase,
        can_stop: phase == PricingAdjustmentPhase::Current,
        can_delete: phase == PricingAdjustmentPhase::Future,
    }
}

fn build_preview_usage(
    model_kind: ModelKind,
    requested: &BTreeMap<UsageMeter, Option<i64>>,
) -> Result<UsageFact, RateCardAdminError> {
    let profile = match model_kind {
        // CHAT Rate Cards are protocol-neutral and may price every CHAT meter.
        // AnthropicGeneration is the complete generation usage profile, including
        // cache-write observations, so it matches the Rate Card model-kind contract.
        ModelKind::Chat => UsageProducerProfile::AnthropicGeneration,
        ModelKind::Embedding => UsageProducerProfile::OpenAiEmbedding,
        ModelKind::Rerank => UsageProducerProfile::OpenAiRerank,
    };
    if requested
        .keys()
        .any(|meter| !profile.is_meter_applicable(*meter))
    {
        return Err(RateCardAdminError::InvalidInput(Some(
            "usage contains a meter that does not apply to the model kind".into(),
        )));
    }
    let mut observation = UsageObservation::dispatched(profile);
    for meter in UsageMeter::ALL {
        if !profile.is_meter_applicable(meter) {
            continue;
        }
        let quantity = match (meter, requested.get(&meter).copied()) {
            (UsageMeter::RequestCount, None | Some(Some(1))) => Some(1),
            (UsageMeter::RequestCount, Some(_)) => {
                return Err(RateCardAdminError::InvalidInput(Some(
                    "request.count must be the known value 1".into(),
                )));
            }
            (_, None) => Some(0),
            (_, Some(quantity)) => quantity,
        };
        if let Some(quantity) = quantity {
            observation
                .replace_meter(
                    meter,
                    quantity,
                    if meter == UsageMeter::RequestCount {
                        UsageEvidenceSource::DerivedExact
                    } else {
                        UsageEvidenceSource::ProviderReported
                    },
                )
                .map_err(preview_contract_error)?;
        }
    }
    UsageFact::freeze(observation, UsageFinality::Final)
        .map(|frozen| frozen.fact)
        .map_err(preview_contract_error)
}

#[allow(clippy::too_many_arguments)]
fn project_pricing_preview(
    source: PricingPreviewSource,
    rate_card_id: Option<i64>,
    version_id: Option<i64>,
    version_no: Option<i64>,
    pricing_at: i64,
    pricing: &PricingPayloadV1,
    usage: &UsageFact,
    fact: &cyder_domain::cost::rating::CostFactDraft,
) -> Result<PricingPreviewResult, RateCardAdminError> {
    let context = fact.context().ok_or_else(|| {
        RateCardAdminError::InvalidInput(Some("preview rating context is unavailable".into()))
    })?;
    let selected = context.selected_profile().ok_or_else(|| {
        RateCardAdminError::InvalidInput(Some("preview price profile is unavailable".into()))
    })?;
    let selected_profile = match (pricing.standard.is_some(), selected) {
        (true, SelectedPriceProfile::Standard) => PricingPreviewProfile::Standard,
        (false, SelectedPriceProfile::Standard) => PricingPreviewProfile::Default,
        (false, SelectedPriceProfile::PeriodicAlternate) => PricingPreviewProfile::Alternate,
        (true, SelectedPriceProfile::PeriodicAlternate) => {
            return Err(RateCardAdminError::InvalidInput(Some(
                "preview selected an invalid price profile".into(),
            )));
        }
    };
    let profile = context.price_profile().ok_or_else(|| {
        RateCardAdminError::InvalidInput(Some("preview price profile is unavailable".into()))
    })?;
    let coverage = if profile
        .base
        .items
        .iter()
        .chain(profile.tiers.iter().flat_map(|band| band.items.iter()))
        .any(|item| item.meter != UsageMeter::RequestCount)
    {
        PricingPreviewCoverage::UsageAware
    } else {
        PricingPreviewCoverage::RequestOnly
    };
    let detail = CostFactDetailV2::try_from_fact(fact).map_err(preview_contract_error)?;
    let selected_band = detail
        .selected_band()
        .map(|selected| PricingPreviewSelectedBand {
            min_total_input_tokens: selected.band.min_total_input_tokens,
            is_tier: selected.band_ordinal > 0,
        });
    let tier_basis_total_input_tokens = if profile.tiers.is_empty() {
        None
    } else {
        usage
            .derived_totals()
            .map_err(preview_contract_error)?
            .total_input_tokens
    };
    let lines = fact
        .lines()
        .iter()
        .map(|line| PricingPreviewLine {
            meter: line.meter,
            observed_usage_quantity: line.usage_quantity,
            charge_trigger: line.charge_trigger,
            trigger_matched: line.trigger_matched,
            formula: line
                .usage_quantity
                .map(|usage_quantity| PricingPreviewFormula {
                    usage_quantity,
                    quoted_amount_picos: line.quoted_amount_picos,
                    pricing_quantity: line.pricing_quantity,
                    adjustment_factor_ppm: line.adjustment_factor_ppm,
                }),
            amount_picos: Some(line.amount_picos),
        })
        .collect();
    let issues = fact
        .issues()
        .iter()
        .map(|issue| {
            let kind = match issue.code {
                RatingIssueCode::MissingPrice => PricingPreviewIssueKind::MissingPrice,
                RatingIssueCode::MissingUsage => PricingPreviewIssueKind::MissingUsage,
                RatingIssueCode::TierBasisUnavailable => {
                    PricingPreviewIssueKind::TierBasisUnavailable
                }
                RatingIssueCode::Overflow | RatingIssueCode::InternalRatingFailure => {
                    PricingPreviewIssueKind::Overflow
                }
                RatingIssueCode::MissingBinding
                | RatingIssueCode::MissingEffectiveVersion
                | RatingIssueCode::ContextResolutionFailed => {
                    return Err(RateCardAdminError::InvalidInput(Some(
                        "preview rating context could not be resolved".into(),
                    )));
                }
            };
            Ok(PricingPreviewIssue {
                kind,
                meter: issue.meter,
                overflow_stage: None,
            })
        })
        .collect::<Result<Vec<_>, RateCardAdminError>>()?;
    Ok(PricingPreviewResult {
        source,
        rate_card_id,
        version_id,
        version_no,
        currency: context
            .version()
            .expect("resolved preview context has a Rate Card Version")
            .currency()
            .as_str()
            .to_string(),
        pricing_at,
        selected_profile,
        coverage,
        complete: fact.status() == RatingStatus::Rated,
        tier_basis_total_input_tokens,
        selected_band,
        pricing_adjustment_id: context.adjustment().map(|adjustment| adjustment.id()),
        adjustment_factor_ppm: context
            .adjustment()
            .map_or(1_000_000, |adjustment| adjustment.factor_ppm()),
        lines,
        total_amount_picos: fact.calculated().map(|amount| amount.amount_picos),
        issues,
    })
}

fn preview_contract_error(error: impl std::fmt::Display) -> RateCardAdminError {
    RateCardAdminError::InvalidInput(Some(error.to_string()))
}

fn normalize_name(value: &str) -> Result<String, RateCardAdminError> {
    let value = value.trim().to_string();
    if value.is_empty() || value.chars().count() > 120 || value.chars().any(char::is_control) {
        Err(RateCardAdminError::InvalidInput(Some(
            "invalid name".into(),
        )))
    } else {
        Ok(value)
    }
}

fn normalize_description(value: Option<String>) -> Result<Option<String>, RateCardAdminError> {
    let value = value.and_then(|value| {
        let value = value.trim().to_string();
        (!value.is_empty()).then_some(value)
    });
    if value
        .as_ref()
        .is_some_and(|value| value.chars().count() > 1_000 || value.chars().any(char::is_control))
    {
        Err(RateCardAdminError::InvalidInput(Some(
            "invalid description".into(),
        )))
    } else {
        Ok(value)
    }
}

#[cfg(test)]
mod preview_usage_tests {
    use super::*;

    #[test]
    fn chat_preview_accepts_every_rate_card_meter() {
        let requested = UsageMeter::ALL
            .into_iter()
            .map(|meter| {
                let quantity = if meter == UsageMeter::RequestCount {
                    1
                } else {
                    10
                };
                (meter, Some(quantity))
            })
            .collect();

        let fact = build_preview_usage(ModelKind::Chat, &requested)
            .expect("CHAT preview should accept every meter allowed by CHAT Rate Cards");

        assert!(
            fact.validate_for_profile(UsageProducerProfile::AnthropicGeneration)
                .is_ok()
        );
        assert_eq!(
            fact.meters().get(UsageMeter::TokenCacheWrite).quantity(),
            Some(10)
        );
    }
}
