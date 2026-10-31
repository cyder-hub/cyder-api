//! Saved V24 wallet prices follow frozen owner flags; reads never calculate money.
use super::super::SelfAccountError;
use cyder_database::query_v2::v24::{RequestDetailV24, RequestToolSummaryV24};
use cyder_domain::request_evidence::{
    v22::*,
    v24::{AccountingFlagsV24, FxUseV24, OwnerMoneyV24},
};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfBilling {
    #[serde(flatten)]
    pub primary: SelfBillingOwner,
    pub request_charge: Option<RequestChargeV22>,
    pub tools: Vec<SelfBillingTool>,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfBillingTool {
    pub tool_ordinal: i32,
    pub tool_kind: String,
    pub model_name: Option<String>,
    #[serde(flatten)]
    pub owner: SelfBillingOwner,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfBillingOwner {
    pub usage: Vec<UsageV22>,
    pub images: Vec<ImageV22>,
    pub pricing: Option<SelfWalletPricing>,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfWalletPricing {
    pub status: String,
    pub currency: Option<MoneyCurrencyV22>,
    // A before-adjustment subtotal is not stored as an authoritative fact.
    pub subtotal_before_picos: Option<String>,
    pub subtotal_after_picos: NonnegativeV22,
    pub usd_amount_picos: NonnegativeV22,
    pub adjustment_factor_ppm: Option<u32>,
    pub issues: Vec<PricingIssueV22>,
    pub wallet_settlement_status: String,
    pub wallet_currency: Option<String>,
    pub wallet_amount_picos: NonnegativeV22,
    pub fx: Option<SelfWalletFx>,
}
#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfWalletFx {
    pub numerator: String,
    pub denominator: String,
}
fn fx(
    detail: &RequestDetailV24,
    ordinal: Option<u32>,
    money: OwnerMoneyV24,
) -> Result<Option<SelfWalletFx>, SelfAccountError> {
    let Some(reference) = detail.billing.fx.iter().find(|r| {
        r.uses.iter().any(|u| {
            u.tool_ordinal == ordinal
                && matches!(
                    u.usage,
                    FxUseV24::PricingToUsd
                        | FxUseV24::UsdToWallet
                        | FxUseV24::PrimaryToWallet
                        | FxUseV24::ToolToWallet
                )
        })
    }) else {
        return Ok(None);
    };
    let fact = detail
        .history
        .fx
        .iter()
        .find(|fact| fact.id() == reference.fx_rate_fact_id.get())
        .ok_or(SelfAccountError::Unavailable)?;
    let source = match money.pricing_currency {
        Some(MoneyCurrencyV22::Usd) => "USD",
        Some(MoneyCurrencyV22::Cny) => "CNY",
        None => return Ok(None),
    };
    let target = match money.wallet_currency {
        Some(MoneyCurrencyV22::Usd) => "USD",
        Some(MoneyCurrencyV22::Cny) => "CNY",
        None => return Ok(None),
    };
    let source = cyder_domain::cost::rate_card::CurrencyCode::parse(source)
        .map_err(|_| SelfAccountError::Unavailable)?;
    let target = cyder_domain::cost::rate_card::CurrencyCode::parse(target)
        .map_err(|_| SelfAccountError::Unavailable)?;
    let ratio = fact
        .ratio_for(&source, &target)
        .map_err(|_| SelfAccountError::Unavailable)?;
    Ok(Some(SelfWalletFx {
        numerator: ratio.numerator().to_string(),
        denominator: ratio.denominator().to_string(),
    }))
}
fn pricing(
    detail: &RequestDetailV24,
    ordinal: Option<u32>,
    money: OwnerMoneyV24,
    status: &str,
    wallet_status: &str,
    factor: Option<u32>,
    issues: &[PricingIssueV22],
) -> Result<Option<SelfWalletPricing>, SelfAccountError> {
    if !money
        .accounting_flags
        .contains(AccountingFlagsV24::WALLET_REQUIRED)
    {
        return Ok(None);
    }
    Ok(Some(SelfWalletPricing {
        status: status.to_owned(),
        currency: money.pricing_currency,
        subtotal_before_picos: factor
            .is_none()
            .then(|| money.amount_picos.get().to_string()),
        subtotal_after_picos: money.amount_picos,
        usd_amount_picos: money.usd_amount_picos,
        adjustment_factor_ppm: factor,
        issues: issues.to_vec(),
        wallet_settlement_status: wallet_status.to_owned(),
        wallet_currency: detail.summary.data.wallet_currency_code.clone(),
        wallet_amount_picos: money.wallet_amount_picos,
        fx: fx(detail, ordinal, money)?,
    }))
}
pub(super) fn project(detail: &RequestDetailV24) -> Result<SelfBilling, SelfAccountError> {
    let data = &detail.summary.data;
    let primary_pricing = pricing(
        detail,
        None,
        data.money().map_err(|_| SelfAccountError::Unavailable)?,
        &data.primary_pricing_status,
        &data.primary_wallet_settlement_status,
        detail.billing.adjustment_factor_ppm,
        &detail.billing.issues,
    )?;
    let visible = primary_pricing.is_some();
    let primary = SelfBillingOwner::new(
        &detail.billing.usage,
        &detail.billing.images,
        primary_pricing,
    );
    let wallet = data
        .money()
        .map_err(|_| SelfAccountError::Unavailable)?
        .wallet_currency;
    let tools = detail
        .tools
        .iter()
        .map(|tool| {
            let t: &RequestToolSummaryV24 = &tool.summary;
            let pricing = pricing(
                detail,
                Some(t.tool_ordinal as u32),
                t.money(wallet).map_err(|_| SelfAccountError::Unavailable)?,
                &t.pricing_status,
                &t.wallet_settlement_status,
                tool.billing.adjustment_factor_ppm,
                &tool.billing.issues,
            )?;
            Ok(SelfBillingTool {
                tool_ordinal: t.tool_ordinal,
                tool_kind: t.tool_kind.clone(),
                model_name: t.model_name.clone(),
                owner: SelfBillingOwner::new(&tool.billing.usage, &tool.billing.images, pricing),
            })
        })
        .collect::<Result<_, SelfAccountError>>()?;
    Ok(SelfBilling {
        primary,
        request_charge: visible
            .then(|| detail.billing.request_charge.clone())
            .flatten(),
        tools,
    })
}
impl SelfBillingOwner {
    fn new(usage: &[UsageV22], images: &[ImageV22], pricing: Option<SelfWalletPricing>) -> Self {
        let mut usage = usage.to_vec();
        let mut images = images.to_vec();
        if pricing.is_none() {
            for item in &mut usage {
                item.price = None;
                item.issues.clear();
            }
            for image in &mut images {
                image.price = None;
                image.issues.clear();
            }
        }
        Self {
            usage,
            images,
            pricing,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn internal_prices_and_issues_are_removed_without_losing_observed_usage_or_image_specs() {
        let usage:UsageV22=serde_json::from_value(serde_json::json!({"measure":"TOKEN","direction":"OUTPUT","modality":"TEXT","cache_kind":"NOT_APPLICABLE","purpose":"STANDARD","quantity":"9007199254740999","source":"PROVIDER_REPORTED","price":{"unit_amount_picos":"100","amount_picos":"200"},"issues":[{"code":"MISSING_PRICE"}]})).unwrap();
        let image:ImageV22=serde_json::from_value(serde_json::json!({"result_id":"saved-image","result_class":"FINAL","source":"PROVIDER_RESPONSE","downstream_materialized":true,"spec":{"dimensions":{"width":1024,"height":1024,"source":"PROVIDER_REPORTED"}},"price":{"unit_amount_picos":"7","amount_picos":"7"}})).unwrap();
        let value = serde_json::to_value(SelfBillingOwner::new(&[usage], &[image], None)).unwrap();
        assert_eq!(value["usage"][0]["quantity"], "9007199254740999");
        assert_eq!(value["images"][0]["spec"]["dimensions"]["width"], 1024);
        assert!(value["usage"][0].get("price").is_none());
        assert!(value["usage"][0].get("issues").is_none());
        assert!(value["images"][0].get("price").is_none());
        assert!(value["pricing"].is_null());
    }
}
