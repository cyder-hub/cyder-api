use std::sync::Arc;

use serde::Serialize;
use thiserror::Error;

use crate::{
    controller::BaseError,
    cost::rating::{
        CostFactValidationError, MAX_RERATE_REASON_CHARS, RatingEngineError, RatingEngineInput,
        RatingRequestOutcome, RatingStatus, RatingTrigger, ReportedCostEvidence,
        ReportedCostProfile, ReportedCostState, rate_cost_fact,
    },
    database::{
        cost_fact::{
            AppendCostFactResult, CostFactRepository, CostFactRepositoryError, PersistedCostFact,
        },
        reported_cost_evidence::{
            ReportedCostEvidenceRepository, ReportedCostEvidenceRepositoryError,
        },
        request_record::RequestRecordRepository,
    },
    schema::enum_def::{RequestRecordStatus, UpstreamOutcome},
    service::{
        app_state::AppStoreError,
        rating_context::{RatingDispatchTarget, resolve_dispatch_rating_context},
    },
};

use super::mutation::AdminMutationRunner;

#[derive(Clone, Copy, Debug, Error, PartialEq, Eq)]
#[error("Cost Analysis projection refresh failed")]
pub(crate) struct CostProjectionRefreshError;

#[async_trait::async_trait]
pub(crate) trait CostProjectionRefresher: Send + Sync {
    async fn refresh_cost_projection(
        &self,
        request_record_id: i64,
    ) -> Result<(), CostProjectionRefreshError>;
}

pub(super) struct NoopCostProjectionRefresher;

