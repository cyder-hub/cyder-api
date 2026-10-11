use std::collections::BTreeMap;

use cyder_domain::cost::accounting::{CostAttribution, RetainedAccountingPolicy};
use cyder_domain::statistics::{MoneyMetric, StatisticsFilters};
use cyder_domain::{
    credit::{AccountCurrency, CreditSettlementStatus},
    statistics::self_statistics::{SelfStatisticsWalletObservation, SelfStatisticsWalletTotals},
};
use diesel::{
    OptionalExtension, QueryableByName,
    sql_types::{BigInt, Binary, Bool, Nullable, Text},
};
use sha2::{Digest, Sha256};

use super::{
    DatabaseRuntime, DatabaseWorkload, FingerprintRow, PersistenceError, ReadScope,
    StatisticsIngestOutcome, StatisticsRepository, async_db_execute, read::ReadPlan,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatisticsMoneyKind {
    Valuation,
    WalletDebit,
}

impl StatisticsMoneyKind {
    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Valuation => "VALUATION",
            Self::WalletDebit => "WALLET_DEBIT",
        }
    }

    const fn marker(self, usd: bool) -> &'static str {
        match (self, usd) {
            (Self::Valuation, false) => "VALUATION_SOURCE",
            (Self::Valuation, true) => "VALUATION_USD",
            (Self::WalletDebit, false) => "WALLET_SOURCE",
            (Self::WalletDebit, true) => "WALLET_USD",
        }
    }
}

#[derive(QueryableByName)]
struct SourceHeader {
    #[diesel(sql_type = Binary)]
    fingerprint: Vec<u8>,
}

#[derive(QueryableByName)]
struct WalletHeader {
    #[diesel(sql_type = Binary)]
    cost_fingerprint: Vec<u8>,
    #[diesel(sql_type = BigInt)]
    settlement_schema_version: i64,
    #[diesel(sql_type = BigInt)]
    settlement_api_key_id: i64,
    #[diesel(sql_type = Text)]
    settlement_status: String,
    #[diesel(sql_type = Nullable<Text>)]
    account_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    settled_amount_picos: Option<i64>,
    #[diesel(sql_type = Bool)]
    unknown_exposure_added: bool,
    #[diesel(sql_type = Nullable<Text>)]
    failure_reason: Option<String>,
    #[diesel(sql_type = BigInt)]
    settlement_created_at: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    settlement_account_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    debit_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    debit_account_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    debit_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    debit_created_at: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    ledger_currency_code: Option<String>,
}

fn verified_personal_wallet(
    header: &WalletHeader,
    rows: &[SourceComponentRow],
) -> Result<SelfStatisticsWalletObservation, PersistenceError> {
    let status = match header.settlement_status.as_str() {
        "SETTLED" => CreditSettlementStatus::Settled,
        "PARTIALLY_SETTLED" => CreditSettlementStatus::PartiallySettled,
        "UNSETTLED" => CreditSettlementStatus::Unsettled,
        _ => {
            return Err(PersistenceError::DatabaseFatal(Some(
                "invalid personal wallet settlement status".into(),
            )));
        }
    };
    let currency = header
        .account_currency_code
        .as_deref()
        .unwrap_or("")
        .parse::<AccountCurrency>()
        .map_err(|_| {
            PersistenceError::DatabaseFatal(Some("invalid personal wallet currency".into()))
        })?;
    if header.settlement_api_key_id <= 0 {
        return Err(PersistenceError::DatabaseFatal(Some(
            "invalid personal wallet Key identity".into(),
        )));
    }
    let allocations = rows.iter().map(|row| row.amount_picos).collect::<Vec<_>>();
    SelfStatisticsWalletObservation::from_settlement(
        status,
        currency,
        header.settled_amount_picos,
        header.debit_amount_picos,
        &allocations,
    )
    .map_err(super::self_projection::integrity)
}

#[derive(QueryableByName)]
struct SourceComponentRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = Text)]
    billing_mode: String,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = Nullable<Text>)]
    currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    amount_picos: Option<i64>,
}

