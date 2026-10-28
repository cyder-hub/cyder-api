use super::*;
use cyder_database::statistics::StatisticsSelfHistoryOptionsPage;
use cyder_domain::statistics::KnownQuantity;

#[derive(Debug, Serialize)]
pub(crate) struct TokenValue {
    pub known_sum: String,
    pub known_samples: String,
    pub unknown_samples: String,
}

impl From<KnownQuantity> for TokenValue {
    fn from(value: KnownQuantity) -> Self {
        Self {
            known_sum: value.known_sum.to_string(),
            known_samples: value.known_samples.to_string(),
            unknown_samples: value.unknown_samples.to_string(),
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct CacheRatio {
    pub read_tokens: String,
    pub total_input_tokens: String,
    pub valid_samples: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct Wallet {
    pub currency: String,
    pub known_debit_picos: String,
    pub known_debit: String,
    pub complete_debit_picos: Option<String>,
    pub state: &'static str,
    pub known_requests: String,
    pub unknown_requests: String,
    pub partial_requests: String,
}

impl Wallet {
    pub(super) fn from_domain(
        value: cyder_domain::statistics::self_statistics::SelfStatisticsWalletTotals,
        total: u64,
    ) -> Result<Self, SelfAccountError> {
        let currency = value.currency.ok_or(SelfAccountError::Unavailable)?;
        let state = if total == 0 {
            "NO_REQUESTS"
        } else if value.known_requests == 0 {
            "UNKNOWN"
        } else if value.unknown_requests > 0
            || value.pending_requests > 0
            || value.partial_requests > 0
        {
            "PARTIAL"
        } else {
            "KNOWN"
        };
        Ok(Self {
            currency: currency.as_str().into(),
            known_debit_picos: value.known_debit_picos.to_string(),
            known_debit: super::super::home::format_picos_i128(value.known_debit_picos),
            complete_debit_picos: value.complete_debit_picos().map(|picos| picos.to_string()),
            state,
            known_requests: value.known_requests.to_string(),
            unknown_requests: value.unknown_requests.to_string(),
            partial_requests: value.partial_requests.to_string(),
        })
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct OutputRate {
    pub output_tokens: String,
    pub interval_ms: String,
    pub valid_samples: String,
    pub missing_samples: String,
    pub not_applicable_samples: String,
    pub tokens_per_second: Option<Ratio>,
}
#[derive(Debug, Serialize)]
pub(crate) struct Ratio {
    pub numerator: String,
    pub denominator: String,
}
impl OutputRate {
    pub(super) fn from_domain(
        value: cyder_domain::statistics::quality::QualityOutputRate,
    ) -> Result<Self, SelfAccountError> {
        Ok(Self {
            output_tokens: value.output_tokens.to_string(),
            interval_ms: value.interval_ms.to_string(),
            valid_samples: value.valid_samples.to_string(),
            missing_samples: value.missing_samples.to_string(),
            not_applicable_samples: value.not_applicable_samples.to_string(),
            tokens_per_second: value
                .tokens_per_second()
                .map_err(|_| SelfAccountError::Unavailable)?
                .map(|r| Ratio {
                    numerator: r.numerator.to_string(),
                    denominator: r.denominator.to_string(),
                }),
        })
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum GroupIdentity {
    Physical { id: String },
    Logical { id: String },
    PhysicalDirect,
    Unknown,
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum OptionIdentity {
    Physical { id: String },
    Logical { id: String },
    ApiKey { id: String },
    Operation { operation: RequestOperation },
}

#[derive(Debug, Serialize)]
pub(crate) struct HistoricalOption {
    #[serde(flatten)]
    pub identity: OptionIdentity,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct OptionsPage {
    pub items: Vec<HistoricalOption>,
    pub total: i64,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Debug, Serialize)]
pub(crate) struct SelfStatisticsContext {
    pub preset: SelfStatisticsPreset,
    pub presets: [SelfStatisticsPreset; 6],
    pub timezone: String,
    pub as_of_ms: i64,
    pub range: StatisticsRange,
    pub kind: SelfStatisticsContextKind,
    pub max_points: usize,
    pub max_group_rows: usize,
    pub options: OptionsPage,
}

pub(super) fn context(
    plan: SelfStatisticsContextPlan,
    page: StatisticsSelfHistoryOptionsPage,
) -> SelfStatisticsContext {
    let items = page
        .items
        .into_iter()
        .map(|row| {
            let identity = match row.identity {
                StatisticsSelfOptionIdentity::Physical(id) => {
                    OptionIdentity::Physical { id: id.to_string() }
                }
                StatisticsSelfOptionIdentity::Logical(id) => {
                    OptionIdentity::Logical { id: id.to_string() }
                }
                StatisticsSelfOptionIdentity::ApiKey(id) => {
                    OptionIdentity::ApiKey { id: id.to_string() }
                }
                StatisticsSelfOptionIdentity::Operation(operation) => {
                    OptionIdentity::Operation { operation }
                }
            };
            HistoricalOption {
                identity,
                name: row.name,
            }
        })
        .collect();
    SelfStatisticsContext {
        preset: plan.input.preset,
        presets: SelfStatisticsPreset::ALL,
        timezone: plan.timezone.name().into(),
        as_of_ms: plan.as_of_ms,
        range: plan.range,
        kind: plan.input.kind,
        max_points: 1000,
        max_group_rows: 100,
        options: OptionsPage {
            items,
            total: page.total,
            limit: page.page.limit,
            offset: page.page.offset,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::{
        credit::AccountCurrency, statistics::self_statistics::SelfStatisticsWalletTotals,
    };

    #[test]
    fn wide_money_and_tokens_stay_strings_and_unknown_never_claims_complete_zero() {
        let mut total = cyder_domain::statistics::v22::PersonalTotalsV22 {
            wallet: SelfStatisticsWalletTotals {
                currency: Some(AccountCurrency::Usd),
                ..Default::default()
            },
            ..Default::default()
        };
        total.requests.success_count = 1;
        total.wallet.known_requests = 1;
        let zero = serde_json::json!({"wallet":Wallet::from_domain(total.wallet, 1).unwrap(),"tokens":{"input":TokenValue::from(total.usage.input_tokens)}});
        assert_eq!(zero["wallet"]["state"], "KNOWN");
        assert_eq!(zero["wallet"]["complete_debit_picos"], "0");
        total.wallet.known_debit_picos = 12_000_000_000_000_000_006;
        total.usage.input_tokens.known_sum = 12_000_000_000_000_000_002;
        total.usage.input_tokens.known_samples = 1;
        let wide = serde_json::json!({"wallet":Wallet::from_domain(total.wallet, 1).unwrap(),"tokens":{"input":TokenValue::from(total.usage.input_tokens)}});
        assert_eq!(wide["tokens"]["input"]["known_sum"], "12000000000000000002");
        assert_eq!(wide["wallet"]["known_debit_picos"], "12000000000000000006");
        assert_eq!(wide["wallet"]["known_debit"], "12000000.000000000006");
        total.wallet.partial_requests = 1;
        let partial = serde_json::json!({"wallet":Wallet::from_domain(total.wallet, 1).unwrap(),"tokens":{"input":TokenValue::from(total.usage.input_tokens)}});
        assert_eq!(partial["wallet"]["state"], "PARTIAL");
        assert!(partial["wallet"]["complete_debit_picos"].is_null());
        total.wallet.known_requests = 0;
        total.wallet.partial_requests = 0;
        total.wallet.unknown_requests = 1;
        total.wallet.known_debit_picos = 0;
        let unknown = serde_json::json!({"wallet":Wallet::from_domain(total.wallet, 1).unwrap(),"tokens":{"input":TokenValue::from(total.usage.input_tokens)}});
        assert_eq!(unknown["wallet"]["state"], "UNKNOWN");
        assert!(unknown["wallet"]["complete_debit_picos"].is_null());
    }
}