#[async_trait::async_trait]
impl CostProjectionRefresher for NoopCostProjectionRefresher {
    async fn refresh_cost_projection(
        &self,
        _request_record_id: i64,
    ) -> Result<(), CostProjectionRefreshError> {
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum CostFactAdminError {
    #[error("rerate reason must contain 1 to {MAX_RERATE_REASON_CHARS} non-control characters")]
    InvalidReason,
    #[error("RequestRecord {request_id} was not found")]
    RequestNotFound { request_id: String },
    #[error("RequestRecord has no R7.4 initial CostFact")]
    InitialCostFactMissing,
    #[error("RequestRecord has no immutable UsageFact")]
    UsageFactMissing,
    #[error("RequestRecord initial CostFact has no frozen pricing context")]
    InitialContextMissing,
    #[error("RequestRecord target Model is unavailable for rerating")]
    ModelUnavailable,
    #[error("RequestRecord target identity no longer matches its Model")]
    TargetMismatch,
    #[error("rerating could not form a valid RatingContext")]
    ContextResolutionFailed,
    #[error(transparent)]
    CostFactRepository(#[from] CostFactRepositoryError),
    #[error(transparent)]
    ReportedRepository(#[from] ReportedCostEvidenceRepositoryError),
    #[error(transparent)]
    Rating(#[from] RatingEngineError),
    #[error(transparent)]
    Store(#[from] AppStoreError),
    #[error("CostFact request evidence read failed")]
    Database,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReportedCostDetailsView {
    pub json: String,
    pub original_size_bytes: i64,
    pub sha256: String,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReportedCostView {
    pub profile: ReportedCostProfile,
    pub state: ReportedCostState,
    pub currency_code: Option<&'static str>,
    pub amount_picos: Option<i64>,
    pub raw_scalar: Option<String>,
    pub json_path: Option<String>,
    pub details: Option<ReportedCostDetailsView>,
    pub error_code: Option<String>,
    pub observed_at: i64,
}

impl From<&ReportedCostEvidence> for ReportedCostView {
    fn from(evidence: &ReportedCostEvidence) -> Self {
        Self {
            profile: evidence.profile(),
            state: evidence.state(),
            currency_code: evidence.amount().map(|_| "USD"),
            amount_picos: evidence.amount().map(|value| value.amount_picos()),
            raw_scalar: evidence.raw_scalar().map(str::to_string),
            json_path: evidence.json_path().map(str::to_string),
            details: evidence.details().map(|details| ReportedCostDetailsView {
                json: details.json().to_string(),
                original_size_bytes: details.original_size_bytes(),
                sha256: details.sha256().as_hex(),
                truncated: details.truncated(),
            }),
            error_code: evidence.error_code().map(str::to_string),
            observed_at: evidence.observed_at(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostComparisonState {
    Comparable,
    DifferenceOnly,
    Incomparable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostComparisonReason {
    LocalZero,
    LocalNotRated,
    ReportedEvidenceMissing,
    ReportedAbsent,
    ReportedInvalid,
    CurrencyMismatch,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostComparison {
    pub state: CostComparisonState,
    pub difference_picos: Option<i64>,
    pub difference_ratio: Option<String>,
    pub reason: Option<CostComparisonReason>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostFactRevisionView {
    pub revision: i64,
    pub created_at: i64,
    pub fact: crate::cost::rating::CostFactDraft,
}

impl From<PersistedCostFact> for CostFactRevisionView {
    fn from(persisted: PersistedCostFact) -> Self {
        Self {
            revision: persisted.revision,
            created_at: persisted.created_at,
            fact: persisted.fact,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CostFactHistory {
    pub request_id: String,
    pub latest: Option<CostFactRevisionView>,
    pub history: Vec<CostFactRevisionView>,
    pub reported: Option<ReportedCostView>,
    pub comparison: CostComparison,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RerateCostFactResult {
    pub created: bool,
    #[serde(flatten)]
    pub history: CostFactHistory,
}

pub struct CostFactAdminService {
    mutation_runner: Arc<AdminMutationRunner>,
    cost_projection_refresher: Arc<dyn CostProjectionRefresher>,
}

impl CostFactAdminService {
    pub(crate) fn new(
        mutation_runner: Arc<AdminMutationRunner>,
        cost_projection_refresher: Arc<dyn CostProjectionRefresher>,
    ) -> Self {
        Self {
            mutation_runner,
            cost_projection_refresher,
        }
    }

    #[cfg(test)]
    pub(crate) fn mutation_runner(&self) -> &Arc<AdminMutationRunner> {
        &self.mutation_runner
    }

    pub async fn history(&self, request_id: &str) -> Result<CostFactHistory, CostFactAdminError> {
        let row = RequestRecordRepository::get_by_request_id(
            &self.mutation_runner.database(),
            request_id,
        )
        .await
        .map_err(|error| map_request_read_error(error, request_id))?;
        self.history_for_record(request_id, row.record_id()).await
    }

    pub async fn rerate(
        &self,
        request_id: &str,
        reason: String,
    ) -> Result<RerateCostFactResult, CostFactAdminError> {
        validate_reason(&reason)?;
        let database = self.mutation_runner.database();
        let (row, usage) =
            RequestRecordRepository::get_with_usage_fact_by_request_id(&database, request_id)
                .await
                .map_err(|error| map_request_read_error(error, request_id))?;
        let request_record_id = row.record_id();
        let history = CostFactRepository::load_history(&database, request_record_id).await?;
        let initial = history
            .last()
            .filter(|fact| fact.revision == 1 && fact.fact.trigger() == RatingTrigger::Initial)
            .ok_or(CostFactAdminError::InitialCostFactMissing)?;

        if initial.fact.status() == RatingStatus::NotBillable {
            return Ok(RerateCostFactResult {
                created: false,
                history: self
                    .history_from_loaded(request_id, request_record_id, history)
                    .await?,
            });
        }

        let usage = usage.ok_or(CostFactAdminError::UsageFactMissing)?;
        let initial_context = initial
            .fact
            .context()
            .ok_or(CostFactAdminError::InitialContextMissing)?;
        let model = self
            .mutation_runner
            .catalog()
            .get_model_by_id(initial_context.model_id())
            .await?
            .ok_or(CostFactAdminError::ModelUnavailable)?;
        if model.provider_id != initial_context.provider_id() {
            return Err(CostFactAdminError::TargetMismatch);
        }
        let resolution = resolve_dispatch_rating_context(
            &self.mutation_runner.catalog(),
            RatingDispatchTarget {
                provider_id: initial_context.provider_id(),
                model_id: initial_context.model_id(),
                model_kind: model.model_kind,
                upstream_source_id: initial_context.upstream_source_id(),
                rate_card_binding: model.rate_card_binding,
            },
            initial_context.pricing_at(),
        )
        .await;
        let context = resolution
            .snapshot
            .ok_or(CostFactAdminError::ContextResolutionFailed)?;
        let fact = rate_cost_fact(RatingEngineInput {
            trigger: RatingTrigger::ManualRerate,
            reason: Some(reason),
            request_outcome: request_outcome(row.status(), row.upstream_outcome()),
            usage: &usage,
            context: Some(&context),
        })?;
        let AppendCostFactResult { aggregate, created } =
            CostFactRepository::append_manual(&database, request_record_id, &fact).await?;
        if created
            && self
                .cost_projection_refresher
                .refresh_cost_projection(request_record_id)
                .await
                .is_err()
        {
            crate::warn_event!(
                "cost_analysis.rerate_projection_refresh_degraded",
                request_record_id = request_record_id,
                source_cost_fact_revision = aggregate.revision,
                outcome = "failed",
                error_category = "projection_refresh_failed",
            );
        }
        let history = CostFactRepository::load_history(&database, request_record_id).await?;
        Ok(RerateCostFactResult {
            created,
            history: self
                .history_from_loaded(request_id, request_record_id, history)
                .await?,
        })
    }

    async fn history_for_record(
        &self,
        request_id: &str,
        request_record_id: i64,
    ) -> Result<CostFactHistory, CostFactAdminError> {
        let history =
            CostFactRepository::load_history(&self.mutation_runner.database(), request_record_id)
                .await?;
        self.history_from_loaded(request_id, request_record_id, history)
            .await
    }

    async fn history_from_loaded(
        &self,
        request_id: &str,
        request_record_id: i64,
        history: Vec<PersistedCostFact>,
    ) -> Result<CostFactHistory, CostFactAdminError> {
        let reported = ReportedCostEvidenceRepository::load(
            &self.mutation_runner.database(),
            request_record_id,
        )
        .await?
        .map(|persisted| ReportedCostView::from(&persisted.evidence));
        let history = history
            .into_iter()
            .map(CostFactRevisionView::from)
            .collect::<Vec<_>>();
        let latest = history.first().cloned();
        let comparison = compare_costs(latest.as_ref(), reported.as_ref());
        Ok(CostFactHistory {
            request_id: request_id.to_string(),
            latest,
            history,
            reported,
            comparison,
        })
    }
}

fn validate_reason(reason: &str) -> Result<(), CostFactAdminError> {
    if reason.trim().is_empty()
        || reason.chars().count() > MAX_RERATE_REASON_CHARS
        || reason.chars().any(char::is_control)
    {
        return Err(CostFactAdminError::InvalidReason);
    }
    Ok(())
}

fn map_request_read_error(error: BaseError, request_id: &str) -> CostFactAdminError {
    match error {
        BaseError::NotFound(_) => CostFactAdminError::RequestNotFound {
            request_id: request_id.to_string(),
        },
        BaseError::ParamInvalid(_)
        | BaseError::DatabaseFatal(_)
        | BaseError::DatabaseDup(_)
        | BaseError::ApiKeySecretUnavailable
        | BaseError::ProviderApiKeySecretUnavailable
        | BaseError::ProviderRuntimeRefreshFailed
        | BaseError::Unauthorized(_)
        | BaseError::StoreError(_)
        | BaseError::InternalServerError(_) => CostFactAdminError::Database,
    }
}

fn request_outcome(
    status: RequestRecordStatus,
    upstream_outcome: UpstreamOutcome,
) -> RatingRequestOutcome {
    match status {
        RequestRecordStatus::Success => RatingRequestOutcome::Succeeded,
        RequestRecordStatus::Cancelled => RatingRequestOutcome::Cancelled,
        RequestRecordStatus::Error if upstream_outcome == UpstreamOutcome::Indeterminate => {
            RatingRequestOutcome::Indeterminate
        }
        RequestRecordStatus::Error => RatingRequestOutcome::Failed,
    }
}

fn compare_costs(
    latest: Option<&CostFactRevisionView>,
    reported: Option<&ReportedCostView>,
) -> CostComparison {
    let Some(local) = latest.and_then(|fact| fact.fact.calculated()) else {
        return incomparable(CostComparisonReason::LocalNotRated);
    };
    let Some(reported) = reported else {
        return incomparable(CostComparisonReason::ReportedEvidenceMissing);
    };
    let Some(reported_amount) = reported.amount_picos else {
        return incomparable(match reported.state {
            ReportedCostState::Absent => CostComparisonReason::ReportedAbsent,
            ReportedCostState::Invalid => CostComparisonReason::ReportedInvalid,
            ReportedCostState::Reported => CostComparisonReason::ReportedEvidenceMissing,
        });
    };
    if local.currency.as_str() != reported.currency_code.unwrap_or("USD") {
        return incomparable(CostComparisonReason::CurrencyMismatch);
    }
    let difference = reported_amount - local.amount_picos;
    if local.amount_picos == 0 {
        return CostComparison {
            state: CostComparisonState::DifferenceOnly,
            difference_picos: Some(difference),
            difference_ratio: None,
            reason: Some(CostComparisonReason::LocalZero),
        };
    }
    CostComparison {
        state: CostComparisonState::Comparable,
        difference_picos: Some(difference),
        difference_ratio: Some(decimal_ratio(difference, local.amount_picos)),
        reason: None,
    }
}

fn incomparable(reason: CostComparisonReason) -> CostComparison {
    CostComparison {
        state: CostComparisonState::Incomparable,
        difference_picos: None,
        difference_ratio: None,
        reason: Some(reason),
    }
}

fn decimal_ratio(numerator: i64, denominator: i64) -> String {
    const SCALE: i128 = 1_000_000_000_000;
    let numerator = i128::from(numerator);
    let denominator = i128::from(denominator);
    let negative = numerator < 0;
    let absolute = numerator.abs();
    let scaled = (absolute * SCALE + denominator / 2) / denominator;
    let whole = scaled / SCALE;
    let remainder = scaled % SCALE;
    let sign = if negative && scaled != 0 { "-" } else { "" };
    if remainder == 0 {
        return format!("{sign}{whole}");
    }
    let fractional = format!("{remainder:012}");
    format!("{sign}{whole}.{}", fractional.trim_end_matches('0'))
}

impl From<CostFactValidationError> for CostFactAdminError {
    fn from(error: CostFactValidationError) -> Self {
        Self::Rating(RatingEngineError::InvalidCostFact(error))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::{
        cost::{
            rate_card::{
                ChargeTrigger, CurrencyCode, PriceBandCandidate, PriceItemCandidate,
                RateCardConfigCandidate,
            },
            rating::{
                OPENROUTER_REPORTED_COST_JSON_PATH, RateCardBindingSnapshot,
                RateCardVersionSnapshot, RatingContextSnapshot, RatingContextState,
                ReportedUsdAmount,
            },
        },
        database::{
            TestDatabase,
            cost_analysis::CostAnalysisRepository,
            cost_fact::CostFactRepository,
            reported_cost_evidence::ReportedCostEvidenceRepository,
            request_record::{RequestRecordRepository, success_record_fixture},
            runtime::DatabaseWorkload,
            usage_fact::UsageFactRepository,
        },
        schema::enum_def::ModelKind,
        service::app_state::{AppState, create_test_app_state},
        usage::{
            UsageDetail, UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter,
            UsageObservation, UsageProducerProfile,
        },
    };

    const REQUEST_ID: &str = "00000000-0000-0000-0000-000000000029";
    const PROVIDER_ID: i64 = 201;
    const MODEL_ID: i64 = 301;
    const SOURCE_ID: i64 = 401;
    const CURRENT_CARD_ID: i64 = 62_001;
    const NEXT_CARD_ID: i64 = 62_002;

    struct ScriptedCostProjectionRefresher {
        calls: AtomicUsize,
        fail: bool,
    }

    #[async_trait::async_trait]
    impl CostProjectionRefresher for ScriptedCostProjectionRefresher {
        async fn refresh_cost_projection(
            &self,
            _request_record_id: i64,
        ) -> Result<(), CostProjectionRefreshError> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            if self.fail {
                Err(CostProjectionRefreshError)
            } else {
                Ok(())
            }
        }
    }

    fn usage() -> UsageFact {
        let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
        for (meter, quantity, source) in [
            (
                UsageMeter::TokenUncachedInput,
                7,
                UsageEvidenceSource::DerivedExact,
            ),
            (
                UsageMeter::TokenCacheRead,
                3,
                UsageEvidenceSource::ProviderReported,
            ),
            (
                UsageMeter::TokenOutput,
                5,
                UsageEvidenceSource::ProviderReported,
            ),
            (
                UsageMeter::ImageInputCount,
                0,
                UsageEvidenceSource::DerivedExact,
            ),
            (
                UsageMeter::ImageOutputCount,
                0,
                UsageEvidenceSource::DerivedExact,
            ),
        ] {
            observation.observe_meter(meter, quantity, source).unwrap();
        }
        observation
            .observe_detail(
                UsageDetail::ReasoningOutputTokens,
                2,
                UsageEvidenceSource::ProviderReported,
            )
            .unwrap();
        UsageFact::freeze(observation, UsageFinality::Final)
            .unwrap()
            .fact
    }

    fn config(output_amount_picos: i64) -> RateCardConfigCandidate {
        RateCardConfigCandidate {
            effective_from: Some(100),
            base: Some(PriceBandCandidate {
                min_total_input_tokens: 0,
                items: vec![
                    PriceItemCandidate {
                        meter: UsageMeter::TokenUncachedInput,
                        amount_picos: 0,
                        pricing_quantity: 1,
                        charge_trigger: None,
                    },
                    PriceItemCandidate {
                        meter: UsageMeter::TokenCacheRead,
                        amount_picos: 0,
                        pricing_quantity: 1,
                        charge_trigger: None,
                    },
                    PriceItemCandidate {
                        meter: UsageMeter::TokenOutput,
                        amount_picos: output_amount_picos,
                        pricing_quantity: 1,
                        charge_trigger: None,
                    },
                    PriceItemCandidate {
                        meter: UsageMeter::RequestCount,
                        amount_picos: 0,
                        pricing_quantity: 1,
                        charge_trigger: Some(ChargeTrigger::UpstreamSuccess),
                    },
                    PriceItemCandidate {
                        meter: UsageMeter::ImageInputCount,
                        amount_picos: 0,
                        pricing_quantity: 1,
                        charge_trigger: None,
                    },
                    PriceItemCandidate {
                        meter: UsageMeter::ImageOutputCount,
                        amount_picos: 0,
                        pricing_quantity: 1,
                        charge_trigger: None,
                    },
                ],
            }),
            tiers: Vec::new(),
            tou_windows: Vec::new(),
        }
    }

    fn initial_context() -> RatingContextSnapshot {
        RatingContextSnapshot::try_new(
            200,
            PROVIDER_ID,
            MODEL_ID,
            SOURCE_ID,
            Some(RateCardBindingSnapshot::try_new(MODEL_ID, 0, 60_001).unwrap()),
            Some(
                RateCardVersionSnapshot::try_new(
                    60_001,
                    60_101,
                    1,
                    1,
                    ModelKind::Chat,
                    CurrencyCode::parse("USD").unwrap(),
                    100,
                    config(10),
                )
                .unwrap(),
            ),
            None,
            RatingContextState::Resolved,
        )
        .unwrap()
    }

    fn initial_rated_fact(usage: &UsageFact) -> crate::cost::rating::CostFactDraft {
        rate_cost_fact(RatingEngineInput {
            trigger: RatingTrigger::Initial,
            reason: None,
            request_outcome: RatingRequestOutcome::Succeeded,
            usage,
            context: Some(&initial_context()),
        })
        .unwrap()
    }

    async fn fixture(name: &str, current_output_amount: i64) -> (TestDatabase, Arc<AppState>) {
        let database = TestDatabase::new_sqlite_default(name).await;
        let row = RequestRecordRepository::insert_record_without_receipt_for_test(
            &database,
            &success_record_fixture(REQUEST_ID, 100),
        )
        .await
        .unwrap();
        let record_id = row.record_id();
        database
            .execute_sqlite_batch(format!(
                "INSERT INTO provider (
                    id, provider_key, name, provider_api_key_mode,
                    is_enabled, created_at, updated_at
                 ) VALUES ({PROVIDER_ID}, 'cost-provider', 'Cost Provider', 'QUEUE', 1, 1, 1);
                 INSERT INTO model (
                    id, provider_id, model_name, real_model_name, model_kind,
                    source_selection_mode, is_enabled, created_at, updated_at
                 ) VALUES (
                    {MODEL_ID}, {PROVIDER_ID}, 'cost-model', NULL, 'CHAT',
                    'INHERIT_ALL', 1, 1, 1
                 );
                 INSERT INTO rate_card (
                    id, name, name_key, description, model_kind, currency_code,
                    state, revision, created_at, updated_at
                 ) VALUES
                    ({CURRENT_CARD_ID}, 'Current card', 'current card', NULL, 'CHAT', 'USD', 'ACTIVE', 0, 1, 1),
                    ({NEXT_CARD_ID}, 'Next card', 'next card', NULL, 'CHAT', 'USD', 'ACTIVE', 0, 1, 1);
                 INSERT INTO rate_card_version (
                    id, rate_card_id, version_number, state, revision, effective_from,
                    created_at, updated_at
                 ) VALUES
                    (62101, {CURRENT_CARD_ID}, 1, 'PUBLISHED', 1, 100, 1, 1),
                    (62102, {NEXT_CARD_ID}, 1, 'PUBLISHED', 1, 100, 1, 1);
                 INSERT INTO rate_card_price_band (
                    id, version_id, min_total_input_tokens, created_at, updated_at
                 ) VALUES (62201, 62101, 0, 1, 1), (62202, 62102, 0, 1, 1);
                 INSERT INTO rate_card_price_item (
                    id, price_band_id, meter, amount_picos, pricing_quantity,
                    charge_trigger, created_at, updated_at
                 ) VALUES
                    (62301, 62201, 'token.uncached_input', 0, 1, NULL, 1, 1),
                    (62302, 62201, 'token.cache_read', 0, 1, NULL, 1, 1),
                    (62303, 62201, 'token.output', {current_output_amount}, 1, NULL, 1, 1),
                    (62304, 62201, 'request.count', 0, 1, 'UPSTREAM_SUCCESS', 1, 1),
                    (62305, 62201, 'image.input_count', 0, 1, NULL, 1, 1),
                    (62306, 62201, 'image.output_count', 0, 1, NULL, 1, 1),
                    (62401, 62202, 'token.uncached_input', 0, 1, NULL, 1, 1),
                    (62402, 62202, 'token.cache_read', 0, 1, NULL, 1, 1),
                    (62403, 62202, 'token.output', 30, 1, NULL, 1, 1),
                    (62404, 62202, 'request.count', 0, 1, 'UPSTREAM_SUCCESS', 1, 1),
                    (62405, 62202, 'image.input_count', 0, 1, NULL, 1, 1),
                    (62406, 62202, 'image.output_count', 0, 1, NULL, 1, 1);
                 INSERT INTO model_rate_card_binding (
                    model_id, rate_card_id, revision, created_at, updated_at
                 ) VALUES ({MODEL_ID}, {CURRENT_CARD_ID}, 0, 1, 1);"
            ))
            .await
            .unwrap();

        let usage = usage();
        UsageFactRepository::insert(&database, record_id, &usage)
            .await
            .unwrap();
        let initial = initial_rated_fact(&usage);
        assert_eq!(initial.status(), RatingStatus::Rated);
        assert_eq!(initial.calculated().unwrap().amount_picos, 50);
        CostFactRepository::append_initial(&database, record_id, &initial)
            .await
            .unwrap();
        let reported = ReportedCostEvidence::try_new(
            ReportedCostProfile::OpenrouterUsageCostUsd,
            ReportedCostState::Reported,
            Some(ReportedUsdAmount::from_picos(100).unwrap()),
            Some(
                ReportedUsdAmount::from_picos(100)
                    .unwrap()
                    .as_decimal_string(),
            ),
            Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
            None,
            None,
            210,
        )
        .unwrap();
        ReportedCostEvidenceRepository::insert_once(&database, record_id, &reported)
            .await
            .unwrap();
        let app_state = create_test_app_state(database.clone()).await;
        (database, app_state)
    }

    #[test]
    fn comparison_ratio_is_signed_checked_integer_math_and_zero_is_typed() {
        assert_eq!(decimal_ratio(25, 100), "0.25");
        assert_eq!(decimal_ratio(-50, 100), "-0.5");
        assert_eq!(decimal_ratio(1, 3), "0.333333333333");
        assert_eq!(decimal_ratio(i64::MAX, 1), i64::MAX.to_string());

        let local = CostFactRevisionView {
            revision: 1,
            created_at: 3,
            fact: initial_rated_fact(&usage()),
        };
        assert_eq!(
            compare_costs(Some(&local), None).reason,
            Some(CostComparisonReason::ReportedEvidenceMissing)
        );
        for (state, reason) in [
            (
                ReportedCostState::Absent,
                CostComparisonReason::ReportedAbsent,
            ),
            (
                ReportedCostState::Invalid,
                CostComparisonReason::ReportedInvalid,
            ),
        ] {
            let reported = ReportedCostView {
                profile: ReportedCostProfile::OpenrouterUsageCostUsd,
                state,
                currency_code: None,
                amount_picos: None,
                raw_scalar: None,
                json_path: Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
                details: None,
                error_code: (state == ReportedCostState::Invalid)
                    .then(|| "INVALID_AMOUNT".to_string()),
                observed_at: 4,
            };
            assert_eq!(
                compare_costs(Some(&local), Some(&reported)).reason,
                Some(reason)
            );
        }
        let other_currency = ReportedCostView {
            profile: ReportedCostProfile::OpenrouterUsageCostUsd,
            state: ReportedCostState::Reported,
            currency_code: Some("CNY"),
            amount_picos: Some(100),
            raw_scalar: Some("0.0000000001".to_string()),
            json_path: Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
            details: None,
            error_code: None,
            observed_at: 4,
        };
        assert_eq!(
            compare_costs(Some(&local), Some(&other_currency)).reason,
            Some(CostComparisonReason::CurrencyMismatch)
        );
    }

    #[tokio::test]
    async fn rerate_preserves_pricing_time_uses_current_binding_and_is_sequentially_idempotent() {
        let (database, app_state) = fixture("cost-fact-admin-rerate.sqlite", 20).await;
        let initial = app_state.admin.cost_fact.history(REQUEST_ID).await.unwrap();
        assert_eq!(initial.history.len(), 1);
        assert_eq!(initial.latest.as_ref().unwrap().revision, 1);
        assert_eq!(initial.reported.as_ref().unwrap().amount_picos, Some(100));
        assert_eq!(initial.comparison.difference_picos, Some(50));
        assert_eq!(initial.comparison.difference_ratio.as_deref(), Some("1"));

        let first = app_state
            .admin
            .cost_fact
            .rerate(REQUEST_ID, "current binding review".to_string())
            .await
            .unwrap();
        assert!(first.created);
        assert_eq!(first.history.history.len(), 2);
        let latest = first.history.latest.as_ref().unwrap();
        assert_eq!(latest.revision, 2);
        assert_eq!(latest.fact.trigger(), RatingTrigger::ManualRerate);
        assert_eq!(latest.fact.reason(), Some("current binding review"));
        assert_eq!(latest.fact.context().unwrap().pricing_at(), 200);
        assert_eq!(
            latest
                .fact
                .context()
                .unwrap()
                .binding()
                .unwrap()
                .rate_card_id(),
            CURRENT_CARD_ID
        );
        assert_eq!(latest.fact.calculated().unwrap().amount_picos, 100);
        assert_eq!(first.history.comparison.difference_picos, Some(0));
        assert_eq!(
            first.history.comparison.difference_ratio.as_deref(),
            Some("0")
        );
        let request_record_id = RequestRecordRepository::get_by_request_id(&database, REQUEST_ID)
            .await
            .unwrap()
            .record_id();
        assert_eq!(
            CostAnalysisRepository::load_projection(
                &database,
                request_record_id,
                DatabaseWorkload::Foreground,
            )
            .await
            .unwrap()
            .unwrap()
            .parent
            .source_cost_fact_revision,
            2
        );

        let second = app_state
            .admin
            .cost_fact
            .rerate(REQUEST_ID, "a different reason is not input".to_string())
            .await
            .unwrap();
        assert!(!second.created);
        assert_eq!(second.history.history.len(), 2);
        assert_eq!(second.history.latest.as_ref().unwrap().revision, 2);
        assert_eq!(
            second.history.latest.as_ref().unwrap().fact.reason(),
            Some("current binding review")
        );
        assert_eq!(
            CostAnalysisRepository::load_projection(
                &database,
                request_record_id,
                DatabaseWorkload::Foreground,
            )
            .await
            .unwrap()
            .unwrap()
            .parent
            .source_cost_fact_revision,
            2,
            "created=false must not force another refresh"
        );

        database
            .execute_sqlite_batch(format!(
                "UPDATE model_rate_card_binding SET rate_card_id={NEXT_CARD_ID}, revision=1, updated_at=2
                 WHERE model_id={MODEL_ID};"
            ))
            .await
            .unwrap();
        app_state
            .catalog
            .invalidate_model(MODEL_ID, None)
            .await
            .unwrap();
        let changed = app_state
            .admin
            .cost_fact
            .rerate(REQUEST_ID, "binding changed".to_string())
            .await
            .unwrap();
        assert!(changed.created);
        assert_eq!(changed.history.history.len(), 3);
        let latest = changed.history.latest.as_ref().unwrap();
        assert_eq!(latest.revision, 3);
        assert_eq!(latest.fact.context().unwrap().pricing_at(), 200);
        assert_eq!(
            latest
                .fact
                .context()
                .unwrap()
                .binding()
                .unwrap()
                .rate_card_id(),
            NEXT_CARD_ID
        );
        assert_eq!(latest.fact.calculated().unwrap().amount_picos, 150);
        assert_eq!(changed.history.comparison.difference_picos, Some(-50));
        assert_eq!(
            changed.history.comparison.difference_ratio.as_deref(),
            Some("-0.333333333333")
        );
        assert_eq!(
            changed.history.history[2], initial.history[0],
            "revision 1 aggregate must remain byte-for-byte unchanged"
        );
        assert_eq!(
            changed.history.history[2]
                .fact
                .calculated()
                .unwrap()
                .amount_picos,
            50,
            "revision 1 must remain byte-for-byte reconstructable"
        );
        assert_eq!(
            CostAnalysisRepository::load_projection(
                &database,
                request_record_id,
                DatabaseWorkload::Foreground,
            )
            .await
            .unwrap()
            .unwrap()
            .parent
            .source_cost_fact_revision,
            3
        );

        database
            .execute_sqlite_batch(format!(
                "UPDATE model SET deleted_at=3 WHERE id={MODEL_ID};"
            ))
            .await
            .unwrap();
        app_state
            .catalog
            .invalidate_model(MODEL_ID, None)
            .await
            .unwrap();
        let archived = app_state.admin.cost_fact.history(REQUEST_ID).await.unwrap();
        assert_eq!(archived.history, changed.history.history);
        assert!(matches!(
            app_state
                .admin
                .cost_fact
                .rerate(REQUEST_ID, "archived target".to_string())
                .await,
            Err(CostFactAdminError::ModelUnavailable)
        ));
    }

    #[tokio::test]
    async fn concurrent_same_fingerprint_appends_once_and_local_zero_keeps_difference() {
        let (_database, app_state) = fixture("cost-fact-admin-concurrent.sqlite", 0).await;
        let (left, right) = tokio::join!(
            app_state
                .admin
                .cost_fact
                .rerate(REQUEST_ID, "left".to_string()),
            app_state
                .admin
                .cost_fact
                .rerate(REQUEST_ID, "right".to_string()),
        );
        let left = left.unwrap();
        let right = right.unwrap();
        assert_ne!(left.created, right.created);
        assert_eq!(left.history.history.len(), 2);
        assert_eq!(right.history.history.len(), 2);
        for result in [&left, &right] {
            assert_eq!(result.history.latest.as_ref().unwrap().revision, 2);
            assert_eq!(
                result
                    .history
                    .latest
                    .as_ref()
                    .unwrap()
                    .fact
                    .calculated()
                    .unwrap()
                    .amount_picos,
                0
            );
            assert_eq!(
                result.history.comparison.state,
                CostComparisonState::DifferenceOnly
            );
            assert_eq!(result.history.comparison.difference_picos, Some(100));
            assert_eq!(result.history.comparison.difference_ratio, None);
            assert_eq!(
                result.history.comparison.reason,
                Some(CostComparisonReason::LocalZero)
            );
        }
    }

    #[tokio::test]
    async fn refresh_failure_does_not_change_created_history_and_duplicate_skips_refresh() {
        let (database, app_state) = fixture("cost-fact-admin-refresh-failure.sqlite", 20).await;
        let refresher = Arc::new(ScriptedCostProjectionRefresher {
            calls: AtomicUsize::new(0),
            fail: true,
        });
        let refresher_dependency: Arc<dyn CostProjectionRefresher> = refresher.clone();
        let service = CostFactAdminService::new(
            Arc::clone(app_state.admin.cost_fact.mutation_runner()),
            refresher_dependency,
        );
        let first = service
            .rerate(REQUEST_ID, "refresh failure".to_string())
            .await
            .expect("refresh failure must not fail rerate");
        assert!(first.created);
        assert_eq!(first.history.latest.as_ref().unwrap().revision, 2);
        assert_eq!(refresher.calls.load(Ordering::Acquire), 1);

        let second = service
            .rerate(REQUEST_ID, "different ignored reason".to_string())
            .await
            .expect("duplicate rerate should remain successful");
        assert!(!second.created);
        assert_eq!(second.history.latest.as_ref().unwrap().revision, 2);
        assert_eq!(refresher.calls.load(Ordering::Acquire), 1);
        let request_record_id = RequestRecordRepository::get_by_request_id(&database, REQUEST_ID)
            .await
            .unwrap()
            .record_id();
        assert!(
            CostAnalysisRepository::load_projection(
                &database,
                request_record_id,
                DatabaseWorkload::Foreground,
            )
            .await
            .unwrap()
            .is_none(),
            "failed refresh must preserve the old projection state"
        );
    }

    #[tokio::test]
    async fn empty_history_and_missing_evidence_are_typed_without_mutation() {
        let database = TestDatabase::new_sqlite_default("cost-fact-admin-missing.sqlite").await;
        RequestRecordRepository::insert_record_without_receipt_for_test(
            &database,
            &success_record_fixture(REQUEST_ID, 100),
        )
        .await
        .unwrap();
        let app_state = create_test_app_state(database.clone()).await;
        let history = app_state.admin.cost_fact.history(REQUEST_ID).await.unwrap();
        assert!(history.latest.is_none());
        assert!(history.history.is_empty());
        assert_eq!(
            history.comparison.reason,
            Some(CostComparisonReason::LocalNotRated)
        );
        assert!(matches!(
            app_state
                .admin
                .cost_fact
                .rerate(REQUEST_ID, "review".to_string())
                .await,
            Err(CostFactAdminError::InitialCostFactMissing)
        ));
        for reason in ["", "   ", "bad\nreason", &"x".repeat(501)] {
            assert!(matches!(
                app_state
                    .admin
                    .cost_fact
                    .rerate(REQUEST_ID, reason.to_string())
                    .await,
                Err(CostFactAdminError::InvalidReason)
            ));
        }
        assert!(matches!(
            app_state
                .admin
                .cost_fact
                .history("00000000-0000-0000-0000-000000000099")
                .await,
            Err(CostFactAdminError::RequestNotFound { .. })
        ));
    }

    #[tokio::test]
    async fn not_billable_rerate_returns_existing_fact_without_append() {
        let database =
            TestDatabase::new_sqlite_default("cost-fact-admin-not-billable.sqlite").await;
        let row = RequestRecordRepository::insert_record_without_receipt_for_test(
            &database,
            &success_record_fixture(REQUEST_ID, 100),
        )
        .await
        .unwrap();
        let observation = UsageObservation::dispatched(UsageProducerProfile::GeminiCountTokens);
        let count_tokens = UsageFact::freeze(observation, UsageFinality::Final)
            .unwrap()
            .fact;
        let initial = rate_cost_fact(RatingEngineInput {
            trigger: RatingTrigger::Initial,
            reason: None,
            request_outcome: RatingRequestOutcome::Succeeded,
            usage: &count_tokens,
            context: None,
        })
        .unwrap();
        assert_eq!(initial.status(), RatingStatus::NotBillable);
        CostFactRepository::append_initial(&database, row.record_id(), &initial)
            .await
            .unwrap();
        let app_state = create_test_app_state(database).await;

        let result = app_state
            .admin
            .cost_fact
            .rerate(REQUEST_ID, "operator review".to_string())
            .await
            .unwrap();
        assert!(!result.created);
        assert_eq!(result.history.history.len(), 1);
        assert_eq!(
            result.history.latest.unwrap().fact.status(),
            RatingStatus::NotBillable
        );
    }

    #[tokio::test]
    async fn missing_usage_fact_is_typed_and_does_not_append() {
        let database = TestDatabase::new_sqlite_default("cost-fact-admin-no-usage.sqlite").await;
        let row = RequestRecordRepository::insert_record_without_receipt_for_test(
            &database,
            &success_record_fixture(REQUEST_ID, 100),
        )
        .await
        .unwrap();
        CostFactRepository::append_initial(
            &database,
            row.record_id(),
            &initial_rated_fact(&usage()),
        )
        .await
        .unwrap();
        let app_state = create_test_app_state(database).await;

        assert!(matches!(
            app_state
                .admin
                .cost_fact
                .rerate(REQUEST_ID, "operator review".to_string())
                .await,
            Err(CostFactAdminError::UsageFactMissing)
        ));
        let history = app_state.admin.cost_fact.history(REQUEST_ID).await.unwrap();
        assert_eq!(history.history.len(), 1);
    }

    #[tokio::test]
    async fn current_missing_binding_appends_one_idempotent_unrated_revision() {
        let (database, app_state) = fixture("cost-fact-admin-unbound.sqlite", 20).await;
        database
            .execute_sqlite_batch(format!(
                "DELETE FROM model_rate_card_binding WHERE model_id={MODEL_ID};"
            ))
            .await
            .unwrap();
        app_state
            .catalog
            .invalidate_model(MODEL_ID, None)
            .await
            .unwrap();

        let first = app_state
            .admin
            .cost_fact
            .rerate(REQUEST_ID, "binding removed".to_string())
            .await
            .unwrap();
        assert!(first.created);
        assert_eq!(first.history.history.len(), 2);
        let latest = first.history.latest.as_ref().unwrap();
        assert_eq!(latest.fact.status(), RatingStatus::Unrated);
        assert_eq!(
            latest.fact.context().unwrap().state(),
            RatingContextState::MissingBinding
        );
        assert_eq!(
            latest.fact.issues()[0].code,
            crate::cost::rating::RatingIssueCode::MissingBinding
        );

        let second = app_state
            .admin
            .cost_fact
            .rerate(REQUEST_ID, "different reason".to_string())
            .await
            .unwrap();
        assert!(!second.created);
        assert_eq!(second.history.history.len(), 2);
    }
}
