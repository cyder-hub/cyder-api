//! Unified saved usage with prices visible only for wallet-participating owners.
use super::super::SelfAccountError;
use cyder_database::query_v2::v22::{HistoricalOwnerV22, RequestDetailV22};
use cyder_domain::request_evidence::v22::*;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfBilling {
    #[serde(flatten)]
    pub primary: SelfBillingOwner,
    pub request_charge: Option<RequestChargeV22>,
    pub tool: Option<SelfBillingOwner>,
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
    #[serde(flatten)]
    pub amounts: SavedPriceAmountsV22,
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

pub(super) fn project(detail: &RequestDetailV22) -> Result<SelfBilling, SelfAccountError> {
    let (primary_amounts, tool_amounts) = detail
        .pricing_amounts()
        .map_err(|_| SelfAccountError::Unavailable)?;
    let summary = &detail.summary;
    let tool_debit = detail
        .billing
        .tool
        .as_ref()
        .and_then(|tool| tool.wallet_amount_picos)
        .map_or(0, NonnegativeV22::get);
    let primary_debit = summary
        .data
        .wallet_amount_picos
        .checked_sub(tool_debit)
        .filter(|amount| *amount >= 0)
        .ok_or(SelfAccountError::Unavailable)?;
    let fx = |usage: FxUseV22,
              currency: Option<MoneyCurrencyV22>|
     -> Result<Option<SelfWalletFx>, SelfAccountError> {
        let Some(reference) = detail.billing.fx.iter().find(|r| r.uses.contains(&usage)) else {
            return Ok(None);
        };
        let fact = detail
            .history
            .fx
            .iter()
            .find(|fact| fact.id() == reference.fx_rate_fact_id.get())
            .ok_or(SelfAccountError::Unavailable)?;
        let source = match currency {
            Some(MoneyCurrencyV22::Usd) => "USD",
            Some(MoneyCurrencyV22::Cny) => "CNY",
            None => return Err(SelfAccountError::Unavailable),
        };
        let target = summary
            .data
            .wallet_currency_code
            .as_deref()
            .ok_or(SelfAccountError::Unavailable)?;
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
    };
    let primary_visible = wallet_visible(detail.history.primary.as_ref());
    let primary = SelfBillingOwner::new(
        &detail.billing.usage,
        &detail.billing.images,
        if primary_visible {
            let currency = detail
                .history
                .primary
                .as_ref()
                .and_then(|owner| owner.currency);
            Some(SelfWalletPricing {
                status: summary
                    .tool
                    .primary_pricing_status
                    .as_ref()
                    .unwrap_or(&summary.data.pricing_status)
                    .clone(),
                currency,
                amounts: primary_amounts,
                adjustment_factor_ppm: detail.billing.adjustment_factor_ppm,
                issues: detail.billing.issues.clone(),
                wallet_settlement_status: summary
                    .tool
                    .primary_wallet_settlement_status
                    .as_ref()
                    .unwrap_or(&summary.data.wallet_settlement_status)
                    .clone(),
                wallet_currency: summary.data.wallet_currency_code.clone(),
                wallet_amount_picos: NonnegativeV22::try_new(primary_debit)
                    .map_err(|_| SelfAccountError::Unavailable)?,
                fx: fx(FxUseV22::PrimaryToWallet, currency)?,
            })
        } else {
            None
        },
    );
    let tool = detail
        .billing
        .tool
        .as_ref()
        .map(|tool| -> Result<SelfBillingOwner, SelfAccountError> {
            let visible = wallet_visible(detail.history.tool.as_ref());
            let pricing = if visible {
                let currency = detail
                    .history
                    .tool
                    .as_ref()
                    .and_then(|owner| owner.currency);
                Some(SelfWalletPricing {
                    status: summary
                        .tool
                        .tool_pricing_status
                        .clone()
                        .ok_or(SelfAccountError::Unavailable)?,
                    currency,
                    amounts: tool_amounts.clone().ok_or(SelfAccountError::Unavailable)?,
                    adjustment_factor_ppm: tool.adjustment_factor_ppm,
                    issues: tool.issues.clone(),
                    wallet_settlement_status: summary
                        .tool
                        .tool_wallet_settlement_status
                        .clone()
                        .ok_or(SelfAccountError::Unavailable)?,
                    wallet_currency: summary.data.wallet_currency_code.clone(),
                    wallet_amount_picos: NonnegativeV22::try_new(tool_debit)
                        .map_err(|_| SelfAccountError::Unavailable)?,
                    fx: fx(FxUseV22::ToolToWallet, currency)?,
                })
            } else {
                None
            };
            Ok(SelfBillingOwner::new(&tool.usage, &tool.images, pricing))
        })
        .transpose()?;
    Ok(SelfBilling {
        primary,
        request_charge: primary_visible
            .then(|| detail.billing.request_charge.clone())
            .flatten(),
        tool,
    })
}
fn wallet_visible(owner: Option<&HistoricalOwnerV22>) -> bool {
    owner.is_some_and(|owner| owner.accounting_mode.requires_wallet())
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