#[derive(QueryableByName)]
struct UsdComponentRow {
    #[diesel(sql_type = BigInt)]
    component_ordinal: i64,
    #[diesel(sql_type = BigInt)]
    provider_id: i64,
    #[diesel(sql_type = BigInt)]
    model_id: i64,
    #[diesel(sql_type = Text)]
    billing_mode: String,
    #[diesel(sql_type = Nullable<Text>)]
    source_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    source_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    usd_amount_picos: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsMoneyRollup {
    pub bucket_start_ms: i64,
    pub scope_type: String,
    pub scope_id: i64,
    pub api_key_id: i64,
    pub protocol: String,
    pub operation: String,
    pub policy: String,
    pub amount_kind: String,
    pub source_currency_code: String,
    pub source_known_picos: i64,
    pub usd_known_picos: i64,
    pub source_known_count: i64,
    pub usd_known_count: i64,
    pub unknown_amount_count: i64,
    pub missing_fx_count: i64,
    pub unclassified_count: i64,
    pub pending_projection_count: i64,
}

impl StatisticsMoneyRollup {
    pub(super) fn wallet_totals(&self) -> Result<StatisticsMoneyTotals, PersistenceError> {
        if self.amount_kind != "WALLET_DEBIT" {
            return Err(PersistenceError::DatabaseFatal(Some(
                "non-wallet money rollup".into(),
            )));
        }
        rollup_total(
            &self.policy,
            MoneyDelta {
                source_known_picos: self.source_known_picos,
                usd_known_picos: self.usd_known_picos,
                source_known_count: self.source_known_count,
                usd_known_count: self.usd_known_count,
                unknown_amount_count: self.unknown_amount_count,
                missing_fx_count: self.missing_fx_count,
                unclassified_count: self.unclassified_count,
                pending_projection_count: self.pending_projection_count,
            },
            MoneyMetric::WalletDebit,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StatisticsMoneyTotals {
    pub source_known_picos: i128,
    pub usd_known_picos: i128,
    pub source_known_count: u64,
    pub usd_known_count: u64,
    pub unknown_amount_count: u64,
    pub missing_fx_count: u64,
    pub unclassified_count: u64,
    pub pending_projection_count: u64,
}

impl StatisticsMoneyTotals {
    pub fn add(&mut self, other: Self) -> Result<(), PersistenceError> {
        let mut next = *self;
        for (target, value) in [
            (&mut next.source_known_picos, other.source_known_picos),
            (&mut next.usd_known_picos, other.usd_known_picos),
        ] {
            *target = target.checked_add(value).ok_or_else(|| {
                PersistenceError::InternalServerError(Some(
                    "statistics money total overflow".into(),
                ))
            })?;
        }
        for (target, value) in [
            (&mut next.source_known_count, other.source_known_count),
            (&mut next.usd_known_count, other.usd_known_count),
            (&mut next.unknown_amount_count, other.unknown_amount_count),
            (&mut next.missing_fx_count, other.missing_fx_count),
            (&mut next.unclassified_count, other.unclassified_count),
            (
                &mut next.pending_projection_count,
                other.pending_projection_count,
            ),
        ] {
            *target = target.checked_add(value).ok_or_else(|| {
                PersistenceError::InternalServerError(Some(
                    "statistics money count overflow".into(),
                ))
            })?;
        }
        *self = next;
        Ok(())
    }
}

#[derive(QueryableByName)]
pub(super) struct PartialMoneyRow {
    #[diesel(sql_type = Text)]
    billing_mode: String,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = Nullable<Text>)]
    currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    source_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    usd_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    usd_fact_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    usd_component_ordinal: Option<i64>,
}

#[derive(QueryableByName)]
pub(super) struct MoneyTrendEdgeRow {
    #[diesel(sql_type = BigInt)]
    bucket_index: i64,
    #[diesel(sql_type = Text)]
    billing_mode: String,
    #[diesel(sql_type = Text)]
    status: String,
    #[diesel(sql_type = Nullable<Text>)]
    currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    source_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    usd_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    usd_fact_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    usd_component_ordinal: Option<i64>,
}

fn count(value: i64) -> Result<u64, PersistenceError> {
    u64::try_from(value).map_err(|_| {
        PersistenceError::DatabaseFatal(Some("negative statistics money count".into()))
    })
}

fn rollup_total(
    policy_name: &str,
    row: MoneyDelta,
    metric: MoneyMetric,
) -> Result<StatisticsMoneyTotals, PersistenceError> {
    let policy = RetainedAccountingPolicy::from_storage(policy_name).map_err(|_| {
        PersistenceError::DatabaseFatal(Some("invalid statistics money policy".into()))
    })?;
    if metric == MoneyMetric::Cost {
        return match policy.cost_attribution() {
            CostAttribution::Included => Ok(StatisticsMoneyTotals {
                source_known_picos: i128::from(row.source_known_picos),
                usd_known_picos: i128::from(row.usd_known_picos),
                source_known_count: count(row.source_known_count)?,
                usd_known_count: count(row.usd_known_count)?,
                unknown_amount_count: count(row.unknown_amount_count)?,
                missing_fx_count: count(row.missing_fx_count)?,
                unclassified_count: 0,
                pending_projection_count: count(row.pending_projection_count)?,
            }),
            CostAttribution::Unclassified => Ok(StatisticsMoneyTotals {
                unclassified_count: count(row.unclassified_count)?,
                ..Default::default()
            }),
            CostAttribution::Excluded => Ok(StatisticsMoneyTotals::default()),
        };
    }
    Ok(StatisticsMoneyTotals {
        source_known_picos: i128::from(row.source_known_picos),
        usd_known_picos: i128::from(row.usd_known_picos),
        source_known_count: count(row.source_known_count)?,
        usd_known_count: count(row.usd_known_count)?,
        unknown_amount_count: count(row.unknown_amount_count)?,
        missing_fx_count: count(row.missing_fx_count)?,
        unclassified_count: count(row.unclassified_count)?,
        pending_projection_count: count(row.pending_projection_count)?,
    })
}

fn partial_total(
    row: PartialMoneyRow,
    metric: MoneyMetric,
) -> Result<(String, StatisticsMoneyTotals), PersistenceError> {
    let currency = row.currency_code.unwrap_or_default();
    let policy = RetainedAccountingPolicy::from_storage(&row.billing_mode).map_err(|_| {
        PersistenceError::DatabaseFatal(Some("invalid statistics money policy".into()))
    })?;
    if metric == MoneyMetric::Cost {
        match policy.cost_attribution() {
            CostAttribution::Unclassified => {
                return Ok((
                    currency,
                    StatisticsMoneyTotals {
                        unclassified_count: 1,
                        ..Default::default()
                    },
                ));
            }
            CostAttribution::Excluded => return Ok((currency, StatisticsMoneyTotals::default())),
            CostAttribution::Included => {}
        }
    }
    if row.usd_fact_id.is_some() && row.usd_component_ordinal.is_none() {
        return Err(PersistenceError::DatabaseFatal(Some(
            "statistics USD fact lacks matching component".into(),
        )));
    }
    let source_amount =
        if policy.legacy_valuation_is_unrated() && metric != MoneyMetric::WalletDebit {
            None
        } else {
            row.source_amount_picos
        };
    let mut total = StatisticsMoneyTotals::default();
    if let Some(value) = source_amount {
        total.source_known_picos = i128::from(value);
        total.source_known_count = 1;
    } else {
        total.unknown_amount_count = 1;
    }
    if metric != MoneyMetric::WalletDebit
        && row.status == "PARTIALLY_RATED"
        && source_amount.is_some()
    {
        total.unknown_amount_count = 1;
    }
    if policy.cost_attribution() == CostAttribution::Unclassified
        && metric == MoneyMetric::Valuation
    {
        total.unclassified_count = 1;
    }
    if row.usd_fact_id.is_none() {
        total.pending_projection_count = 1;
    } else if let Some(value) = row.usd_amount_picos.filter(|_| source_amount.is_some()) {
        total.usd_known_picos = i128::from(value);
        total.usd_known_count = 1;
    } else if source_amount.is_some() {
        total.missing_fx_count = 1;
    }
    Ok((currency, total))
}

pub(super) fn partial_money_totals(
    rows: Vec<PartialMoneyRow>,
    metric: MoneyMetric,
    kind: StatisticsMoneyKind,
) -> Result<BTreeMap<String, StatisticsMoneyTotals>, PersistenceError> {
    let mut totals = BTreeMap::<String, StatisticsMoneyTotals>::new();
    for row in rows {
        if kind == StatisticsMoneyKind::WalletDebit
            && !RetainedAccountingPolicy::from_storage(&row.billing_mode)
                .map_err(|_| {
                    PersistenceError::DatabaseFatal(Some("invalid statistics money policy".into()))
                })?
                .requires_wallet()
        {
            return Err(PersistenceError::DatabaseFatal(Some(
                "wallet debit has non-wallet component".into(),
            )));
        }
        let (currency, total) = partial_total(row, metric)?;
        totals.entry(currency).or_default().add(total)?;
    }
    Ok(totals)
}

pub(super) fn money_trend_edge_totals(
    rows: Vec<MoneyTrendEdgeRow>,
    metric: MoneyMetric,
    kind: StatisticsMoneyKind,
) -> Result<BTreeMap<i64, BTreeMap<String, StatisticsMoneyTotals>>, PersistenceError> {
    let mut grouped = BTreeMap::<i64, Vec<PartialMoneyRow>>::new();
    for row in rows {
        grouped
            .entry(row.bucket_index)
            .or_default()
            .push(PartialMoneyRow {
                billing_mode: row.billing_mode,
                status: row.status,
                currency_code: row.currency_code,
                source_amount_picos: row.source_amount_picos,
                usd_amount_picos: row.usd_amount_picos,
                usd_fact_id: row.usd_fact_id,
                usd_component_ordinal: row.usd_component_ordinal,
            });
    }
    grouped
        .into_iter()
        .map(|(index, rows)| Ok((index, partial_money_totals(rows, metric, kind)?)))
        .collect()
}

#[derive(QueryableByName)]
struct MoneyRollupRow {
    #[diesel(sql_type = BigInt)]
    bucket_start_ms: i64,
    #[diesel(sql_type = Text)]
    scope_type: String,
    #[diesel(sql_type = BigInt)]
    scope_id: i64,
    #[diesel(sql_type = BigInt)]
    api_key_id: i64,
    #[diesel(sql_type = Text)]
    protocol: String,
    #[diesel(sql_type = Text)]
    operation: String,
    #[diesel(sql_type = Text)]
    policy: String,
    #[diesel(sql_type = Text)]
    amount_kind: String,
    #[diesel(sql_type = Text)]
    source_currency_code: String,
    #[diesel(sql_type = BigInt)]
    source_known_picos: i64,
    #[diesel(sql_type = BigInt)]
    usd_known_picos: i64,
    #[diesel(sql_type = BigInt)]
    source_known_count: i64,
    #[diesel(sql_type = BigInt)]
    usd_known_count: i64,
    #[diesel(sql_type = BigInt)]
    unknown_amount_count: i64,
    #[diesel(sql_type = BigInt)]
    missing_fx_count: i64,
    #[diesel(sql_type = BigInt)]
    unclassified_count: i64,
    #[diesel(sql_type = BigInt)]
    pending_projection_count: i64,
}

#[derive(QueryableByName)]
pub(super) struct MoneySumRow {
    #[diesel(sql_type = Text)]
    policy: String,
    #[diesel(sql_type = Text)]
    source_currency_code: String,
    #[diesel(sql_type = BigInt)]
    source_known_picos: i64,
    #[diesel(sql_type = BigInt)]
    usd_known_picos: i64,
    #[diesel(sql_type = BigInt)]
    source_known_count: i64,
    #[diesel(sql_type = BigInt)]
    usd_known_count: i64,
    #[diesel(sql_type = BigInt)]
    unknown_amount_count: i64,
    #[diesel(sql_type = BigInt)]
    missing_fx_count: i64,
    #[diesel(sql_type = BigInt)]
    unclassified_count: i64,
    #[diesel(sql_type = BigInt)]
    pending_projection_count: i64,
}

#[derive(QueryableByName)]
pub(super) struct MoneyTrendRow {
    #[diesel(sql_type = BigInt)]
    bucket_index: i64,
    #[diesel(sql_type = Text)]
    policy: String,
    #[diesel(sql_type = Text)]
    source_currency_code: String,
    #[diesel(sql_type = BigInt)]
    source_known_picos: i64,
    #[diesel(sql_type = BigInt)]
    usd_known_picos: i64,
    #[diesel(sql_type = BigInt)]
    source_known_count: i64,
    #[diesel(sql_type = BigInt)]
    usd_known_count: i64,
    #[diesel(sql_type = BigInt)]
    unknown_amount_count: i64,
    #[diesel(sql_type = BigInt)]
    missing_fx_count: i64,
    #[diesel(sql_type = BigInt)]
    unclassified_count: i64,
    #[diesel(sql_type = BigInt)]
    pending_projection_count: i64,
}

impl MoneySumRow {
    fn delta(&self) -> MoneyDelta {
        MoneyDelta {
            source_known_picos: self.source_known_picos,
            usd_known_picos: self.usd_known_picos,
            source_known_count: self.source_known_count,
            usd_known_count: self.usd_known_count,
            unknown_amount_count: self.unknown_amount_count,
            missing_fx_count: self.missing_fx_count,
            unclassified_count: self.unclassified_count,
            pending_projection_count: self.pending_projection_count,
        }
    }
}

pub(super) fn money_totals_from_sum_rows(
    rows: Vec<MoneySumRow>,
    metric: MoneyMetric,
) -> Result<BTreeMap<String, StatisticsMoneyTotals>, PersistenceError> {
    let mut totals = BTreeMap::<String, StatisticsMoneyTotals>::new();
    for row in rows {
        totals
            .entry(row.source_currency_code.clone())
            .or_default()
            .add(rollup_total(&row.policy, row.delta(), metric)?)?;
    }
    Ok(totals)
}

pub(super) fn money_trend_row_total(
    row: MoneyTrendRow,
    metric: MoneyMetric,
) -> Result<(i64, String, StatisticsMoneyTotals), PersistenceError> {
    let index = row.bucket_index;
    let currency = row.source_currency_code.clone();
    let total = rollup_total(
        &row.policy,
        MoneyDelta {
            source_known_picos: row.source_known_picos,
            usd_known_picos: row.usd_known_picos,
            source_known_count: row.source_known_count,
            usd_known_count: row.usd_known_count,
            unknown_amount_count: row.unknown_amount_count,
            missing_fx_count: row.missing_fx_count,
            unclassified_count: row.unclassified_count,
            pending_projection_count: row.pending_projection_count,
        },
        metric,
    )?;
    Ok((index, currency, total))
}

impl From<MoneyRollupRow> for StatisticsMoneyRollup {
    fn from(row: MoneyRollupRow) -> Self {
        Self {
            bucket_start_ms: row.bucket_start_ms,
            scope_type: row.scope_type,
            scope_id: row.scope_id,
            api_key_id: row.api_key_id,
            protocol: row.protocol,
            operation: row.operation,
            policy: row.policy,
            amount_kind: row.amount_kind,
            source_currency_code: row.source_currency_code,
            source_known_picos: row.source_known_picos,
            usd_known_picos: row.usd_known_picos,
            source_known_count: row.source_known_count,
            usd_known_count: row.usd_known_count,
            unknown_amount_count: row.unknown_amount_count,
            missing_fx_count: row.missing_fx_count,
            unclassified_count: row.unclassified_count,
            pending_projection_count: row.pending_projection_count,
        }
    }
}

#[derive(Default, Clone, Copy)]
struct MoneyDelta {
    source_known_picos: i64,
    usd_known_picos: i64,
    source_known_count: i64,
    usd_known_count: i64,
    unknown_amount_count: i64,
    missing_fx_count: i64,
    unclassified_count: i64,
    pending_projection_count: i64,
}

impl MoneyDelta {
    fn add(&mut self, other: Self) -> Result<(), PersistenceError> {
        for (target, value) in [
            (&mut self.source_known_picos, other.source_known_picos),
            (&mut self.usd_known_picos, other.usd_known_picos),
            (&mut self.source_known_count, other.source_known_count),
            (&mut self.usd_known_count, other.usd_known_count),
            (&mut self.unknown_amount_count, other.unknown_amount_count),
            (&mut self.missing_fx_count, other.missing_fx_count),
            (&mut self.unclassified_count, other.unclassified_count),
            (
                &mut self.pending_projection_count,
                other.pending_projection_count,
            ),
        ] {
            *target = target.checked_add(value).ok_or_else(|| {
                PersistenceError::InternalServerError(Some("statistics money overflow".into()))
            })?;
        }
        Ok(())
    }

