//! Administrator-only, bounded price reads. This module has no writer or upstream client.

use super::{
    catalog::CatalogService,
    rating_context::{
        RatingContextFailureKind, resolve_price_schedule, resolve_valuation_price_for_model,
    },
};
use cyder_database::{
    catalog_v2::{CatalogV2PersistenceError, CatalogV2Repository},
    runtime::DatabaseRuntime,
};
use cyder_domain::{
    cost::{
        price_calculation::{
            PriceCalculation, PriceCalculationCoverage, PriceCalculationImage,
            PriceCalculationInput, PriceCalculationIssue, calculate_price, input::SimulationUsage,
        },
        rate_card::{
            CurrencyCode,
            v2::{PriceSelectorV2, SelectedUnitPriceSourceV2, ValidatedPricingPayloadV2},
            v3::{PricingPayloadV3, SelectedPriceProfileV3, ValidatedPricingPayloadV3},
        },
        rating::v5::FrozenScheduleSelectionV1,
    },
    model::BillingScene,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const PRICE_SIMULATION_BODY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModelPriceSimulationRequest {
    pub expected_model_revision: i64,
    pub expected_profile_revision: i64,
    pub scene: BillingScene,
    pub pricing_at: i64,
    pub usage: SimulationUsage,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DraftPriceSimulationRequest {
    pub scene: BillingScene,
    pub currency: String,
    pub pricing_at: i64,
    pub pricing_payload: PricingPayloadV3,
    pub usage: SimulationUsage,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum PriceSimulationError {
    #[error("invalid price simulation: {0}")]
    Invalid(String),
    #[error("price simulation context changed; reload saved configuration and retry")]
    ContextConflict,
    #[error("price simulation model or scene was not found")]
    NotFound,
    #[error("price simulation read unavailable")]
    Unavailable,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SimulationContextKind {
    ModelBinding,
    Draft,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SimulationUnavailableReason {
    MissingBinding,
    MissingEffectiveRateCardVersion,
    InvalidPrice,
    SceneMismatch,
    ScheduleUnavailable,
    MissingEffectiveScheduleVersion,
}

#[derive(Debug, Serialize)]
pub(crate) struct SimulationContext {
    pub kind: SimulationContextKind,
    pub model_id: Option<i64>,
    pub model_revision: Option<i64>,
    pub profile_revision: Option<i64>,
    pub pricing_generation: u64,
    pub accounting_generation: Option<u64>,
    pub rate_card_id: Option<i64>,
    pub rate_card_version_id: Option<i64>,
    pub rate_card_schema_version: Option<u16>,
    pub pricing_digest: Option<String>,
    pub selected_profile: Option<SelectedPriceProfileV3>,
    pub schedule: Option<FrozenScheduleSelectionV1>,
    pub valid_until: Option<i64>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SimulationLine {
    pub ordinal: u16,
    pub selector: PriceSelectorV2,
    pub quantity: String,
    pub unit_amount_picos: String,
    pub pricing_quantity: String,
    pub amount_picos: String,
    pub price_source: SelectedUnitPriceSourceV2,
}

#[derive(Debug, Serialize)]
pub(crate) struct PriceSimulationResponse {
    pub scene: BillingScene,
    pub pricing_at: i64,
    pub context: SimulationContext,
    pub currency: Option<CurrencyCode>,
    pub coverage: PriceCalculationCoverage,
    pub unavailable_reason: Option<SimulationUnavailableReason>,
    pub tier_basis_quantity: Option<String>,
    pub selected_tier_min_quantity: Option<String>,
    pub subtotal_before_adjustment_picos: Option<String>,
    pub adjustment_factor_ppm: Option<i64>,
    pub subtotal_after_adjustment_picos: Option<String>,
    pub lines: Vec<SimulationLine>,
    pub issues: Vec<PriceCalculationIssue>,
}

fn invalid(error: impl std::fmt::Display) -> PriceSimulationError {
    PriceSimulationError::Invalid(error.to_string())
}
fn persistence(error: CatalogV2PersistenceError) -> PriceSimulationError {
    if matches!(
        error,
        CatalogV2PersistenceError::Persistence(cyder_database::error::PersistenceError::NotFound(
            _
        ))
    ) {
        PriceSimulationError::NotFound
    } else {
        PriceSimulationError::Unavailable
    }
}

fn unavailable(
    scene: BillingScene,
    at: i64,
    context: SimulationContext,
    reason: SimulationUnavailableReason,
) -> PriceSimulationResponse {
    PriceSimulationResponse {
        scene,
        pricing_at: at,
        context,
        currency: None,
        coverage: PriceCalculationCoverage::Unknown,
        unavailable_reason: Some(reason),
        tier_basis_quantity: None,
        selected_tier_min_quantity: None,
        subtotal_before_adjustment_picos: None,
        adjustment_factor_ppm: None,
        subtotal_after_adjustment_picos: None,
        lines: vec![],
        issues: vec![],
    }
}

fn calculate(
    scene: BillingScene,
    at: i64,
    context: SimulationContext,
    currency: &CurrencyCode,
    pricing: &ValidatedPricingPayloadV2,
    usage: &SimulationUsage,
    factor: Option<i64>,
) -> Result<PriceSimulationResponse, PriceSimulationError> {
    let quantities = usage.normalized_quantities(pricing, at).map_err(invalid)?;
    let specs = usage.image_specs().map_err(invalid)?;
    let images = specs
        .iter()
        .map(|spec| PriceCalculationImage {
            final_output: true,
            upstream_produced: true,
            spec: spec.as_ref(),
            native_id: None,
        })
        .collect::<Vec<_>>();
    let PriceCalculation {
        currency,
        coverage,
        tier_basis_quantity,
        selected_tier_min_quantity,
        pre_adjustment_amount_picos,
        adjusted_amount_picos,
        lines,
        issues,
        ..
    } = calculate_price(PriceCalculationInput {
        currency,
        pricing,
        scene,
        primary: scene != BillingScene::HostedImageTool,
        quantities: &quantities,
        image_results: &images,
        pricing_at: at,
        adjustment_factor_ppm: factor,
    })
    .map_err(invalid)?;
    let known = matches!(
        coverage,
        PriceCalculationCoverage::Complete | PriceCalculationCoverage::Partial
    );
    Ok(PriceSimulationResponse {
        scene,
        pricing_at: at,
        context,
        currency: Some(currency),
        coverage,
        unavailable_reason: None,
        tier_basis_quantity: tier_basis_quantity.map(|v| v.to_string()),
        selected_tier_min_quantity: selected_tier_min_quantity.map(|v| v.to_string()),
        subtotal_before_adjustment_picos: known
            .then_some(pre_adjustment_amount_picos)
            .flatten()
            .map(|v| v.to_string()),
        adjustment_factor_ppm: factor,
        subtotal_after_adjustment_picos: known
            .then_some(adjusted_amount_picos)
            .flatten()
            .map(|v| v.to_string()),
        lines: lines
            .into_iter()
            .map(|line| SimulationLine {
                ordinal: line.ordinal,
                selector: line.selector,
                quantity: line.quantity.to_string(),
                unit_amount_picos: line.unit_amount_picos.to_string(),
                pricing_quantity: line.pricing_quantity.to_string(),
                amount_picos: line.amount_picos.to_string(),
                price_source: line.price_source,
            })
            .collect(),
        issues,
    })
}

fn check_generations(
    catalog: &CatalogService,
    pricing: u64,
    accounting: Option<u64>,
) -> Result<(), PriceSimulationError> {
    if pricing % 2 != 0
        || catalog.pricing_generation() != pricing
        || accounting
            .is_some_and(|value| value % 2 != 0 || catalog.accounting_generation() != value)
    {
        return Err(PriceSimulationError::ContextConflict);
    }
    Ok(())
}

pub(crate) async fn simulate_model(
    catalog: &CatalogService,
    database: &DatabaseRuntime,
    model_id: i64,
    request: ModelPriceSimulationRequest,
) -> Result<PriceSimulationResponse, PriceSimulationError> {
    simulate_model_read(catalog, database, model_id, request, std::future::ready(())).await
}

async fn simulate_model_read(
    catalog: &CatalogService,
    database: &DatabaseRuntime,
    model_id: i64,
    request: ModelPriceSimulationRequest,
    after_read: impl std::future::Future<Output = ()>,
) -> Result<PriceSimulationResponse, PriceSimulationError> {
    if model_id <= 0
        || request.pricing_at < 0
        || request.expected_model_revision < 0
        || request.expected_profile_revision < 0
    {
        return Err(invalid("invalid model, revisions or pricing time"));
    }
    request.usage.validate(request.scene).map_err(invalid)?;
    let snapshot = catalog
        .get_models_catalog()
        .await
        .map_err(|_| PriceSimulationError::ContextConflict)?;
    if !snapshot.models.iter().any(|model| model.id == model_id) {
        return Err(PriceSimulationError::NotFound);
    }
    let pricing_generation = catalog.pricing_generation();
    let accounting_generation = catalog.accounting_generation();
    check_generations(catalog, pricing_generation, Some(accounting_generation))?;
    let model = CatalogV2Repository::get_model(database, model_id)
        .await
        .map_err(persistence)?;
    if model.root.deleted_at.is_some()
        || !model
            .current
            .capabilities
            .billing_scenes()
            .any(|scene| scene == request.scene)
    {
        return Err(PriceSimulationError::NotFound);
    }
    let profile = CatalogV2Repository::list_accounting_profiles(database, Some(model_id))
        .await
        .map_err(persistence)?
        .into_iter()
        .find(|p| p.root.scene == request.scene)
        .ok_or(PriceSimulationError::NotFound)?;
    if model.root.revision != request.expected_model_revision
        || profile.root.revision != request.expected_profile_revision
    {
        return Err(PriceSimulationError::ContextConflict);
    }
    after_read.await;
    let mut context = SimulationContext {
        kind: SimulationContextKind::ModelBinding,
        model_id: Some(model_id),
        model_revision: Some(model.root.revision),
        profile_revision: Some(profile.root.revision),
        pricing_generation,
        accounting_generation: Some(accounting_generation),
        rate_card_id: profile.current.rate_card_id,
        rate_card_version_id: None,
        rate_card_schema_version: None,
        pricing_digest: None,
        selected_profile: None,
        schedule: None,
        valid_until: None,
    };
    let response = if let Some(card_id) = profile.current.rate_card_id {
        match resolve_valuation_price_for_model(
            catalog,
            database,
            request.scene,
            model_id,
            card_id,
            request.pricing_at,
        )
        .await
        {
            Ok(resolution) => {
                let price = resolution.price;
                let card = price
                    .rate_card
                    .selected_v2_card(request.scene, request.pricing_at)
                    .map_err(invalid)?;
                context.rate_card_version_id = Some(price.version_id());
                context.rate_card_schema_version = Some(price.schema_version());
                context.pricing_digest = Some(match &price.rate_card {
                    cyder_domain::cost::rating::v5::FrozenRateCardAny::V2(v) => {
                        v.pricing.digest().to_hex()
                    }
                    cyder_domain::cost::rating::v5::FrozenRateCardAny::V3(v) => {
                        v.pricing().digest().to_hex()
                    }
                });
                context.selected_profile = Some(
                    price
                        .selected_profile(request.pricing_at)
                        .map_err(invalid)?,
                );
                context.schedule = price.schedule().cloned();
                context.valid_until = resolution.valid_until;
                calculate(
                    request.scene,
                    request.pricing_at,
                    context,
                    price.currency(),
                    &card.pricing,
                    &request.usage,
                    price.adjustment.map(|v| v.factor_ppm),
                )?
            }
            Err(failure) => {
                context.valid_until = failure.valid_until;
                let reason = match failure.kind {
                    RatingContextFailureKind::MissingEffectiveRateCardVersion => {
                        SimulationUnavailableReason::MissingEffectiveRateCardVersion
                    }
                    RatingContextFailureKind::BillingSceneMismatch => {
                        SimulationUnavailableReason::SceneMismatch
                    }
                    RatingContextFailureKind::ScheduleUnavailable => {
                        SimulationUnavailableReason::ScheduleUnavailable
                    }
                    RatingContextFailureKind::MissingEffectiveScheduleVersion => {
                        SimulationUnavailableReason::MissingEffectiveScheduleVersion
                    }
                    RatingContextFailureKind::InvalidRateCardSnapshot => {
                        SimulationUnavailableReason::InvalidPrice
                    }
                    RatingContextFailureKind::RateCardStore
                    | RatingContextFailureKind::PricingAdjustmentStore => {
                        return Err(PriceSimulationError::Unavailable);
                    }
                };
                unavailable(request.scene, request.pricing_at, context, reason)
            }
        }
    } else {
        unavailable(
            request.scene,
            request.pricing_at,
            context,
            SimulationUnavailableReason::MissingBinding,
        )
    };
    let latest_model = CatalogV2Repository::get_model(database, model_id)
        .await
        .map_err(persistence)?;
    let latest_profile = CatalogV2Repository::get_accounting_profile(database, profile.root.id)
        .await
        .map_err(persistence)?;
    let latest_snapshot = catalog
        .trusted_models_catalog_snapshot()
        .await
        .map_err(|_| PriceSimulationError::ContextConflict)?;
    if latest_model.root.revision != model.root.revision
        || latest_profile.root.revision != profile.root.revision
        || !Arc::ptr_eq(&snapshot, &latest_snapshot)
    {
        return Err(PriceSimulationError::ContextConflict);
    }
    check_generations(catalog, pricing_generation, Some(accounting_generation))?;
    Ok(response)
}

pub(crate) async fn simulate_draft(
    catalog: &CatalogService,
    request: DraftPriceSimulationRequest,
) -> Result<PriceSimulationResponse, PriceSimulationError> {
    if request.pricing_at < 0 {
        return Err(invalid("invalid pricing time"));
    }
    request.usage.validate(request.scene).map_err(invalid)?;
    let currency = CurrencyCode::parse(&request.currency).map_err(invalid)?;
    // Structural V3 validation deliberately does not invoke publication validation.
    let pricing = ValidatedPricingPayloadV3::try_new(request.scene, request.pricing_payload)
        .map_err(invalid)?;
    let generation = catalog.pricing_generation();
    check_generations(catalog, generation, None)?;
    let schedule = if let Some(id) = pricing.schedule_id() {
        match resolve_price_schedule(catalog, id, request.pricing_at).await {
            Ok((version, boundary)) => Some((
                FrozenScheduleSelectionV1::from_version(&version, request.pricing_at)
                    .map_err(invalid)?,
                boundary,
            )),
            Err(reason) => {
                check_generations(catalog, generation, None)?;
                let mut context = draft_context(generation, pricing.digest().to_hex());
                context.valid_until = reason.valid_until;
                let mut response = unavailable(
                    request.scene,
                    request.pricing_at,
                    context,
                    if reason.kind == RatingContextFailureKind::MissingEffectiveScheduleVersion {
                        SimulationUnavailableReason::MissingEffectiveScheduleVersion
                    } else {
                        SimulationUnavailableReason::ScheduleUnavailable
                    },
                );
                response.currency = Some(currency);
                return Ok(response);
            }
        }
    } else {
        None
    };
    let matched = schedule.as_ref().map(|(value, _)| value.matched);
    let selected = pricing
        .selected_v2_standard_pricing(matched)
        .map_err(invalid)?;
    let mut context = draft_context(generation, pricing.digest().to_hex());
    context.selected_profile = Some(pricing.selected_profile(matched).map_err(invalid)?.0);
    if let Some((schedule, boundary)) = schedule {
        context.schedule = Some(schedule);
        context.valid_until = Some(boundary);
    }
    let result = calculate(
        request.scene,
        request.pricing_at,
        context,
        &currency,
        &selected,
        &request.usage,
        None,
    )?;
    check_generations(catalog, generation, None)?;
    Ok(result)
}

fn draft_context(generation: u64, digest: String) -> SimulationContext {
    SimulationContext {
        kind: SimulationContextKind::Draft,
        model_id: None,
        model_revision: None,
        profile_revision: None,
        pricing_generation: generation,
        accounting_generation: None,
        rate_card_id: None,
        rate_card_version_id: None,
        rate_card_schema_version: Some(3),
        pricing_digest: Some(digest),
        selected_profile: None,
        schedule: None,
        valid_until: None,
    }
}

#[cfg(test)]
pub(crate) mod tests;
