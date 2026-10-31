//! Request totals are accumulated without retaining tool arrays or reading JSON.
use super::{invalid, rows::*};
use crate::error::PersistenceError;
use cyder_domain::{
    cost::rating::v24::aggregate_wallet_status_v24,
    request_evidence::{v22::*, v24::*},
    statistics::v24::{MoneyTotalsV24, RequestUsageAccumulatorV24},
    usage::v24::OwnerUsageSummaryV24,
};
use serde::Serialize;

fn bits(value: i32) -> Result<u32, PersistenceError> {
    value.try_into().map_err(|_| invalid("negative flags"))
}
fn number(value: i64) -> Result<NonnegativeV22, PersistenceError> {
    NonnegativeV22::try_new(value).map_err(|_| invalid("negative owner quantity or money"))
}
fn currency(value: &Option<String>) -> Result<Option<MoneyCurrencyV22>, PersistenceError> {
    value
        .as_deref()
        .map(|c| match c {
            "USD" => Ok(MoneyCurrencyV22::Usd),
            "CNY" => Ok(MoneyCurrencyV22::Cny),
            _ => Err(invalid("invalid saved currency")),
        })
        .transpose()
}
fn usage(
    flags: i32,
    values: [i64; 8],
    tool: bool,
) -> Result<OwnerUsageSummaryV24, PersistenceError> {
    let mut usage = OwnerUsageSummaryV24::default();
    usage.flags =
        UsageFlagsV24::try_new(bits(flags)?).map_err(|_| invalid("invalid usage flags"))?;
    for (index, value) in values.into_iter().enumerate() {
        usage.values[index] = number(value)?;
    }
    usage
        .validate(tool)
        .map_err(|_| invalid("invalid saved owner usage"))?;
    Ok(usage)
}
fn money(
    p: Option<MoneyCurrencyV22>,
    w: Option<MoneyCurrencyV22>,
    amounts: [i64; 3],
    flags: i32,
) -> Result<OwnerMoneyV24, PersistenceError> {
    let owner = OwnerMoneyV24 {
        pricing_currency: p,
        wallet_currency: w,
        amount_picos: number(amounts[0])?,
        wallet_amount_picos: number(amounts[1])?,
        usd_amount_picos: number(amounts[2])?,
        accounting_flags: AccountingFlagsV24::try_new(bits(flags)?)
            .map_err(|_| invalid("invalid accounting flags"))?,
    };
    owner
        .validate()
        .map_err(|_| invalid("invalid saved owner money"))?;
    Ok(owner)
}
impl RequestDataSummaryV24 {
    pub fn usage(&self) -> Result<OwnerUsageSummaryV24, PersistenceError> {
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
    pub fn money(&self) -> Result<OwnerMoneyV24, PersistenceError> {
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
impl RequestToolSummaryV24 {
    pub fn usage(&self) -> Result<OwnerUsageSummaryV24, PersistenceError> {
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
        if !usage.flags.contains(UsageFlagsV24::CALL_COUNT_KNOWN) && self.call_count != 0 {
            return Err(invalid("unknown tool call count is nonzero"));
        }
        Ok(usage)
    }
    pub fn money(
        &self,
        wallet_currency: Option<MoneyCurrencyV22>,
    ) -> Result<OwnerMoneyV24, PersistenceError> {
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
pub struct RequestCurrencyAmountV24 {
    pub currency: MoneyCurrencyV22,
    pub amount_picos: String,
    pub usd_amount_picos: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct RequestMoneyTotalsV24 {
    pub pricing: Vec<RequestCurrencyAmountV24>,
    pub cost: Vec<RequestCurrencyAmountV24>,
    pub wallet: Vec<RequestCurrencyAmountV24>,
}
impl From<MoneyTotalsV24> for RequestMoneyTotalsV24 {
    fn from(value: MoneyTotalsV24) -> Self {
        let project = |m: std::collections::BTreeMap<
            MoneyCurrencyV22,
            cyder_domain::statistics::v24::CurrencyAmountV24,
        >| {
            m.into_iter()
                .map(|(currency, a)| RequestCurrencyAmountV24 {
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
pub struct RequestUsageSummaryV24 {
    pub status: Option<UsageStatusV22>,
    pub known_token_lower_bound: Option<String>,
    pub known_input_tokens: Option<String>,
    pub known_output_tokens: Option<String>,
    pub known_uncached_input_tokens: Option<String>,
    pub known_cache_read_input_tokens: Option<String>,
    pub known_cache_write_input_tokens: Option<String>,
    pub known_input_images: Option<String>,
    pub known_output_images: Option<String>,
    pub primary_output_tokens: Option<NonnegativeV22>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestTotalsV24 {
    pub usage: RequestUsageSummaryV24,
    pub money: RequestMoneyTotalsV24,
    pub pricing_status: PricingStatusV22,
    pub cost_status: PricingStatusV22,
    pub wallet_settlement_status: WalletSettlementStatusV22,
    pub wallet_amount_picos: NonnegativeV22,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RequestSummaryV24 {
    #[serde(flatten)]
    pub record: RequestRootV24,
    #[serde(flatten)]
    pub data: RequestDataSummaryV24,
    #[serde(flatten)]
    pub display: RequestDisplayV24,
    pub tool_count: u64,
    pub totals: RequestTotalsV24,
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
    fn finish(self) -> PricingStatusV22 {
        if self.partial || self.rated && (self.unknown || self.failed) {
            PricingStatusV22::PartiallyRated
        } else if self.failed {
            PricingStatusV22::RatingFailed
        } else if self.unknown {
            PricingStatusV22::Unrated
        } else if self.rated {
            PricingStatusV22::Rated
        } else {
            PricingStatusV22::NotBillable
        }
    }
}
#[derive(Default)]
pub(crate) struct RequestAccumulatorV24 {
    money: MoneyTotalsV24,
    usage: RequestUsageAccumulatorV24,
    pricing: PricingStatuses,
    cost: PricingStatuses,
    wallet: [bool; 4],
    wallet_required: bool,
    wallet_amount: i64,
    tool_count: u64,
}
impl RequestAccumulatorV24 {
    pub fn new(row: &RequestRowV24) -> Result<Self, PersistenceError> {
        if row.data.record_format_version != 24 {
            return Err(invalid("unsupported record format"));
        }
        serde_json::from_value::<RequestRecordV24>(
            serde_json::to_value(&row.record).map_err(|_| invalid("root encoding"))?,
        )
        .map_err(|_| invalid("invalid closed root columns"))?;
        for status in [
            &row.data.request_transform_status,
            &row.data.response_transform_status,
        ] {
            serde_json::from_value::<TransformStatusV23>(serde_json::Value::String(status.clone()))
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
        let mut result = Self::default();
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
        usage: OwnerUsageSummaryV24,
        money: OwnerMoneyV24,
        pricing: &str,
        cost: &str,
        wallet: &str,
        flags: i32,
    ) -> Result<(), PersistenceError> {
        PricingFlagsV24::try_new(bits(flags)?).map_err(|_| invalid("invalid pricing flags"))?;
        self.money
            .observe(money)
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
            .contains(AccountingFlagsV24::WALLET_REQUIRED);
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
        parent: &RequestRowV24,
        tool: &RequestToolSummaryV24,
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
    pub fn finish(self, row: RequestRowV24) -> Result<RequestSummaryV24, PersistenceError> {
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
            WalletSettlementStatusV22::NotRequired,
            WalletSettlementStatusV22::Settled,
            WalletSettlementStatusV22::PartiallySettled,
            WalletSettlementStatusV22::Unsettled,
        ];
        let wallet_status = aggregate_wallet_status_v24(
            states
                .into_iter()
                .enumerate()
                .filter(|(i, _)| self.wallet[*i])
                .map(|(_, s)| s),
        );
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
        let usage = RequestUsageSummaryV24 {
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
                .contains(UsageFlagsV24::SPEED_OUTPUT_COMPLETE)
                .then(|| number(row.data.primary_output_tokens))
                .transpose()?,
        };
        Ok(RequestSummaryV24 {
            record: row.record,
            data: row.data,
            display: row.display,
            tool_count: self.tool_count,
            totals: RequestTotalsV24 {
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