    const fn values(self) -> [i64; 8] {
        [
            self.source_known_picos,
            self.usd_known_picos,
            self.source_known_count,
            self.usd_known_count,
            self.unknown_amount_count,
            self.missing_fx_count,
            self.unclassified_count,
            self.pending_projection_count,
        ]
    }
}

type MoneyGroups = BTreeMap<(&'static str, i64, String, String), MoneyDelta>;

// Read these as individual i64 rollups and add in i128; SQL SUM can overflow
// before an otherwise valid range reaches the Rust accumulator.
pub(super) const MONEY_NUMERIC_COLUMNS: [&str; 8] = [
    "source_known_picos",
    "usd_known_picos",
    "source_known_count",
    "usd_known_count",
    "unknown_amount_count",
    "missing_fx_count",
    "unclassified_count",
    "pending_projection_count",
];

fn add_scopes(
    groups: &mut MoneyGroups,
    provider_id: i64,
    model_id: i64,
    policy: &str,
    currency: Option<&str>,
    delta: MoneyDelta,
) -> Result<(), PersistenceError> {
    if provider_id <= 0 || model_id <= 0 {
        return Err(PersistenceError::DatabaseFatal(Some(
            "invalid statistics money component identity".into(),
        )));
    }
    for (scope, id) in [
        ("GLOBAL", 0),
        ("PROVIDER", provider_id),
        ("MODEL", model_id),
    ] {
        groups
            .entry((
                scope,
                id,
                policy.to_owned(),
                currency.unwrap_or_default().to_owned(),
            ))
            .or_default()
            .add(delta)?;
    }
    Ok(())
}

fn hash_text(hasher: &mut Sha256, value: &str) {
    hasher.update((value.len() as u64).to_be_bytes());
    hasher.update(value.as_bytes());
}

fn hash_optional_text(hasher: &mut Sha256, value: Option<&str>) {
    hasher.update([u8::from(value.is_some())]);
    if let Some(value) = value {
        hash_text(hasher, value);
    }
}

fn wallet_fingerprint(header: &WalletHeader, rows: &[SourceComponentRow]) -> Vec<u8> {
    let mut hasher = Sha256::new();
    hasher.update(b"CYDER_STATISTICS_WALLET_SOURCE_V1\0");
    hasher.update(&header.cost_fingerprint);
    hasher.update(header.settlement_schema_version.to_be_bytes());
    hasher.update(header.settlement_api_key_id.to_be_bytes());
    hash_text(&mut hasher, &header.settlement_status);
    hash_optional_text(&mut hasher, header.account_currency_code.as_deref());
    hasher.update([u8::from(header.unknown_exposure_added)]);
    hash_optional_text(&mut hasher, header.failure_reason.as_deref());
    hasher.update(header.settlement_created_at.to_be_bytes());
    for value in [
        header.settled_amount_picos,
        header.settlement_account_id,
        header.debit_id,
        header.debit_account_id,
        header.debit_amount_picos,
        header.debit_created_at,
    ] {
        hasher.update([u8::from(value.is_some())]);
        hasher.update(value.unwrap_or_default().to_be_bytes());
    }
    hash_optional_text(&mut hasher, header.ledger_currency_code.as_deref());
    for row in rows {
        hasher.update(row.component_ordinal.to_be_bytes());
        hasher.update(row.provider_id.to_be_bytes());
        hasher.update(row.model_id.to_be_bytes());
        hash_text(&mut hasher, &row.billing_mode);
        hash_optional_text(&mut hasher, row.currency_code.as_deref());
        hasher.update([u8::from(row.amount_picos.is_some())]);
        hasher.update(row.amount_picos.unwrap_or_default().to_be_bytes());
    }
    hasher.finalize().to_vec()
}

async fn sum_money_rollups(
    database: &DatabaseRuntime,
    from_ms: i64,
    to_ms: i64,
    daily: bool,
    filters: StatisticsFilters,
    kind: StatisticsMoneyKind,
    metric: MoneyMetric,
) -> Result<BTreeMap<String, StatisticsMoneyTotals>, PersistenceError> {
    let scope = ReadScope::new(filters)?;
    let table = if daily {
        "statistics_money_day"
    } else {
        "statistics_money_minute"
    };
    let fields = MONEY_NUMERIC_COLUMNS
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>()
        .join(",");
    let policy_sql = scope.policy_sql();
    let key_sql = scope.api_key_index_sql("");
    let rows = database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
        async_db_execute!(connection as conn, no_models, {
            let query = format!("SELECT policy,source_currency_code,{fields} FROM {table} WHERE scope_type=$1 AND scope_id=$2 AND bucket_start_ms>=$3 AND bucket_start_ms<$4 AND ($5 IS NULL OR api_key_id=$5){key_sql} AND ($6 IS NULL OR protocol=$6) AND ($7 IS NULL OR operation=$7) AND amount_kind=$8{policy_sql} ORDER BY source_currency_code,policy");
            diesel_async::RunQueryDsl::load::<MoneySumRow>(diesel::sql_query(query)
                .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms)
                .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                .bind::<Nullable<Text>,_>(scope.protocol)
                .bind::<Nullable<Text>,_>(scope.operation)
                .bind::<Text,_>(kind.as_str()), &mut **conn)
                .await.map_err(PersistenceError::from)
        })
    })).await?;
    money_totals_from_sum_rows(rows, metric)
}

