use super::{PersistenceError, StatisticsOperationsTotals, decode, integrity};
use cyder_domain::{
    cost::rate_card::CurrencyCode,
    credit::AccountCurrency,
    statistics::{operations::*, self_statistics::SelfStatisticsWalletTotals},
};
use diesel::{
    QueryableByName,
    backend::Backend,
    deserialize::{FromSql, Result as SqlResult},
    row::NamedRow,
    sql_types::{BigInt, Text},
};

const COUNTS: [&str; 25] = [
    "known_source_count",
    "known_usd_count",
    "unknown_amount_count",
    "excluded_count",
    "affected_request_count",
    "affected_component_count",
    "wallet_known_count",
    "wallet_unknown_count",
    "wallet_pending_count",
    "wallet_partial_count",
    "wallet_excluded_count",
    "request_unpriced",
    "request_unknown_usage",
    "request_missing_fx",
    "request_pending_settlement",
    "request_uncertain_settlement",
    "request_pending_projection",
    "request_unclassified_policy",
    "component_unpriced",
    "component_unknown_usage",
    "component_missing_fx",
    "component_pending_settlement",
    "component_uncertain_settlement",
    "component_pending_projection",
    "component_unclassified_policy",
];

pub(super) struct MoneyAggregate {
    pub metric: String,
    pub currency: String,
    counts: [[i64; 4]; 25],
    source: [i64; 8],
    usd: [i64; 8],
}
impl<DB> QueryableByName<DB> for MoneyAggregate
where
    DB: Backend,
    i64: FromSql<BigInt, DB>,
    String: FromSql<Text, DB>,
{
    fn build<'a>(row: &impl NamedRow<'a, DB>) -> SqlResult<Self> {
        let mut counts = [[0; 4]; 25];
        for (index, name) in COUNTS.into_iter().enumerate() {
            counts[index] = decode::raw_limbs(row, name)?;
        }
        Ok(Self {
            metric: NamedRow::get::<Text, String>(row, "metric")?,
            currency: NamedRow::get::<Text, String>(row, "currency_code")?,
            counts,
            source: decode::raw_limbs(row, "source_picos")?,
            usd: decode::raw_limbs(row, "usd_picos")?,
        })
    }
}
pub(super) fn fields() -> String {
    fields_mode(true)
}
pub(super) fn fields_mode(packed: bool) -> String {
    format!(
        "{},{}",
        decode::count_fields_mode("m", &COUNTS, packed),
        decode::wide_fields_mode("m", &["source_picos", "usd_picos"], packed)
    )
}

fn gaps(values: &[u64]) -> OperationsGapCounts {
    OperationsGapCounts {
        unpriced: values[0],
        unknown_usage: values[1],
        missing_fx: values[2],
        pending_settlement: values[3],
        uncertain_settlement: values[4],
        pending_projection: values[5],
        unclassified_policy: values[6],
    }
}

impl MoneyAggregate {
    pub(super) fn apply(
        self,
        target: &mut StatisticsOperationsTotals,
    ) -> Result<(), PersistenceError> {
        let mut c = [0; 25];
        for (index, value) in self.counts.into_iter().enumerate() {
            c[index] = decode::count(value)?;
        }
        let source = decode::picos(self.source)?;
        let usd = decode::picos(self.usd)?;
        let total = match self.metric.as_str() {
            "VALUATION" => &mut target.totals.valuation,
            "COST" => &mut target.totals.cost,
            "WALLET_DEBIT" => target
                .wallet_usd
                .as_mut()
                .ok_or_else(|| integrity("wallet in component view"))?,
            _ => return Err(integrity("unknown money metric")),
        };
        if self.currency.is_empty() {
            if source != 0 {
                return Err(integrity(
                    "common coverage contains an original currency amount",
                ));
            }
            total.known_source_components = c[0];
            total.known_usd_components = c[1];
            total.unknown_amount_components = c[2];
            total.excluded_components = c[3];
            total.affected_requests = c[4];
            total.affected_components = c[5];
            total.known_usd_picos = usd;
            total.request_gaps = gaps(&c[11..18]);
            total.component_gaps = gaps(&c[18..25]);
            if self.metric == "WALLET_DEBIT" {
                let wallet = target
                    .totals
                    .wallet
                    .as_mut()
                    .ok_or_else(|| integrity("wallet in component view"))?;
                wallet.unknown_requests = c[7];
                wallet.pending_requests = c[8];
                wallet.excluded_requests = c[10];
            } else if c[6..11].iter().any(|v| *v != 0) {
                return Err(integrity("wallet coverage in valuation/cost"));
            }
        } else {
            if usd != 0
                || c.iter().enumerate().any(|(i, v)| {
                    *v != 0 && !(self.metric == "WALLET_DEBIT" && [6, 9].contains(&i))
                })
            {
                return Err(integrity("currency row duplicated common coverage"));
            }
            let currency = CurrencyCode::parse(&self.currency).map_err(integrity)?;
            total.source_picos.insert(currency.clone(), source);
            if self.metric == "WALLET_DEBIT" {
                if c[9] > c[6] {
                    return Err(integrity("partial debit exceeds posted debit coverage"));
                }
                target
                    .totals
                    .wallet
                    .as_mut()
                    .ok_or_else(|| integrity("wallet visibility"))?
                    .currencies
                    .insert(
                        currency,
                        SelfStatisticsWalletTotals {
                            currency: Some(
                                self.currency
                                    .parse::<AccountCurrency>()
                                    .map_err(integrity)?,
                            ),
                            known_debit_picos: source,
                            known_requests: c[6],
                            partial_requests: c[9],
                            ..Default::default()
                        },
                    );
            }
        }
        Ok(())
    }
}
