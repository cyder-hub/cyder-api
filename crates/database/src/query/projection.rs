//! Request totals are accumulated without retaining tool arrays or reading JSON.
use super::{invalid, rows::*};
use crate::error::PersistenceError;
use cyder_domain::{
    cost::rating::request::aggregate_wallet_status,
    request_evidence::facts::*,
    statistics::request::{MoneyTotals, RequestUsageAccumulator},
    usage::owners::OwnerUsageSummary,
};
use serde::Serialize;

fn bits(value: i32) -> Result<u32, PersistenceError> {
    value.try_into().map_err(|_| invalid("negative flags"))
}
fn number(value: i64) -> Result<Nonnegative, PersistenceError> {
    Nonnegative::try_new(value).map_err(|_| invalid("negative owner quantity or money"))
}
fn currency(value: &Option<String>) -> Result<Option<MoneyCurrency>, PersistenceError> {
    value
        .as_deref()
        .map(|c| match c {
            "USD" => Ok(MoneyCurrency::Usd),
            "CNY" => Ok(MoneyCurrency::Cny),
            _ => Err(invalid("invalid saved currency")),
        })
        .transpose()
}
fn usage(flags: i32, values: [i64; 8], tool: bool) -> Result<OwnerUsageSummary, PersistenceError> {
    let mut usage = OwnerUsageSummary::default();
    usage.flags = UsageFlags::try_new(bits(flags)?).map_err(|_| invalid("invalid usage flags"))?;
    for (index, value) in values.into_iter().enumerate() {
        usage.values[index] = number(value)?;
    }
    usage
        .validate(tool)
        .map_err(|_| invalid("invalid saved owner usage"))?;
    Ok(usage)
}
fn money(
    p: Option<MoneyCurrency>,
    w: Option<MoneyCurrency>,
    amounts: [i64; 3],
    flags: i32,
) -> Result<OwnerMoney, PersistenceError> {
    let owner = OwnerMoney {
        pricing_currency: p,
        wallet_currency: w,
        amount_picos: number(amounts[0])?,
        wallet_amount_picos: number(amounts[1])?,
        usd_amount_picos: number(amounts[2])?,
        accounting_flags: AccountingFlags::try_new(bits(flags)?)
            .map_err(|_| invalid("invalid accounting flags"))?,
    };
    owner
        .validate()
        .map_err(|_| invalid("invalid saved owner money"))?;
    Ok(owner)
}
impl RequestDataSummary {
    pub fn usage(&self) -> Result<OwnerUsageSummary, PersistenceError> {
        usage(
            self.primary_usage_flags,
            [
                self.primary_token_lower_bound,
                self.primary_input_tokens,
                self.primary_output_tokens,
                self.primary_uncached_input_tokens,
                self.primary_cache_read_input_tokens,
                self.primary_cache_write_input_tokens,
                self.primary_input_images,
                self.primary_output_images,
            ],
            false,
        )
    }
    pub fn money(&self) -> Result<OwnerMoney, PersistenceError> {
        money(
            currency(&self.primary_pricing_currency_code)?,
            currency(&self.wallet_currency_code)?,
            [
                self.primary_amount_picos,
                self.primary_wallet_amount_picos,
                self.primary_usd_amount_picos,
            ],
            self.accounting_flags,
        )
    }
}
impl RequestToolSummary {
    pub fn usage(&self) -> Result<OwnerUsageSummary, PersistenceError> {
        let usage = usage(
            self.usage_flags,
            [
                self.token_lower_bound,
                self.input_tokens,
                self.output_tokens,
                self.uncached_input_tokens,
                self.cache_read_input_tokens,
                self.cache_write_input_tokens,
                self.input_images,
                self.output_images,
            ],
            true,
        )?;
        number(self.call_count)?;
        if !usage.flags.contains(UsageFlags::CALL_COUNT_KNOWN) && self.call_count != 0 {
            return Err(invalid("unknown tool call count is nonzero"));
        }
        Ok(usage)
    }
    pub fn money(
        &self,
        wallet_currency: Option<MoneyCurrency>,
    ) -> Result<OwnerMoney, PersistenceError> {
        money(
            currency(&self.pricing_currency_code)?,
            wallet_currency,
            [
                self.amount_picos,
                self.wallet_amount_picos,
                self.usd_amount_picos,
            ],
            self.accounting_flags,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestCurrencyAmount {
    pub currency: MoneyCurrency,
    pub amount_picos: String,
    pub usd_amount_picos: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RequestMoneyTotals {
    pub pricing: Vec<RequestCurrencyAmount>,
    pub cost: Vec<RequestCurrencyAmount>,
    pub wallet: Vec<RequestCurrencyAmount>,
}
impl From<MoneyTotals> for RequestMoneyTotals {
    fn from(value: MoneyTotals) -> Self {
        let project = |m: std::collections::BTreeMap<
            MoneyCurrency,
            cyder_domain::statistics::request::CurrencyAmount,
        >| {
            m.into_iter()
                .map(|(currency, a)| RequestCurrencyAmount {
                    currency,
                    amount_picos: a.original_picos.to_string(),
                    usd_amount_picos: a.usd_picos.to_string(),
                })
                .collect()
        };
        Self {
            pricing: project(value.pricing),
            cost: project(value.cost),
            wallet: project(value.wallet),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestUsageSummary {
    pub status: Option<UsageStatus>,
    pub known_token_lower_bound: Option<String>,
    pub known_input_tokens: Option<String>,
    pub known_output_tokens: Option<String>,
    pub known_uncached_input_tokens: Option<String>,
    pub known_cache_read_input_tokens: Option<String>,
    pub known_cache_write_input_tokens: Option<String>,
    pub known_input_images: Option<String>,
    pub known_output_images: Option<String>,
    pub primary_output_tokens: Option<Nonnegative>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestTotals {
    pub usage: RequestUsageSummary,
    pub money: RequestMoneyTotals,
    pub pricing_status: PricingStatus,
    pub cost_status: PricingStatus,
    pub wallet_settlement_status: WalletSettlementStatus,
    pub wallet_amount_picos: Nonnegative,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestDiagnosticActor {
    #[serde(serialize_with = "super::rows::exact")]
    pub user_id: i64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestSummary {
    #[serde(flatten)]
    pub record: RequestRoot,
    #[serde(flatten)]
    pub data: RequestDataSummary,
    #[serde(flatten)]
    pub display: RequestDisplay,
    pub diagnostic_actor: Option<RequestDiagnosticActor>,
    pub tool_count: u64,
    pub totals: RequestTotals,
}

#[derive(Default)]
struct PricingStatuses {
    rated: bool,
    partial: bool,
    unknown: bool,
    failed: bool,
}
impl PricingStatuses {
    fn observe(&mut self, status: &str) -> Result<(), PersistenceError> {
        match status {
            "RATED" => self.rated = true,
            "PARTIALLY_RATED" => self.partial = true,
            "UNRATED" => self.unknown = true,
            "RATING_FAILED" => self.failed = true,
            "NOT_BILLABLE" => {}
            _ => return Err(invalid("invalid pricing status")),
        }
        Ok(())
    }
    fn finish(self) -> PricingStatus {
        if self.partial || self.rated && (self.unknown || self.failed) {
            PricingStatus::PartiallyRated
        } else if self.failed {
            PricingStatus::RatingFailed
        } else if self.unknown {
            PricingStatus::Unrated
        } else if self.rated {
            PricingStatus::Rated
        } else {
            PricingStatus::NotBillable
        }
    }
}
#[derive(Default)]
pub(crate) struct RequestAccumulator {
    money: MoneyTotals,
    usage: RequestUsageAccumulator,
    pricing: PricingStatuses,
    cost: PricingStatuses,
    wallet: [bool; 4],
    wallet_required: bool,
    wallet_amount: i64,
    tool_count: u64,
    system_diagnostic: bool,
}
impl RequestAccumulator {
    pub fn new(row: &RequestRow) -> Result<Self, PersistenceError> {
        let fact = serde_json::from_value::<RequestRecordFact>(
            serde_json::to_value(&row.record).map_err(|_| invalid("root encoding"))?,
        )
        .map_err(|_| invalid("invalid closed root columns"))?;
        let system_diagnostic = matches!(
            fact.owner().map_err(|_| invalid("invalid request owner"))?,
            RequestFactOwner::DiagnosticActor { .. }
        );
        if row.display.api_key_mask.is_some() != !system_diagnostic
            || row.display.api_key_name.is_some() != !system_diagnostic
        {
            return Err(invalid("missing historical consumer association"));
        }
        for status in [
            &row.data.request_transform_status,
            &row.data.response_transform_status,
        ] {
            serde_json::from_value::<TransformStatus>(serde_json::Value::String(status.clone()))
                .map_err(|_| invalid("unsupported transform status"))?;
        }
        if row.record.model_id.is_some() != row.record.model_version_id.is_some()
            || row.record.logical_model_id.is_some()
                != row.record.logical_model_version_id.is_some()
            || row.record.provider_id.is_some() != row.record.provider_version_id.is_some()
            || row.record.model_version_id.is_some() && row.display.physical_model_name.is_none()
            || row.record.logical_model_version_id.is_some()
                && row.display.logical_model_name.is_none()
            || row.record.provider_version_id.is_some() && row.display.channel_type.is_none()
            || row.record.provider_credential_id.is_some()
                && row.display.provider_credential_mask.is_none()
        {
            return Err(invalid("missing historical identity association"));
        }
        let mut result = Self {
            system_diagnostic,
            ..Self::default()
        };
        result.observe(
            row.data.usage()?,
            row.data.money()?,
            &row.data.primary_pricing_status,
            &row.data.primary_cost_status,
            &row.data.primary_wallet_settlement_status,
            row.data.pricing_flags,
        )?;
        Ok(result)
    }
    fn observe(
        &mut self,
        usage: OwnerUsageSummary,
        money: OwnerMoney,
        pricing: &str,
        cost: &str,
        wallet: &str,
        flags: i32,
    ) -> Result<(), PersistenceError> {
        PricingFlags::try_new(bits(flags)?).map_err(|_| invalid("invalid pricing flags"))?;
        let known_zero = self.system_diagnostic && matches!(pricing, "RATED" | "PARTIALLY_RATED");
        self.money
            .observe_with_currency(money, known_zero)
            .map_err(|_| invalid("owner money total overflow"))?;
        self.usage
            .observe(usage)
            .map_err(|_| invalid("owner usage total overflow"))?;
        self.wallet_amount = self
            .wallet_amount
            .checked_add(money.wallet_amount_picos.get())
            .ok_or_else(|| invalid("request debit exceeds ledger range"))?;
        self.wallet_required |= money
            .accounting_flags
            .contains(AccountingFlags::WALLET_REQUIRED);
        self.pricing.observe(pricing)?;
        self.cost.observe(cost)?;
        let index = match wallet {
            "NOT_REQUIRED" => 0,
            "SETTLED" => 1,
            "PARTIALLY_SETTLED" => 2,
            "UNSETTLED" => 3,
            _ => return Err(invalid("invalid wallet status")),
        };
        self.wallet[index] = true;
        Ok(())
    }
    pub fn observe_tool(
        &mut self,
        parent: &RequestRow,
        tool: &RequestToolSummary,
    ) -> Result<(), PersistenceError> {
        if tool.request_record_id != parent.record.record_id
            || tool.tool_ordinal < 0
            || parent.record.upstream_request_sent_after_ms.is_none()
        {
            return Err(invalid("tool parent or ordinal"));
        }
        match tool.tool_kind.as_str() {
            "IMAGE_MODEL" | "ADVISOR_MODEL" if tool.model_version_id.is_some() => {}
            "SEARCH" => {}
            _ => return Err(invalid("tool kind or model")),
        }
        if tool.model_version_id.is_some() && tool.model_id.is_none()
            || tool.provider_id != parent.record.provider_id
        {
            return Err(invalid("tool historical owner"));
        }
        self.observe(
            tool.usage()?,
            tool.money(currency(&parent.data.wallet_currency_code)?)?,
            &tool.pricing_status,
            &tool.cost_status,
            &tool.wallet_settlement_status,
            tool.pricing_flags,
        )?;
        self.tool_count = self
            .tool_count
            .checked_add(1)
            .ok_or_else(|| invalid("tool count overflow"))?;
        Ok(())
    }
    pub fn finish(self, row: RequestRow) -> Result<RequestSummary, PersistenceError> {
        let debit = self.wallet_amount;
        if debit == 0 && row.integrity.debit_amount_picos.is_some()
            || debit > 0
                && (Some(-debit) != row.integrity.debit_amount_picos
                    || row.integrity.debit_user_id != Some(row.record.user_id)
                    || row.data.wallet_currency_code.is_none())
        {
            return Err(invalid("request debit disagrees with posted User ledger"));
        }
        let states = [
            WalletSettlementStatus::NotRequired,
            WalletSettlementStatus::Settled,
            WalletSettlementStatus::PartiallySettled,
            WalletSettlementStatus::Unsettled,
        ];
        let wallet_status = aggregate_wallet_status(
            states
                .into_iter()
                .enumerate()
                .filter(|(i, _)| self.wallet[*i])
                .map(|(_, s)| s),
        );
        if self.system_diagnostic
            && (self.wallet_required
                || wallet_status != WalletSettlementStatus::NotRequired
                || row.data.wallet_currency_code.is_some()
                || row.integrity.account_currency.is_some())
        {
            return Err(invalid(
                "diagnostic actor cannot carry consumer wallet facts",
            ));
        }
        if (debit > 0 || self.wallet_required)
            && row.data.wallet_currency_code.is_some()
            && row.data.wallet_currency_code != row.integrity.account_currency
        {
            return Err(invalid(
                "request wallet currency disagrees with User wallet",
            ));
        }
        let status = row.data.usage()?.flags;
        let totals = self.usage.finish();
        let q = |i: usize| {
            (totals.quantities[i].known_samples > 0)
                .then(|| totals.quantities[i].known_sum.to_string())
        };
        let usage = RequestUsageSummary {
            status: status.request_status(),
            known_token_lower_bound: q(0),
            known_input_tokens: q(1),
            known_output_tokens: q(2),
            known_uncached_input_tokens: q(3),
            known_cache_read_input_tokens: q(4),
            known_cache_write_input_tokens: q(5),
            known_input_images: q(6),
            known_output_images: q(7),
            primary_output_tokens: status
                .contains(UsageFlags::SPEED_OUTPUT_COMPLETE)
                .then(|| number(row.data.primary_output_tokens))
                .transpose()?,
        };
        let diagnostic_actor = (row.record.request_source
            == RequestSource::AdminDiagnostic.as_str())
        .then(|| RequestDiagnosticActor {
            user_id: row.record.user_id,
            name: row.display.user_name.clone(),
        });
        Ok(RequestSummary {
            record: row.record,
            data: row.data,
            display: row.display,
            diagnostic_actor,
            tool_count: self.tool_count,
            totals: RequestTotals {
                usage,
                money: self.money.into(),
                pricing_status: self.pricing.finish(),
                cost_status: self.cost.finish(),
                wallet_settlement_status: wallet_status,
                wallet_amount_picos: number(debit)?,
            },
        })
    }
}