impl StatisticsRepository {
    pub async fn money_exact_totals(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        filters: StatisticsFilters,
        metric: MoneyMetric,
    ) -> Result<BTreeMap<String, StatisticsMoneyTotals>, PersistenceError> {
        let plan = ReadPlan::new(from_ms, to_ms)?;
        let scope = ReadScope::new(filters)?;
        let key_sql = scope.request_key_index_sql("r.");
        let kind = if metric == MoneyMetric::WalletDebit {
            StatisticsMoneyKind::WalletDebit
        } else {
            StatisticsMoneyKind::Valuation
        };
        let mut totals = BTreeMap::<String, StatisticsMoneyTotals>::new();
        for (start, end) in plan.edges {
            let key_sql = key_sql.clone();
            let rows = database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    let select = if kind == StatisticsMoneyKind::WalletDebit {
                        "SELECT c.billing_mode,c.status,s.account_currency_code AS currency_code,s.converted_amount_picos AS source_amount_picos,u.usd_amount_picos,uf.request_record_id AS usd_fact_id,u.component_ordinal AS usd_component_ordinal FROM request_record r JOIN credit_settlement h ON h.request_record_id=r.record_id JOIN credit_settlement_component s ON s.request_record_id=r.record_id JOIN cost_component c ON c.request_record_id=s.request_record_id AND c.component_ordinal=s.component_ordinal JOIN request_execution_component e ON e.request_record_id=s.request_record_id AND e.component_ordinal=s.component_ordinal LEFT JOIN credit_transaction t ON t.request_record_id=r.record_id AND t.kind='COST_DEBIT' LEFT JOIN cost_usd_fact uf ON uf.request_record_id=r.record_id AND uf.amount_kind='WALLET_DEBIT' LEFT JOIN cost_usd_component u ON u.request_record_id=s.request_record_id AND u.component_ordinal=s.component_ordinal AND u.amount_kind='WALLET_DEBIT' WHERE s.converted_amount_picos IS NOT NULL AND (t.amount_picos<0 OR (h.status='SETTLED' AND h.converted_amount_picos=0))"
                    } else {
                        "SELECT c.billing_mode,c.status,c.currency_code,c.adjusted_subtotal_picos AS source_amount_picos,u.usd_amount_picos,uf.request_record_id AS usd_fact_id,u.component_ordinal AS usd_component_ordinal FROM request_record r JOIN cost_component c ON c.request_record_id=r.record_id JOIN request_execution_component e ON e.request_record_id=c.request_record_id AND e.component_ordinal=c.component_ordinal LEFT JOIN cost_usd_fact uf ON uf.request_record_id=r.record_id AND uf.amount_kind='VALUATION' LEFT JOIN cost_usd_component u ON u.request_record_id=c.request_record_id AND u.component_ordinal=c.component_ordinal AND u.amount_kind='VALUATION' WHERE 1=1"
                    };
                    let query = format!("{select} AND r.received_at>=$1 AND r.received_at<$2 AND ($3 IS NULL OR r.api_key_id=$3){key_sql} AND ($4 IS NULL OR r.downstream_protocol=$4) AND ($5 IS NULL OR r.operation=$5) AND ($6='GLOBAL' OR ($6='PROVIDER' AND e.provider_id=$7) OR ($6='MODEL' AND e.model_id=$7)) AND ($8=0 OR ((CASE c.billing_mode WHEN 'FREE' THEN 1 WHEN 'METERED' THEN 2 WHEN 'VALUATION_ONLY' THEN 4 WHEN 'WALLET_ONLY' THEN 8 WHEN 'COST_ONLY' THEN 16 WHEN 'WALLET_AND_COST' THEN 32 ELSE 0 END) & $8)<>0) ORDER BY r.received_at,r.record_id,e.component_ordinal");
                    diesel_async::RunQueryDsl::load::<PartialMoneyRow>(diesel::sql_query(query)
                        .bind::<BigInt,_>(start).bind::<BigInt,_>(end)
                        .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                        .bind::<Nullable<Text>,_>(scope.protocol)
                        .bind::<Nullable<Text>,_>(scope.operation)
                        .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                        .bind::<BigInt,_>(scope.policy_mask), &mut **conn).await.map_err(PersistenceError::from)
                })
            })).await?;
            for row in rows {
                if kind == StatisticsMoneyKind::WalletDebit
                    && !RetainedAccountingPolicy::from_storage(&row.billing_mode)
                        .map_err(|_| {
                            PersistenceError::DatabaseFatal(Some(
                                "invalid statistics money policy".into(),
                            ))
                        })?
                        .requires_wallet()
                {
                    return Err(PersistenceError::DatabaseFatal(Some(
                        "wallet debit has non-wallet component".into(),
                    )));
                }
                let (currency, total) = partial_total(row, metric)?;
                totals.entry(currency).or_default().add(total)?;
            }
        }
        for (start, end, daily) in plan
            .minutes
            .into_iter()
            .map(|(start, end)| (start, end, false))
            .chain(plan.day.into_iter().map(|(start, end)| (start, end, true)))
        {
            for (currency, total) in
                sum_money_rollups(database, start, end, daily, filters, kind, metric).await?
            {
                totals.entry(currency).or_default().add(total)?;
            }
        }
        totals.retain(|_, total| *total != StatisticsMoneyTotals::default());
        Ok(totals)
    }

    pub async fn money_rollups_filtered(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        daily: bool,
        filters: StatisticsFilters,
        kind: StatisticsMoneyKind,
    ) -> Result<Vec<StatisticsMoneyRollup>, PersistenceError> {
        if from_ms < 0 || to_ms <= from_ms {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics money range".into(),
            )));
        }
        let scope = ReadScope::new(filters)?;
        let table = if daily {
            "statistics_money_day"
        } else {
            "statistics_money_minute"
        };
        let policy_sql = scope.policy_sql();
        let key_sql = scope.api_key_index_sql("");
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let query = format!("SELECT bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy,amount_kind,source_currency_code,source_known_picos,usd_known_picos,source_known_count,usd_known_count,unknown_amount_count,missing_fx_count,unclassified_count,pending_projection_count FROM {table} WHERE scope_type=$1 AND scope_id=$2 AND bucket_start_ms>=$3 AND bucket_start_ms<$4 AND ($5 IS NULL OR api_key_id=$5){key_sql} AND ($6 IS NULL OR protocol=$6) AND ($7 IS NULL OR operation=$7) AND amount_kind=$8{policy_sql} ORDER BY bucket_start_ms,api_key_id,protocol,operation,policy,source_currency_code");
                diesel_async::RunQueryDsl::load::<MoneyRollupRow>(diesel::sql_query(query)
                    .bind::<Text,_>(scope.scope_type).bind::<BigInt,_>(scope.scope_id)
                    .bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms)
                    .bind::<Nullable<BigInt>,_>(scope.api_key_id)
                    .bind::<Nullable<Text>,_>(scope.protocol)
                    .bind::<Nullable<Text>,_>(scope.operation)
                    .bind::<Text,_>(kind.as_str()), &mut **conn)
                    .await.map(|rows| rows.into_iter().map(Into::into).collect()).map_err(PersistenceError::from)
            })
        })).await
    }

    pub async fn money_rollups(
        database: &DatabaseRuntime,
        from_ms: i64,
        to_ms: i64,
        daily: bool,
    ) -> Result<Vec<StatisticsMoneyRollup>, PersistenceError> {
        if from_ms < 0 || to_ms <= from_ms {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics money range".into(),
            )));
        }
        let table = if daily {
            "statistics_money_day"
        } else {
            "statistics_money_minute"
        };
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                let query = format!("SELECT bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy,amount_kind,source_currency_code,source_known_picos,usd_known_picos,source_known_count,usd_known_count,unknown_amount_count,missing_fx_count,unclassified_count,pending_projection_count FROM {table} WHERE bucket_start_ms>=$1 AND bucket_start_ms<$2 ORDER BY bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy,amount_kind,source_currency_code");
                diesel_async::RunQueryDsl::load::<MoneyRollupRow>(diesel::sql_query(query).bind::<BigInt,_>(from_ms).bind::<BigInt,_>(to_ms), &mut **conn)
                    .await.map(|rows| rows.into_iter().map(Into::into).collect()).map_err(PersistenceError::from)
            })
        })).await
    }

    pub async fn ingest_money_source(
        database: &DatabaseRuntime,
        request_record_id: i64,
        kind: StatisticsMoneyKind,
        ingested_at: i64,
    ) -> Result<StatisticsIngestOutcome, PersistenceError> {
        Self::ingest_money(database, request_record_id, kind, false, ingested_at).await
    }

    pub async fn ingest_money_usd(
        database: &DatabaseRuntime,
        request_record_id: i64,
        kind: StatisticsMoneyKind,
        ingested_at: i64,
    ) -> Result<StatisticsIngestOutcome, PersistenceError> {
        Self::ingest_money(database, request_record_id, kind, true, ingested_at).await
    }

    async fn ingest_money(
        database: &DatabaseRuntime,
        request_record_id: i64,
        kind: StatisticsMoneyKind,
        usd: bool,
        ingested_at: i64,
    ) -> Result<StatisticsIngestOutcome, PersistenceError> {
        if request_record_id <= 0 || ingested_at < 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "invalid statistics money ingest identity".into(),
            )));
        }
        super::ingest_batch::ingest_selected(
            database,
            request_record_id,
            super::ingest_batch::Family::money(kind, usd),
            ingested_at,
        )
        .await
    }
    pub(super) async fn ingest_money_on_connection<C>(
        conn: &mut C,
        context: &mut super::ingest_context::IngestContext,
        kind: StatisticsMoneyKind,
        usd: bool,
        ingested_at: i64,
    ) -> Result<StatisticsIngestOutcome, PersistenceError>
    where
        C: diesel_async::AsyncConnection + Send,
        C::Backend: 'static
            + diesel::backend::DieselReserveSpecialization
            + diesel::sql_types::HasSqlType<diesel::sql_types::BigInt>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Text>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Binary>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Bool>,
        i64: diesel::deserialize::FromSql<diesel::sql_types::BigInt, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::BigInt, C::Backend>,
        String: diesel::deserialize::FromSql<diesel::sql_types::Text, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
        str: diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
        Vec<u8>: diesel::deserialize::FromSql<diesel::sql_types::Binary, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Binary, C::Backend>,
        bool: diesel::deserialize::FromSql<diesel::sql_types::Bool, C::Backend>
            + diesel::serialize::ToSql<diesel::sql_types::Bool, C::Backend>,
    {
        let request_record_id = context.request_record_id();
        let statistics_epoch = context.statistics_epoch();
        if statistics_epoch == super::STATISTICS_SCHEMA_EPOCH && !context.money_refreshed() {
            let operations = context.operations(conn).await?;
            super::operations_projection::refresh_money(conn, operations, ingested_at).await?;
            context.mark_money_refreshed();
        }
        let source = context.request(conn).await?;
        let amount_kind = kind.as_str();
        let marker = kind.marker(usd);
        let mut personal_wallet = None;
        let mut pending_fingerprint = None;
        let (fingerprint, groups, finish_source_pending, source_usd_pending) = if usd {
            crate::statistics::ingest_batch::check_budget()?;
            let header = diesel_async::RunQueryDsl::get_result::<SourceHeader>(diesel::sql_query("SELECT input_fingerprint AS fingerprint FROM cost_usd_fact WHERE request_record_id=$1 AND amount_kind=$2")
                            .bind::<BigInt,_>(request_record_id).bind::<Text,_>(amount_kind), &mut *conn).await.optional().map_err(PersistenceError::from)?;
            let Some(header) = header else {
                return Ok(StatisticsIngestOutcome::Pending);
            };
            crate::statistics::ingest_batch::check_budget()?;
            let rows = diesel_async::RunQueryDsl::load::<UsdComponentRow>(diesel::sql_query("SELECT u.component_ordinal,e.provider_id,e.model_id,c.billing_mode,u.source_currency_code,u.source_amount_picos,u.usd_amount_picos FROM cost_usd_component u JOIN request_execution_component e ON e.request_record_id=u.request_record_id AND e.component_ordinal=u.component_ordinal JOIN cost_component c ON c.request_record_id=u.request_record_id AND c.component_ordinal=u.component_ordinal WHERE u.request_record_id=$1 AND u.amount_kind=$2 ORDER BY u.component_ordinal")
                            .bind::<BigInt,_>(request_record_id).bind::<Text,_>(amount_kind), &mut *conn).await.map_err(PersistenceError::from)?;
            crate::statistics::ingest_batch::check_budget()?;
            let source_marked = diesel_async::RunQueryDsl::get_result::<FingerprintRow>(diesel::sql_query(format!("SELECT source_fingerprint FROM statistics_ingest_state WHERE request_record_id=$1 AND family='MONEY' AND amount_kind=$2 AND schema_epoch={statistics_epoch} AND status='AWAITING_USD'"))
                            .bind::<BigInt,_>(request_record_id).bind::<Text,_>(kind.marker(false)), &mut *conn).await.optional().map_err(PersistenceError::from)?.is_some();
            let mut groups = MoneyGroups::new();
            for row in rows {
                let policy =
                    RetainedAccountingPolicy::from_storage(&row.billing_mode).map_err(|_| {
                        PersistenceError::DatabaseFatal(Some(
                            "invalid statistics money policy".into(),
                        ))
                    })?;
                if kind == StatisticsMoneyKind::WalletDebit && !policy.requires_wallet() {
                    return Err(PersistenceError::DatabaseFatal(Some(
                        "wallet USD has non-wallet component".into(),
                    )));
                }
                let mut delta = MoneyDelta::default();
                let source_known = !policy.legacy_valuation_is_unrated()
                    || kind == StatisticsMoneyKind::WalletDebit;
                if let Some(value) = row.usd_amount_picos.filter(|_| source_known) {
                    delta.usd_known_picos = value;
                    delta.usd_known_count = 1;
                } else if source_known && row.source_amount_picos.is_some() {
                    delta.missing_fx_count = 1;
                }
                if source_marked {
                    delta.pending_projection_count = -1;
                }
                add_scopes(
                    &mut groups,
                    row.provider_id,
                    row.model_id,
                    &row.billing_mode,
                    row.source_currency_code.as_deref(),
                    delta,
                )?;
            }
            (header.fingerprint, groups, source_marked, false)
        } else {
            let (fingerprint, rows) = match kind {
                StatisticsMoneyKind::Valuation => {
                    crate::statistics::ingest_batch::check_budget()?;
                    let header = diesel_async::RunQueryDsl::get_result::<SourceHeader>(diesel::sql_query("SELECT canonical_sha256 AS fingerprint FROM cost_fact WHERE request_record_id=$1")
                                    .bind::<BigInt,_>(request_record_id), &mut *conn).await.optional().map_err(PersistenceError::from)?;
                    let Some(header) = header else {
                        return Ok(StatisticsIngestOutcome::Pending);
                    };
                    crate::statistics::ingest_batch::check_budget()?;
                    let rows = diesel_async::RunQueryDsl::load::<SourceComponentRow>(diesel::sql_query("SELECT c.component_ordinal,e.provider_id,e.model_id,c.billing_mode,c.status,c.currency_code,c.adjusted_subtotal_picos AS amount_picos FROM cost_component c JOIN request_execution_component e ON e.request_record_id=c.request_record_id AND e.component_ordinal=c.component_ordinal WHERE c.request_record_id=$1 ORDER BY c.component_ordinal")
                                    .bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
                    (header.fingerprint, rows)
                }
                StatisticsMoneyKind::WalletDebit => {
                    crate::statistics::ingest_batch::check_budget()?;
                    let header = diesel_async::RunQueryDsl::get_result::<WalletHeader>(diesel::sql_query("SELECT f.canonical_sha256 AS cost_fingerprint,s.schema_version AS settlement_schema_version,s.api_key_id AS settlement_api_key_id,s.status AS settlement_status,s.account_currency_code,s.converted_amount_picos AS settled_amount_picos,s.unknown_exposure_added,s.failure_reason,s.created_at AS settlement_created_at,s.credit_account_id AS settlement_account_id,t.id AS debit_id,t.credit_account_id AS debit_account_id,t.amount_picos AS debit_amount_picos,t.created_at AS debit_created_at,a.currency_code AS ledger_currency_code FROM credit_settlement s JOIN cost_fact f ON f.request_record_id=s.request_record_id LEFT JOIN credit_transaction t ON t.request_record_id=s.request_record_id AND t.kind='COST_DEBIT' LEFT JOIN credit_account a ON a.id=t.credit_account_id WHERE s.request_record_id=$1")
                                    .bind::<BigInt,_>(request_record_id), &mut *conn).await.optional().map_err(PersistenceError::from)?;
                    if let Some(header) = header {
                        // Epoch 2+ discovery binds WALLET_SOURCE to request Evidence,
                        // including requests without a settled debit. Only the
                        // completed marker stores the wallet-derived fingerprint.
                        pending_fingerprint = Some(if statistics_epoch >= 2 {
                            source.evidence_content_sha256.clone()
                        } else {
                            header.cost_fingerprint.clone()
                        });
                        crate::statistics::ingest_batch::check_budget()?;
                        let rows = diesel_async::RunQueryDsl::load::<SourceComponentRow>(diesel::sql_query("SELECT s.component_ordinal,e.provider_id,e.model_id,c.billing_mode,c.status,s.account_currency_code AS currency_code,s.converted_amount_picos AS amount_picos FROM credit_settlement_component s JOIN request_execution_component e ON e.request_record_id=s.request_record_id AND e.component_ordinal=s.component_ordinal JOIN cost_component c ON c.request_record_id=s.request_record_id AND c.component_ordinal=s.component_ordinal WHERE s.request_record_id=$1 ORDER BY s.component_ordinal")
                                    .bind::<BigInt,_>(request_record_id), &mut *conn).await.map_err(PersistenceError::from)?;
                        let unknown_terminal = header.debit_amount_picos.is_none()
                            && (header.settlement_status == "UNSETTLED"
                                || (header.settlement_status == "PARTIALLY_SETTLED"
                                    && header.settled_amount_picos == Some(0)));
                        if statistics_epoch >= 2 && unknown_terminal {
                            personal_wallet = Some(verified_personal_wallet(&header, &rows)?);
                            (wallet_fingerprint(&header, &rows), Vec::new())
                        } else {
                            let actual_debit = match header.debit_amount_picos {
                                Some(value) if value < 0 => {
                                    value.checked_neg().ok_or_else(|| {
                                        PersistenceError::DatabaseFatal(Some(
                                            "wallet debit overflow".into(),
                                        ))
                                    })?
                                }
                                Some(_) => {
                                    return Err(PersistenceError::DatabaseFatal(Some(
                                        "invalid wallet debit delta".into(),
                                    )));
                                }
                                None if header.settlement_status == "SETTLED"
                                    && header.settled_amount_picos == Some(0) =>
                                {
                                    0
                                }
                                None => return Ok(StatisticsIngestOutcome::Pending),
                            };
                            if header.settled_amount_picos != Some(actual_debit)
                                || (header.debit_account_id.is_some()
                                    && header.debit_account_id != header.settlement_account_id)
                                || header.account_currency_code.is_none()
                            {
                                return Err(PersistenceError::DatabaseFatal(Some(
                                    "wallet settlement differs from debit".into(),
                                )));
                            }
                            if header.ledger_currency_code.is_some()
                                && header.ledger_currency_code != header.account_currency_code
                            {
                                return Err(PersistenceError::DatabaseFatal(Some(
                                    "wallet account currency differs from debit ledger".into(),
                                )));
                            }

                            let mut allocated = 0_i64;
                            for row in &rows {
                                if let Some(value) = row.amount_picos {
                                    if value < 0
                                        || row.currency_code != header.account_currency_code
                                    {
                                        return Err(PersistenceError::DatabaseFatal(Some(
                                            "invalid wallet component allocation".into(),
                                        )));
                                    }
                                    allocated = allocated.checked_add(value).ok_or_else(|| {
                                        PersistenceError::DatabaseFatal(Some(
                                            "wallet component overflow".into(),
                                        ))
                                    })?;
                                }
                            }
                            if allocated != actual_debit {
                                return Err(PersistenceError::DatabaseFatal(Some(
                                    "wallet component sum differs from debit".into(),
                                )));
                            }
                            if statistics_epoch >= 2 {
                                personal_wallet = Some(verified_personal_wallet(&header, &rows)?);
                            }
                            (wallet_fingerprint(&header, &rows), rows)
                        }
                    } else if statistics_epoch >= 2 {
                        personal_wallet = Some(SelfStatisticsWalletObservation::Unknown);
                        (source.evidence_content_sha256.clone(), Vec::new())
                    } else {
                        return Ok(StatisticsIngestOutcome::Pending);
                    }
                }
            };
            crate::statistics::ingest_batch::check_budget()?;
            let usd_exists = diesel_async::RunQueryDsl::get_result::<SourceHeader>(diesel::sql_query("SELECT input_fingerprint AS fingerprint FROM cost_usd_fact WHERE request_record_id=$1 AND amount_kind=$2")
                            .bind::<BigInt,_>(request_record_id).bind::<Text,_>(amount_kind), &mut *conn).await.optional().map_err(PersistenceError::from)?.is_some();
            let mut groups = MoneyGroups::new();
            for row in rows {
                let policy =
                    RetainedAccountingPolicy::from_storage(&row.billing_mode).map_err(|_| {
                        PersistenceError::DatabaseFatal(Some(
                            "invalid statistics money policy".into(),
                        ))
                    })?;
                if kind == StatisticsMoneyKind::WalletDebit && !policy.requires_wallet() {
                    if row.amount_picos.is_some() {
                        return Err(PersistenceError::DatabaseFatal(Some(
                            "wallet debit has non-wallet component".into(),
                        )));
                    }
                    continue;
                }
                if kind == StatisticsMoneyKind::WalletDebit && row.amount_picos.is_none() {
                    continue;
                }
                let amount = if policy.legacy_valuation_is_unrated()
                    && kind == StatisticsMoneyKind::Valuation
                {
                    None
                } else {
                    row.amount_picos
                };
                let mut delta = MoneyDelta::default();
                if let Some(value) = amount {
                    delta.source_known_picos = value;
                    delta.source_known_count = 1;
                } else {
                    delta.unknown_amount_count = 1;
                }
                if kind == StatisticsMoneyKind::Valuation
                    && row.status == "PARTIALLY_RATED"
                    && amount.is_some()
                {
                    delta.unknown_amount_count = 1;
                }
                if kind == StatisticsMoneyKind::Valuation
                    && policy.cost_attribution() == CostAttribution::Unclassified
                {
                    delta.unclassified_count = 1;
                }
                if !usd_exists {
                    delta.pending_projection_count = 1;
                }
                add_scopes(
                    &mut groups,
                    row.provider_id,
                    row.model_id,
                    &row.billing_mode,
                    row.currency_code.as_deref(),
                    delta,
                )?;
            }
            (
                fingerprint,
                groups,
                false,
                !usd_exists
                    && !matches!(
                        personal_wallet,
                        Some(SelfStatisticsWalletObservation::Unknown)
                    ),
            )
        };
        if let Some(outcome) = context.check_marker(
            "MONEY",
            marker,
            &fingerprint,
            pending_fingerprint.as_deref().unwrap_or(&fingerprint),
        )? {
            return Ok(outcome);
        }
        let marker_status = if source_usd_pending {
            "AWAITING_USD"
        } else {
            "INGESTED"
        };
        let claim_query = if usd {
            format!(
                "UPDATE statistics_ingest_state SET source_fingerprint=$1,status=$2,ingested_at=$3 WHERE request_record_id=$4 AND family='MONEY' AND amount_kind=$5 AND schema_epoch={statistics_epoch} AND status='PENDING' AND source_fingerprint=$1"
            )
        } else {
            format!(
                "UPDATE statistics_ingest_state SET source_fingerprint=$1,status=$2,ingested_at=$3 WHERE request_record_id=$4 AND family='MONEY' AND amount_kind=$5 AND schema_epoch={statistics_epoch} AND status='PENDING'"
            )
        };
        crate::statistics::ingest_batch::check_budget()?;
        let claimed = diesel_async::RunQueryDsl::execute(
            diesel::sql_query(claim_query)
                .bind::<Binary, _>(&fingerprint)
                .bind::<Text, _>(marker_status)
                .bind::<BigInt, _>(ingested_at)
                .bind::<BigInt, _>(request_record_id)
                .bind::<Text, _>(marker),
            &mut *conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        let inserted = if claimed > 0 {
            claimed
        } else {
            crate::statistics::ingest_batch::check_budget()?;
            diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("INSERT INTO statistics_ingest_state(request_record_id,family,amount_kind,schema_epoch,source_fingerprint,status,ingested_at) VALUES($1,'MONEY',$2,{statistics_epoch},$3,$4,$5) ON CONFLICT(request_record_id,family,amount_kind,schema_epoch) DO NOTHING"))
                            .bind::<BigInt,_>(request_record_id).bind::<Text,_>(marker).bind::<Binary,_>(&fingerprint).bind::<Text,_>(marker_status).bind::<BigInt,_>(ingested_at), &mut *conn).await.map_err(PersistenceError::from)?
        };
        if inserted == 0 {
            crate::statistics::ingest_batch::check_budget()?;
            let existing = diesel_async::RunQueryDsl::get_result::<FingerprintRow>(diesel::sql_query(format!("SELECT source_fingerprint FROM statistics_ingest_state WHERE request_record_id=$1 AND family='MONEY' AND amount_kind=$2 AND schema_epoch={statistics_epoch}"))
                            .bind::<BigInt,_>(request_record_id).bind::<Text,_>(marker), &mut *conn).await.map_err(PersistenceError::from)?;
            return if existing.source_fingerprint == fingerprint {
                Ok(StatisticsIngestOutcome::Existing)
            } else {
                Err(PersistenceError::DatabaseDup(Some(
                    "statistics money source fingerprint conflict".into(),
                )))
            };
        }
        if statistics_epoch >= 2 && !usd && kind == StatisticsMoneyKind::WalletDebit {
            let personal = context.personal(conn).await?;
            let observation = personal_wallet.ok_or_else(|| {
                PersistenceError::DatabaseFatal(Some(
                    "personal wallet source has no verified observation".into(),
                ))
            })?;
            if observation == SelfStatisticsWalletObservation::Pending {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "personal wallet pending observation was claimed".into(),
                )));
            }
            let delta = super::self_projection::wallet_delta(SelfStatisticsWalletTotals::observe(
                observation,
            ));
            super::self_projection::write_delta(conn, &personal, delta, ingested_at).await?;
        }
        let minute = source.received_at - source.received_at.rem_euclid(60_000);
        let day = source.received_at - source.received_at.rem_euclid(86_400_000);
        for ((scope, id, policy, currency), delta) in groups {
            let values = delta.values();
            for (table, bucket) in [
                ("statistics_money_minute", minute),
                ("statistics_money_day", day),
            ] {
                crate::statistics::ingest_batch::check_budget()?;
                use super::ingest_batch::accumulator::{Metadata, Row, Value};
                let keys = vec![
                    ("bucket_start_ms", Value::Integer(bucket)),
                    ("scope_type", Value::Text(scope.into())),
                    ("scope_id", Value::Integer(id)),
                    ("api_key_id", Value::Integer(source.api_key_id)),
                    ("protocol", Value::Text(source.downstream_protocol.clone())),
                    ("operation", Value::Text(source.operation.clone())),
                    ("policy", Value::Text(policy.clone())),
                    ("amount_kind", Value::Text(amount_kind.into())),
                    ("source_currency_code", Value::Text(currency.clone())),
                ];
                let metadata = Metadata::Legacy {
                    label: None,
                    created: ingested_at,
                    updated: ingested_at,
                };
                // USD completion retracts only previously posted pending coverage.
                // Keep the debit separate from all positive money/count deltas.
                if values[7] < 0 {
                    let mut withdrawal = [0_i64; 8];
                    withdrawal[7] = values[7].checked_neg().ok_or_else(|| {
                        PersistenceError::DatabaseFatal(Some(
                            "statistics pending withdrawal overflow".into(),
                        ))
                    })?;
                    Row::new(
                        table,
                        keys.clone(),
                        MONEY_NUMERIC_COLUMNS.into_iter().zip(withdrawal).collect(),
                        vec![],
                        metadata.clone(),
                    )?
                    .withdrawal()
                    .apply(conn)
                    .await?;
                }
                let mut addition = values;
                addition[7] = addition[7].max(0);
                Row::new(
                    table,
                    keys,
                    MONEY_NUMERIC_COLUMNS.into_iter().zip(addition).collect(),
                    vec![],
                    metadata,
                )?
                .apply(conn)
                .await?;
            }
        }
        if finish_source_pending {
            crate::statistics::ingest_batch::check_budget()?;
            diesel_async::RunQueryDsl::execute(diesel::sql_query(format!("UPDATE statistics_ingest_state SET status='INGESTED',ingested_at=$1 WHERE request_record_id=$2 AND family='MONEY' AND amount_kind=$3 AND schema_epoch={statistics_epoch} AND status='AWAITING_USD'"))
                            .bind::<BigInt,_>(ingested_at).bind::<BigInt,_>(request_record_id).bind::<Text,_>(kind.marker(false)), &mut *conn).await.map_err(PersistenceError::from)?;
        }
        Ok(StatisticsIngestOutcome::Inserted)
    }
}
