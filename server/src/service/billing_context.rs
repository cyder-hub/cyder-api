use chrono::Utc;
use serde::Serialize;

use crate::{
    cost::{
        rate_card::CurrencyCode,
        rating::{RatingContextSnapshot, RatingContextState},
    },
    database::{
        credit_account::CreditAccountRepository,
        credit_replenishment::CreditReplenishmentRepository,
        fx_rate::{FxRateRepository, FxRateRepositoryError, FxRateSnapshot},
        runtime::DatabaseRuntime,
    },
    fx::FxRatio,
    schema::enum_def::{BillingMode, FxRateDerivation, FxRateProvider},
    service::{
        app_state::AppState,
        cache::types::CacheModelRateCardBinding,
        rating_context::{
            RatingContextFailureKind, RatingContextResolution, RatingDispatchTarget,
            resolve_dispatch_rating_context,
        },
        runtime::credit::{CreditAdmissionError, CreditRuntimeLease, CreditRuntimeSnapshot},
    },
};

pub(crate) const BILLING_CONTEXT_SCHEMA_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ModelBillingReadiness {
    Free,
    MeteredReady,
    MissingRateCardBinding,
}

pub(crate) const fn project_model_billing_readiness(
    billing_mode: BillingMode,
    rate_card_binding: Option<CacheModelRateCardBinding>,
) -> ModelBillingReadiness {
    match (billing_mode, rate_card_binding) {
        (BillingMode::Free, _) => ModelBillingReadiness::Free,
        (BillingMode::Metered, Some(_)) => ModelBillingReadiness::MeteredReady,
        (BillingMode::Metered, None) => ModelBillingReadiness::MissingRateCardBinding,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum BillingPreflightFailureKind {
    MissingRateCardBinding,
    MissingRateCardVersion,
    InvalidRateCardBinding,
    RateCardUnavailable,
    InvalidRateCardSnapshot,
    ModelKindMismatch,
    PromotionUnavailable,
    InvalidRatingContext,
    GlobalFxMissing,
    FxPairMissing,
    FxUnavailable,
    FxIntegrity,
    CreditAccountMissing,
    CreditAccountClosed,
    CreditBalanceExhausted,
    CreditUnavailable,
    CreditIntegrity,
    CreditCurrencyMismatch,
    LookupTimeout,
    PricingBoundaryCrossed,
}

impl BillingPreflightFailureKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::MissingRateCardBinding => "missing_rate_card_binding",
            Self::MissingRateCardVersion => "missing_rate_card_version",
            Self::InvalidRateCardBinding => "invalid_rate_card_binding",
            Self::RateCardUnavailable => "rate_card_unavailable",
            Self::InvalidRateCardSnapshot => "invalid_rate_card_snapshot",
            Self::ModelKindMismatch => "model_kind_mismatch",
            Self::PromotionUnavailable => "promotion_unavailable",
            Self::InvalidRatingContext => "invalid_rating_context",
            Self::GlobalFxMissing => "global_fx_missing",
            Self::FxPairMissing => "fx_pair_missing",
            Self::FxUnavailable => "fx_unavailable",
            Self::FxIntegrity => "fx_integrity",
            Self::CreditAccountMissing => "credit_account_missing",
            Self::CreditAccountClosed => "credit_account_closed",
            Self::CreditBalanceExhausted => "credit_balance_exhausted",
            Self::CreditUnavailable => "credit_unavailable",
            Self::CreditIntegrity => "credit_integrity",
            Self::CreditCurrencyMismatch => "credit_currency_mismatch",
            Self::LookupTimeout => "lookup_timeout",
            Self::PricingBoundaryCrossed => "pricing_boundary_crossed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BillingPreflightFailure {
    pub(crate) kind: BillingPreflightFailureKind,
    pub(crate) credit_snapshot: Option<CreditRuntimeSnapshot>,
    pub(crate) next_replenishment_at: Option<i64>,
}

impl BillingPreflightFailure {
    pub(crate) const fn new(kind: BillingPreflightFailureKind) -> Self {
        Self {
            kind,
            credit_snapshot: None,
            next_replenishment_at: None,
        }
    }

    fn with_credit(
        kind: BillingPreflightFailureKind,
        credit_snapshot: CreditRuntimeSnapshot,
    ) -> Self {
        Self {
            kind,
            credit_snapshot: Some(credit_snapshot),
            next_replenishment_at: None,
        }
    }

    fn with_next_replenishment_at(mut self, next_replenishment_at: Option<i64>) -> Self {
        self.next_replenishment_at = next_replenishment_at;
        self
    }
}

/// Request-scoped facts frozen at the exact UTC millisecond where the upstream
/// request begins. FREE snapshots deliberately contain no pricing dependencies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct BillingContextSnapshot {
    pub(crate) schema_version: u16,
    pub(crate) pricing_at: i64,
    pub(crate) billing_mode: BillingMode,
    pub(crate) rating_context: Option<RatingContextSnapshot>,
    pub(crate) fx: Option<BillingFxSnapshot>,
    pub(crate) credit: Option<CreditRuntimeSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct BillingFxSnapshot {
    pub(crate) source_currency: CurrencyCode,
    pub(crate) account_currency: CurrencyCode,
    pub(crate) ratio: FxRatio,
    pub(crate) fact_id: i64,
    pub(crate) observation_id: i64,
    pub(crate) derivation: Option<FxRateDerivation>,
    pub(crate) readiness_anchor_only: bool,
    pub(crate) provider: FxRateProvider,
    pub(crate) provider_date: String,
    pub(crate) published_at: i64,
    pub(crate) fetched_at: i64,
    pub(crate) effective_at: i64,
    pub(crate) created_at: i64,
}

impl From<FxRateSnapshot> for BillingFxSnapshot {
    fn from(snapshot: FxRateSnapshot) -> Self {
        Self {
            source_currency: snapshot.source_currency,
            account_currency: snapshot.account_currency,
            ratio: snapshot.ratio,
            fact_id: snapshot.fact_id,
            observation_id: snapshot.observation_id,
            derivation: snapshot.derivation,
            readiness_anchor_only: snapshot.readiness_anchor_only,
            provider: snapshot.provider,
            provider_date: snapshot.provider_date.to_string(),
            published_at: snapshot.published_at,
            fetched_at: snapshot.fetched_at,
            effective_at: snapshot.effective_at,
            created_at: snapshot.created_at,
        }
    }
}

impl BillingContextSnapshot {
    fn free(pricing_at: i64) -> Self {
        Self {
            schema_version: BILLING_CONTEXT_SCHEMA_VERSION,
            pricing_at,
            billing_mode: BillingMode::Free,
            rating_context: None,
            fx: None,
            credit: None,
        }
    }

    fn metered(
        pricing_at: i64,
        rating_context: RatingContextSnapshot,
        fx: BillingFxSnapshot,
        credit: CreditRuntimeSnapshot,
    ) -> Result<Self, BillingPreflightFailure> {
        let version = rating_context.version().ok_or_else(|| {
            BillingPreflightFailure::new(BillingPreflightFailureKind::MissingRateCardVersion)
        })?;
        let account_currency = credit.facts.currency.as_str();
        if rating_context.pricing_at() != pricing_at
            || rating_context.state() != RatingContextState::Resolved
            || fx.source_currency != *version.currency()
            || fx.account_currency.as_str() != account_currency
        {
            return Err(BillingPreflightFailure::new(
                BillingPreflightFailureKind::CreditCurrencyMismatch,
            ));
        }
        Ok(Self {
            schema_version: BILLING_CONTEXT_SCHEMA_VERSION,
            pricing_at,
            billing_mode: BillingMode::Metered,
            rating_context: Some(rating_context),
            fx: Some(fx),
            credit: Some(credit),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BillingDispatchTarget {
    pub(crate) api_key_id: i64,
    pub(crate) billing_mode: BillingMode,
    pub(crate) rating: RatingDispatchTarget,
}

pub(crate) struct BillingContextResolution {
    snapshot: BillingContextSnapshot,
    rating_resolution: Option<RatingContextResolution>,
    credit_lease: Option<CreditRuntimeLease>,
}

pub(crate) struct BillingDispatchResolution {
    pub(crate) pricing_at: i64,
    pub(crate) snapshot: Option<BillingContextSnapshot>,
}

impl BillingContextResolution {
    pub(crate) fn snapshot(&self) -> &BillingContextSnapshot {
        &self.snapshot
    }

    pub(crate) fn take_credit_lease(&mut self) -> Option<CreditRuntimeLease> {
        self.credit_lease.take()
    }

    pub(crate) async fn release_credit_lease(&mut self) {
        if let Some(lease) = self.credit_lease.take() {
            lease.release().await;
        }
    }

    pub(crate) async fn at_pricing_time(
        &self,
        database: &DatabaseRuntime,
        pricing_at: i64,
    ) -> Result<Option<BillingContextSnapshot>, BillingPreflightFailure> {
        match self.snapshot.billing_mode {
            BillingMode::Free => Ok(Some(BillingContextSnapshot::free(pricing_at))),
            BillingMode::Metered => {
                let Some(rating_context) = self
                    .rating_resolution
                    .as_ref()
                    .and_then(|resolution| resolution.at_pricing_time(pricing_at))
                    .and_then(|resolution| resolution.snapshot)
                else {
                    return Ok(None);
                };
                let rate_currency = rating_context
                    .version()
                    .ok_or_else(|| {
                        BillingPreflightFailure::new(
                            BillingPreflightFailureKind::MissingRateCardVersion,
                        )
                    })?
                    .currency()
                    .clone();
                let credit = self.snapshot.credit.clone().ok_or_else(|| {
                    BillingPreflightFailure::new(BillingPreflightFailureKind::InvalidRatingContext)
                })?;
                let account_currency = credit.facts.currency.as_str().parse().map_err(|_| {
                    BillingPreflightFailure::new(
                        BillingPreflightFailureKind::CreditCurrencyMismatch,
                    )
                })?;
                let fx = FxRateRepository::resolve(
                    database,
                    rate_currency,
                    account_currency,
                    pricing_at,
                )
                .await
                .map_err(map_fx_failure)?;
                BillingContextSnapshot::metered(
                    pricing_at,
                    rating_context,
                    BillingFxSnapshot::from(fx),
                    credit,
                )
                .map(Some)
            }
        }
    }

    /// Performs the final asynchronous FX lookup before assigning the dispatch
    /// timestamp. The returned context is then revalidated synchronously at
    /// that timestamp so a Rate Card or Promotion boundary crossed during the
    /// lookup cannot be sent with stale pricing facts.
    pub(crate) async fn at_dispatch_boundary(
        &self,
        database: &DatabaseRuntime,
    ) -> Result<BillingDispatchResolution, BillingPreflightFailure> {
        let lookup_at = Utc::now().timestamp_millis().max(0);
        let prepared = self.at_pricing_time(database, lookup_at).await?;
        let pricing_at = Utc::now().timestamp_millis().max(0);
        let snapshot = match prepared {
            Some(prepared) => self.finalize_dispatch_context(prepared, pricing_at)?,
            None => None,
        };
        Ok(BillingDispatchResolution {
            pricing_at,
            snapshot,
        })
    }

    fn finalize_dispatch_context(
        &self,
        prepared: BillingContextSnapshot,
        pricing_at: i64,
    ) -> Result<Option<BillingContextSnapshot>, BillingPreflightFailure> {
        if prepared.billing_mode != self.snapshot.billing_mode || prepared.pricing_at > pricing_at {
            return Err(BillingPreflightFailure::new(
                BillingPreflightFailureKind::InvalidRatingContext,
            ));
        }
        match prepared.billing_mode {
            BillingMode::Free => Ok(Some(BillingContextSnapshot::free(pricing_at))),
            BillingMode::Metered => {
                let Some(rating_context) = self
                    .rating_resolution
                    .as_ref()
                    .and_then(|resolution| resolution.at_pricing_time(pricing_at))
                    .and_then(|resolution| resolution.snapshot)
                else {
                    return Ok(None);
                };
                let fx = prepared.fx.ok_or_else(|| {
                    BillingPreflightFailure::new(BillingPreflightFailureKind::FxIntegrity)
                })?;
                let credit = prepared.credit.ok_or_else(|| {
                    BillingPreflightFailure::new(BillingPreflightFailureKind::CreditIntegrity)
                })?;
                BillingContextSnapshot::metered(pricing_at, rating_context, fx, credit).map(Some)
            }
        }
    }
}

pub(crate) async fn resolve_dispatch_billing_context(
    app_state: &AppState,
    target: BillingDispatchTarget,
    pricing_at: i64,
) -> Result<BillingContextResolution, BillingPreflightFailure> {
    if target.billing_mode == BillingMode::Free {
        return Ok(BillingContextResolution {
            snapshot: BillingContextSnapshot::free(pricing_at),
            rating_resolution: None,
            credit_lease: None,
        });
    }
    if project_model_billing_readiness(target.billing_mode, target.rating.rate_card_binding)
        == ModelBillingReadiness::MissingRateCardBinding
    {
        return Err(BillingPreflightFailure::new(
            BillingPreflightFailureKind::MissingRateCardBinding,
        ));
    }

    let rating_resolution =
        resolve_dispatch_rating_context(&app_state.catalog, target.rating, pricing_at).await;
    let rating_context = resolved_rating_context(&rating_resolution)?;
    let account = CreditAccountRepository::load_by_api_key(&app_state.database, target.api_key_id)
        .await
        .map_err(|_| BillingPreflightFailure::new(BillingPreflightFailureKind::CreditUnavailable))?
        .ok_or_else(|| {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditAccountMissing)
        })?;
    let account_currency = account.currency.as_str().parse().map_err(|_| {
        BillingPreflightFailure::new(BillingPreflightFailureKind::CreditCurrencyMismatch)
    })?;
    let rate_currency = rating_context
        .version()
        .ok_or_else(|| {
            BillingPreflightFailure::new(BillingPreflightFailureKind::MissingRateCardVersion)
        })?
        .currency()
        .clone();
    let fx = FxRateRepository::resolve(
        &app_state.database,
        rate_currency,
        account_currency,
        pricing_at,
    )
    .await
    .map_err(map_fx_failure)?;
    let lease = match app_state.credit_runtime.admit(account.id).await {
        Ok(lease) => lease,
        Err(error) => {
            let failure = map_credit_failure(error);
            if failure.kind != BillingPreflightFailureKind::CreditBalanceExhausted {
                return Err(failure);
            }
            let next_replenishment_at =
                CreditReplenishmentRepository::load_by_account(&app_state.database, account.id)
                    .await
                    .ok()
                    .flatten()
                    .and_then(|plan| plan.enabled.then_some(plan.next_scheduled_at).flatten());
            return Err(failure.with_next_replenishment_at(next_replenishment_at));
        }
    };
    let credit = lease.snapshot().clone();
    if credit.facts.api_key_id != target.api_key_id
        || credit.facts.account_id != account.id
        || credit.facts.currency != account.currency
    {
        lease.release().await;
        return Err(BillingPreflightFailure::new(
            BillingPreflightFailureKind::CreditCurrencyMismatch,
        ));
    }
    let snapshot = match BillingContextSnapshot::metered(
        pricing_at,
        rating_context,
        BillingFxSnapshot::from(fx),
        credit,
    ) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            lease.release().await;
            return Err(error);
        }
    };
    Ok(BillingContextResolution {
        snapshot,
        rating_resolution: Some(rating_resolution),
        credit_lease: Some(lease),
    })
}

fn resolved_rating_context(
    resolution: &RatingContextResolution,
) -> Result<RatingContextSnapshot, BillingPreflightFailure> {
    if let Some(failure) = resolution.failure {
        return Err(BillingPreflightFailure::new(map_rating_failure(failure)));
    }
    let snapshot = resolution.snapshot.clone().ok_or_else(|| {
        BillingPreflightFailure::new(BillingPreflightFailureKind::InvalidRatingContext)
    })?;
    match snapshot.state() {
        RatingContextState::Resolved if snapshot.version().is_some() => Ok(snapshot),
        RatingContextState::MissingBinding => Err(BillingPreflightFailure::new(
            BillingPreflightFailureKind::MissingRateCardBinding,
        )),
        RatingContextState::MissingEffectiveVersion => Err(BillingPreflightFailure::new(
            BillingPreflightFailureKind::MissingRateCardVersion,
        )),
        RatingContextState::Resolved | RatingContextState::ResolutionFailed => Err(
            BillingPreflightFailure::new(BillingPreflightFailureKind::InvalidRatingContext),
        ),
    }
}

const fn map_rating_failure(failure: RatingContextFailureKind) -> BillingPreflightFailureKind {
    match failure {
        RatingContextFailureKind::InvalidBindingSnapshot => {
            BillingPreflightFailureKind::InvalidRateCardBinding
        }
        RatingContextFailureKind::RateCardStore
        | RatingContextFailureKind::RateCardSnapshotMissing => {
            BillingPreflightFailureKind::RateCardUnavailable
        }
        RatingContextFailureKind::InvalidRateCardSnapshot => {
            BillingPreflightFailureKind::InvalidRateCardSnapshot
        }
        RatingContextFailureKind::ModelKindMismatch => {
            BillingPreflightFailureKind::ModelKindMismatch
        }
        RatingContextFailureKind::PromotionStore => {
            BillingPreflightFailureKind::PromotionUnavailable
        }
        RatingContextFailureKind::InvalidContextSnapshot => {
            BillingPreflightFailureKind::InvalidRatingContext
        }
    }
}

fn map_fx_failure(error: FxRateRepositoryError) -> BillingPreflightFailure {
    let kind = match error {
        FxRateRepositoryError::GlobalRateMissing { .. } => {
            BillingPreflightFailureKind::GlobalFxMissing
        }
        FxRateRepositoryError::PairMissing { .. } => BillingPreflightFailureKind::FxPairMissing,
        FxRateRepositoryError::Integrity(_)
        | FxRateRepositoryError::InvalidObservation(_)
        | FxRateRepositoryError::Conversion(_) => BillingPreflightFailureKind::FxIntegrity,
        _ => BillingPreflightFailureKind::FxUnavailable,
    };
    BillingPreflightFailure::new(kind)
}

fn map_credit_failure(error: CreditAdmissionError) -> BillingPreflightFailure {
    match error {
        CreditAdmissionError::Exhausted(snapshot) => BillingPreflightFailure::with_credit(
            BillingPreflightFailureKind::CreditBalanceExhausted,
            snapshot,
        ),
        CreditAdmissionError::Closed(snapshot) => BillingPreflightFailure::with_credit(
            BillingPreflightFailureKind::CreditAccountClosed,
            snapshot,
        ),
        CreditAdmissionError::AccountNotFound => {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditAccountMissing)
        }
        CreditAdmissionError::StateUnavailable(_) => {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditUnavailable)
        }
        CreditAdmissionError::Integrity(_) => {
            BillingPreflightFailure::new(BillingPreflightFailureKind::CreditIntegrity)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::NaiveDate;
    use uuid::Uuid;

    use super::*;
    use crate::{
        database::{
            TestDatabase,
            fx_rate::FxManualObservationInput,
            model::Model,
            provider::{NewProvider, Provider},
            upstream_source::NewUpstreamSource,
        },
        fx::FxRatePair,
        schema::enum_def::{ModelKind, ProviderApiKeyMode, UpstreamProfileType},
        service::app_state::create_test_app_state,
    };

    #[derive(Clone, Copy)]
    struct SeedOptions {
        billing_mode: BillingMode,
        binding: bool,
        version: bool,
        rate_currency: &'static str,
        fx_pair: Option<(&'static str, &'static str)>,
        account: Option<(&'static str, i64)>,
    }

    async fn seeded_app(
        name: &str,
        options: SeedOptions,
    ) -> (Arc<AppState>, BillingDispatchTarget, i64) {
        let database = TestDatabase::new_sqlite_default(name).await;
        let runtime = database.runtime();
        let provider_id = 71_001;
        let source_id = 71_002;
        Provider::create(
            &runtime,
            &NewProvider {
                id: provider_id,
                provider_key: "billing-preflight-provider".to_string(),
                name: "Billing Preflight Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &NewUpstreamSource {
                id: source_id,
                provider_id,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://api.example.com/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .unwrap();
        let model = Model::create(
            &runtime,
            provider_id,
            "billing-preflight-model",
            None,
            ModelKind::Chat,
            options.billing_mode,
            true,
        )
        .await
        .unwrap();
        let card_id = 72_001;
        if options.binding || options.version {
            let version_sql = options
                .version
                .then(|| {
                    format!(
                        "INSERT INTO rate_card_version (
                        id, rate_card_id, version_number, state, revision, effective_from,
                        created_at, updated_at
                     ) VALUES (72101, {card_id}, 1, 'PUBLISHED', 1, 100, 1, 1);
                     INSERT INTO rate_card_price_band (
                        id, version_id, min_total_input_tokens, created_at, updated_at
                     ) VALUES (72102, 72101, 0, 1, 1);
                     INSERT INTO rate_card_price_item (
                        id, price_band_id, meter, amount_picos, pricing_quantity,
                        charge_trigger, created_at, updated_at
                     ) VALUES (72103, 72102, 'token.uncached_input', 0, 1000, NULL, 1, 1);"
                    )
                })
                .unwrap_or_default();
            let binding_sql = options
                .binding
                .then(|| {
                    format!(
                        "INSERT INTO model_rate_card_binding (
                    model_id, rate_card_id, revision, created_at, updated_at
                 ) VALUES ({}, {card_id}, 1, 1, 1);",
                        model.id,
                    )
                })
                .unwrap_or_default();
            database
                .execute_sqlite_batch(format!(
                    "INSERT INTO rate_card (
                        id, name, name_key, description, model_kind, currency_code,
                        state, revision, created_at, updated_at
                     ) VALUES (
                        {card_id}, 'Billing preflight', 'billing preflight', NULL, 'CHAT', '{}',
                        'ACTIVE', 0, 1, 1
                     );
                     {version_sql}
                     {binding_sql}",
                    options.rate_currency,
                ))
                .await
                .unwrap();
        }
        let api_key_id = 73_001;
        if let Some((currency, available)) = options.account {
            let account_id = 73_101;
            let (transaction_sql, revision, last_transaction) = if available == 0 {
                (String::new(), 0, "NULL".to_string())
            } else if available > 0 {
                (
                    format!(
                        "INSERT INTO credit_transaction (
                            id, credit_account_id, kind, amount_picos, created_at
                         ) VALUES (73102, {account_id}, 'OPENING_GRANT', {available}, 1);"
                    ),
                    1,
                    "73102".to_string(),
                )
            } else {
                (
                    format!(
                        "INSERT INTO credit_transaction (
                            id, credit_account_id, kind, amount_picos, operation_id, reason, created_at
                         ) VALUES (
                            73102, {account_id}, 'MANUAL_DEDUCT', {available},
                            '00000000-0000-4000-8000-000000000001', 'negative test balance', 1
                         );"
                    ),
                    1,
                    "73102".to_string(),
                )
            };
            database
                .execute_sqlite_batch(format!(
                    "INSERT INTO api_key (
                        id, api_key_hash, key_prefix, key_last4, name,
                        created_at, updated_at
                     ) VALUES (
                        {api_key_id}, 'hash', 'sk-test', 'test', 'billing test key', 1, 1
                     );
                     INSERT INTO credit_account (
                        id, api_key_id, currency, status, revision, created_at, updated_at
                     ) VALUES ({account_id}, {api_key_id}, '{currency}', 'OPEN', 0, 1, 1);
                     {transaction_sql}
                     INSERT INTO credit_balance_projection (
                        credit_account_id, revision, available_amount_picos,
                        consumed_amount_picos, unknown_exposure_count,
                        last_transaction_id, updated_at
                     ) VALUES (
                        {account_id}, {revision}, {available}, 0, 0, {last_transaction}, 1
                     );"
                ))
                .await
                .unwrap();
        }
        if let Some((base, quote)) = options.fx_pair {
            let input = FxManualObservationInput::try_new(
                Uuid::from_u128(0x00000000000040008000000000000002),
                FxRatePair::try_new(
                    CurrencyCode::parse(base).unwrap(),
                    CurrencyCode::parse(quote).unwrap(),
                )
                .unwrap(),
                FxRatio::try_new(7, 1).unwrap(),
                "billing preflight fixture",
                100,
                NaiveDate::from_ymd_opt(2026, 8, 26).unwrap(),
            )
            .unwrap();
            FxRateRepository::append_manual(&runtime, input)
                .await
                .unwrap();
        }
        let app_state = create_test_app_state(database).await;
        let target = BillingDispatchTarget {
            api_key_id,
            billing_mode: options.billing_mode,
            rating: RatingDispatchTarget {
                provider_id,
                model_id: model.id,
                model_kind: ModelKind::Chat,
                upstream_source_id: source_id,
                rate_card_binding: options.binding.then_some(CacheModelRateCardBinding {
                    rate_card_id: card_id,
                    revision: 1,
                }),
            },
        };
        (app_state, target, 73_101)
    }

    #[test]
    fn readiness_uses_model_mode_and_free_ignores_binding() {
        let binding = Some(CacheModelRateCardBinding {
            rate_card_id: 1,
            revision: 2,
        });
        assert_eq!(
            project_model_billing_readiness(BillingMode::Free, None),
            ModelBillingReadiness::Free
        );
        assert_eq!(
            project_model_billing_readiness(BillingMode::Free, binding),
            ModelBillingReadiness::Free
        );
        assert_eq!(
            project_model_billing_readiness(BillingMode::Metered, None),
            ModelBillingReadiness::MissingRateCardBinding
        );
        assert_eq!(
            project_model_billing_readiness(BillingMode::Metered, binding),
            ModelBillingReadiness::MeteredReady
        );
    }

    #[test]
    fn controlled_failure_registry_is_stable_and_unique() {
        let all = [
            BillingPreflightFailureKind::MissingRateCardBinding,
            BillingPreflightFailureKind::MissingRateCardVersion,
            BillingPreflightFailureKind::InvalidRateCardBinding,
            BillingPreflightFailureKind::RateCardUnavailable,
            BillingPreflightFailureKind::InvalidRateCardSnapshot,
            BillingPreflightFailureKind::ModelKindMismatch,
            BillingPreflightFailureKind::PromotionUnavailable,
            BillingPreflightFailureKind::InvalidRatingContext,
            BillingPreflightFailureKind::GlobalFxMissing,
            BillingPreflightFailureKind::FxPairMissing,
            BillingPreflightFailureKind::FxUnavailable,
            BillingPreflightFailureKind::FxIntegrity,
            BillingPreflightFailureKind::CreditAccountMissing,
            BillingPreflightFailureKind::CreditAccountClosed,
            BillingPreflightFailureKind::CreditBalanceExhausted,
            BillingPreflightFailureKind::CreditUnavailable,
            BillingPreflightFailureKind::CreditIntegrity,
            BillingPreflightFailureKind::CreditCurrencyMismatch,
            BillingPreflightFailureKind::LookupTimeout,
            BillingPreflightFailureKind::PricingBoundaryCrossed,
        ];
        let names = all.map(BillingPreflightFailureKind::as_str);
        let unique = names.into_iter().collect::<std::collections::BTreeSet<_>>();
        assert_eq!(unique.len(), all.len());
        assert!(unique.iter().all(|name| !name.is_empty()));
    }

    #[tokio::test]
    async fn free_resolves_without_rate_fx_account_or_credit_lease() {
        let (app_state, target, _) = seeded_app(
            "billing-preflight-free.sqlite",
            SeedOptions {
                billing_mode: BillingMode::Free,
                binding: false,
                version: false,
                rate_currency: "USD",
                fx_pair: None,
                account: None,
            },
        )
        .await;
        let mut resolution = resolve_dispatch_billing_context(&app_state, target, 200)
            .await
            .unwrap();
        assert_eq!(resolution.snapshot().billing_mode, BillingMode::Free);
        assert!(resolution.snapshot().rating_context.is_none());
        assert!(resolution.snapshot().fx.is_none());
        assert!(resolution.snapshot().credit.is_none());
        assert!(resolution.take_credit_lease().is_none());
        app_state.shutdown_persistence().await;
    }

    #[tokio::test]
    async fn metered_all_zero_card_freezes_same_time_fx_account_and_lease() {
        let (app_state, target, account_id) = seeded_app(
            "billing-preflight-ready.sqlite",
            SeedOptions {
                billing_mode: BillingMode::Metered,
                binding: true,
                version: true,
                rate_currency: "USD",
                fx_pair: Some(("USD", "CNY")),
                account: Some(("CNY", 10)),
            },
        )
        .await;
        let mut resolution = resolve_dispatch_billing_context(&app_state, target, 200)
            .await
            .unwrap();
        let snapshot = resolution.snapshot();
        assert_eq!(snapshot.pricing_at, 200);
        assert_eq!(snapshot.billing_mode, BillingMode::Metered);
        assert_eq!(snapshot.rating_context.as_ref().unwrap().pricing_at(), 200);
        assert_eq!(
            snapshot.fx.as_ref().unwrap().ratio,
            FxRatio::try_new(7, 1).unwrap()
        );
        assert_eq!(
            snapshot.credit.as_ref().unwrap().facts.account_id,
            account_id
        );
        assert_eq!(snapshot.credit.as_ref().unwrap().in_flight_count, 1);
        assert_eq!(
            app_state
                .credit_runtime
                .in_flight_count(account_id)
                .await
                .unwrap(),
            1
        );
        resolution.release_credit_lease().await;
        assert_eq!(
            app_state
                .credit_runtime
                .in_flight_count(account_id)
                .await
                .unwrap(),
            0
        );
        app_state.shutdown_persistence().await;
    }

    #[tokio::test]
    async fn dispatch_pricing_refreshes_fx_against_the_request_sent_timestamp() {
        let (app_state, target, _) = seeded_app(
            "billing-dispatch-fx-refresh.sqlite",
            SeedOptions {
                billing_mode: BillingMode::Metered,
                binding: true,
                version: true,
                rate_currency: "USD",
                fx_pair: Some(("USD", "CNY")),
                account: Some(("CNY", 10)),
            },
        )
        .await;
        let mut resolution = resolve_dispatch_billing_context(&app_state, target, 200)
            .await
            .unwrap();
        let initial_fact_id = resolution.snapshot().fx.as_ref().unwrap().fact_id;

        FxRateRepository::append_manual(
            &app_state.database,
            FxManualObservationInput::try_new(
                Uuid::from_u128(0x00000000000040008000000000000003),
                FxRatePair::try_new(
                    CurrencyCode::parse("USD").unwrap(),
                    CurrencyCode::parse("CNY").unwrap(),
                )
                .unwrap(),
                FxRatio::try_new(8, 1).unwrap(),
                "dispatch-time FX fixture",
                250,
                NaiveDate::from_ymd_opt(2026, 8, 26).unwrap(),
            )
            .unwrap(),
        )
        .await
        .unwrap();

        let dispatch = resolution
            .at_pricing_time(&app_state.database, 300)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(dispatch.pricing_at, 300);
        assert_ne!(dispatch.fx.as_ref().unwrap().fact_id, initial_fact_id);
        assert_eq!(
            dispatch.fx.as_ref().unwrap().ratio,
            FxRatio::try_new(8, 1).unwrap()
        );
        resolution.release_credit_lease().await;
        app_state.shutdown_persistence().await;
    }

    #[tokio::test]
    async fn dispatch_finalization_retimes_prepared_facts_after_async_lookup() {
        let (app_state, target, _) = seeded_app(
            "billing-dispatch-final-timestamp.sqlite",
            SeedOptions {
                billing_mode: BillingMode::Metered,
                binding: true,
                version: true,
                rate_currency: "USD",
                fx_pair: Some(("USD", "CNY")),
                account: Some(("CNY", 10)),
            },
        )
        .await;
        let mut resolution = resolve_dispatch_billing_context(&app_state, target, 200)
            .await
            .unwrap();
        let prepared = resolution
            .at_pricing_time(&app_state.database, 300)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(prepared.pricing_at, 300);

        let dispatch = resolution
            .finalize_dispatch_context(prepared, 350)
            .unwrap()
            .expect("the selected pricing facts remain valid at dispatch");
        assert_eq!(dispatch.pricing_at, 350);
        assert_eq!(dispatch.rating_context.as_ref().unwrap().pricing_at(), 350);
        assert!(dispatch.fx.as_ref().unwrap().fetched_at <= dispatch.pricing_at);
        assert!(dispatch.fx.as_ref().unwrap().created_at <= dispatch.pricing_at);

        let before_dispatch_lookup = Utc::now().timestamp_millis().max(0);
        let observed = resolution
            .at_dispatch_boundary(&app_state.database)
            .await
            .unwrap();
        let after_dispatch_lookup = Utc::now().timestamp_millis().max(0);
        assert!(observed.pricing_at >= before_dispatch_lookup);
        assert!(observed.pricing_at <= after_dispatch_lookup);
        assert_eq!(
            observed.snapshot.as_ref().unwrap().pricing_at,
            observed.pricing_at
        );

        resolution.release_credit_lease().await;
        app_state.shutdown_persistence().await;
    }

    #[tokio::test]
    async fn metered_configuration_fx_and_balance_gaps_fail_closed() {
        let cases = [
            (
                "billing-preflight-missing-binding.sqlite",
                SeedOptions {
                    billing_mode: BillingMode::Metered,
                    binding: false,
                    version: false,
                    rate_currency: "USD",
                    fx_pair: None,
                    account: None,
                },
                BillingPreflightFailureKind::MissingRateCardBinding,
            ),
            (
                "billing-preflight-missing-version.sqlite",
                SeedOptions {
                    billing_mode: BillingMode::Metered,
                    binding: true,
                    version: false,
                    rate_currency: "USD",
                    fx_pair: None,
                    account: None,
                },
                BillingPreflightFailureKind::MissingRateCardVersion,
            ),
            (
                "billing-preflight-missing-account.sqlite",
                SeedOptions {
                    billing_mode: BillingMode::Metered,
                    binding: true,
                    version: true,
                    rate_currency: "USD",
                    fx_pair: None,
                    account: None,
                },
                BillingPreflightFailureKind::CreditAccountMissing,
            ),
            (
                "billing-preflight-global-fx.sqlite",
                SeedOptions {
                    billing_mode: BillingMode::Metered,
                    binding: true,
                    version: true,
                    rate_currency: "CNY",
                    fx_pair: None,
                    account: Some(("CNY", 10)),
                },
                BillingPreflightFailureKind::GlobalFxMissing,
            ),
            (
                "billing-preflight-pair-fx.sqlite",
                SeedOptions {
                    billing_mode: BillingMode::Metered,
                    binding: true,
                    version: true,
                    rate_currency: "USD",
                    fx_pair: Some(("EUR", "USD")),
                    account: Some(("CNY", 10)),
                },
                BillingPreflightFailureKind::FxPairMissing,
            ),
            (
                "billing-preflight-zero.sqlite",
                SeedOptions {
                    billing_mode: BillingMode::Metered,
                    binding: true,
                    version: true,
                    rate_currency: "USD",
                    fx_pair: Some(("USD", "CNY")),
                    account: Some(("CNY", 0)),
                },
                BillingPreflightFailureKind::CreditBalanceExhausted,
            ),
            (
                "billing-preflight-negative.sqlite",
                SeedOptions {
                    billing_mode: BillingMode::Metered,
                    binding: true,
                    version: true,
                    rate_currency: "USD",
                    fx_pair: Some(("USD", "CNY")),
                    account: Some(("CNY", -1)),
                },
                BillingPreflightFailureKind::CreditBalanceExhausted,
            ),
        ];
        for (name, options, expected) in cases {
            let (app_state, target, _) = seeded_app(name, options).await;
            let failure = match resolve_dispatch_billing_context(&app_state, target, 200).await {
                Ok(mut resolution) => {
                    resolution.release_credit_lease().await;
                    panic!("{name} unexpectedly passed billing preflight")
                }
                Err(failure) => failure,
            };
            assert_eq!(failure.kind, expected, "{name}");
            if expected == BillingPreflightFailureKind::CreditBalanceExhausted {
                assert!(failure.credit_snapshot.is_some());
            }
            app_state.shutdown_persistence().await;
        }
    }
}
