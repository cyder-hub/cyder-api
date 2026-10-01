//! Safe explanations of frozen wallet-participating components. These amounts
//! are calculation evidence; only summary.consumption is an actual ledger debit.
use cyder_database::query_v2::UserWalletPricingComponentV1;
use cyder_domain::cost::rating::v4::apply_pricing_adjustment;
use cyder_domain::{credit::format_picos_decimal, fx::FxRatio};
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfWalletPricingComponent {
    pub component_ordinal: i64,
    pub scene: String,
    pub currency: Option<String>,
    pub lines: Vec<SelfWalletPricingLine>,
    pub subtotal_before_adjustment: Option<String>,
    pub subtotal_after_adjustment: Option<String>,
    pub adjustment_factor_ppm: Option<i64>,
    pub settlement: Option<SelfWalletPricingSettlement>,
    pub explanation_state: &'static str,
    pub explanation_reason: Option<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfWalletPricingLine {
    pub selector_kind: String,
    pub measure: Option<String>,
    pub direction: Option<String>,
    pub modality: Option<String>,
    pub cache_kind: Option<String>,
    pub purpose: Option<String>,
    pub quantity: i64,
    pub pricing_quantity: i64,
    pub unit_amount: String,
    pub amount: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SelfWalletPricingSettlement {
    pub status: Option<String>,
    pub source_currency: Option<String>,
    pub source_amount: Option<String>,
    pub wallet_currency: Option<String>,
    pub converted_amount: Option<String>,
    pub fx_numerator: Option<String>,
    pub fx_denominator: Option<String>,
}

pub(super) fn project(component: UserWalletPricingComponentV1) -> SelfWalletPricingComponent {
    let (explanation_state, explanation_reason) = explanation(&component);
    let settlement = component
        .settlement_status
        .as_ref()
        .map(|_| SelfWalletPricingSettlement {
            status: component.settlement_status.clone(),
            source_currency: component.settlement_source_currency,
            source_amount: component.settlement_source_picos.map(format_picos_decimal),
            wallet_currency: component.wallet_currency,
            converted_amount: component.converted_picos.map(format_picos_decimal),
            fx_numerator: component.fx_numerator.map(|n| n.to_string()),
            fx_denominator: component.fx_denominator.map(|n| n.to_string()),
        });
    SelfWalletPricingComponent {
        component_ordinal: component.component_ordinal,
        scene: component.scene,
        currency: component.currency,
        lines: component
            .lines
            .into_iter()
            .map(|line| SelfWalletPricingLine {
                selector_kind: line.selector_kind,
                measure: line.measure,
                direction: line.direction,
                modality: line.modality,
                cache_kind: line.cache_kind,
                purpose: line.purpose,
                quantity: line.quantity,
                pricing_quantity: line.pricing_quantity,
                unit_amount: format_picos_decimal(line.unit_amount_picos),
                amount: format_picos_decimal(line.amount_picos),
            })
            .collect(),
        subtotal_before_adjustment: component.subtotal_before_picos.map(format_picos_decimal),
        subtotal_after_adjustment: component.subtotal_after_picos.map(format_picos_decimal),
        adjustment_factor_ppm: component.adjustment_factor_ppm,
        settlement,
        explanation_state,
        explanation_reason,
    }
}

fn explanation(c: &UserWalletPricingComponentV1) -> (&'static str, Option<&'static str>) {
    let inconsistent = c
        .currency
        .as_ref()
        .zip(c.settlement_source_currency.as_ref())
        .is_some_and(|(a, b)| a != b)
        || c.subtotal_after_picos
            .zip(c.settlement_source_picos)
            .is_some_and(|(a, b)| a != b)
        || c.adjustment_factor_ppm
            .is_some_and(|factor| !(0..=10_000_000).contains(&factor))
        || match (
            c.subtotal_before_picos,
            c.subtotal_after_picos,
            c.adjustment_factor_ppm,
        ) {
            (Some(before), Some(after), Some(factor)) => {
                apply_pricing_adjustment(before, factor).ok() != Some(after)
            }
            _ => false,
        }
        || [
            c.subtotal_before_picos,
            c.subtotal_after_picos,
            c.settlement_source_picos,
            c.converted_picos,
        ]
        .iter()
        .any(|amount| amount.is_some_and(|amount| amount < 0))
        || match (
            c.fx_numerator,
            c.fx_denominator,
            c.settlement_source_picos,
            c.converted_picos,
        ) {
            (Some(n), Some(d), Some(source), Some(converted)) => {
                FxRatio::try_new(n, d)
                    .and_then(|ratio| ratio.convert_picos(source))
                    .ok()
                    != Some(converted)
            }
            (Some(n), Some(d), _, _) => FxRatio::try_new(n, d).is_err(),
            _ => false,
        };
    if inconsistent {
        return ("PARTIAL", Some("EVIDENCE_INCONSISTENT"));
    }
    if c.subtotal_before_picos.is_none() && c.subtotal_after_picos.is_none() && c.lines.is_empty() {
        return ("UNKNOWN", Some("PRICE_EVIDENCE_UNAVAILABLE"));
    }
    if c.rating_status != "RATED"
        || c.currency.is_none()
        || c.subtotal_before_picos.is_none()
        || c.subtotal_after_picos.is_none()
    {
        return ("PARTIAL", Some("PRICE_EVIDENCE_PARTIAL"));
    }
    if c.settlement_status.as_deref() != Some("SETTLED")
        || c.settlement_issue.is_some()
        || c.settlement_source_currency.is_none()
        || c.settlement_source_picos.is_none()
        || c.wallet_currency.is_none()
        || c.converted_picos.is_none()
    {
        return ("PARTIAL", Some("SETTLEMENT_EVIDENCE_PARTIAL"));
    }
    if c.fx_numerator.is_none() || c.fx_denominator.is_none() {
        return ("PARTIAL", Some("FX_EVIDENCE_UNAVAILABLE"));
    }
    ("COMPLETE", None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete() -> UserWalletPricingComponentV1 {
        UserWalletPricingComponentV1 {
            component_ordinal: 1,
            scene: "HOSTED_IMAGE_TOOL".into(),
            rating_status: "RATED".into(),
            currency: Some("CNY".into()),
            subtotal_before_picos: Some(700),
            subtotal_after_picos: Some(700),
            adjustment_factor_ppm: None,
            settlement_status: Some("SETTLED".into()),
            settlement_source_currency: Some("CNY".into()),
            settlement_source_picos: Some(700),
            wallet_currency: Some("USD".into()),
            converted_picos: Some(100),
            fx_numerator: Some(1),
            fx_denominator: Some(7),
            settlement_issue: None,
            lines: vec![],
        }
    }

    #[test]
    fn frozen_wallet_explanation_preserves_exact_amounts_without_attribution_or_ledger_ids() {
        let serialized = serde_json::to_value(project(complete())).unwrap();
        assert_eq!(serialized["explanation_state"], "COMPLETE");
        assert_eq!(serialized["subtotal_after_adjustment"], "0.0000000007");
        assert_eq!(serialized["settlement"]["converted_amount"], "0.0000000001");
        assert_eq!(serialized["settlement"]["fx_denominator"], "7");
        assert!(serialized["adjustment_factor_ppm"].is_null());
        for key in [
            "cost_attribution",
            "valuation_amount",
            "account_id",
            "fx_rate_fact_id",
            "billing_mode",
        ] {
            assert!(!serialized.to_string().contains(key));
        }
    }

    #[test]
    fn zero_missing_fx_partial_settlement_and_inconsistent_evidence_are_distinct() {
        let mut c = complete();
        c.subtotal_before_picos = Some(0);
        c.subtotal_after_picos = Some(0);
        c.settlement_source_picos = Some(0);
        c.converted_picos = Some(0);
        assert_eq!(
            project(c.clone()).subtotal_after_adjustment.as_deref(),
            Some("0")
        );
        assert_eq!(explanation(&c), ("COMPLETE", None));
        c.fx_numerator = None;
        c.fx_denominator = None;
        assert_eq!(
            explanation(&c),
            ("PARTIAL", Some("FX_EVIDENCE_UNAVAILABLE"))
        );
        let view = project(c);
        assert_eq!(view.settlement.unwrap().fx_numerator, None);
        let mut c = complete();
        c.settlement_status = Some("PARTIALLY_SETTLED".into());
        assert_eq!(
            explanation(&c),
            ("PARTIAL", Some("SETTLEMENT_EVIDENCE_PARTIAL"))
        );
        for field in ["currency", "amount", "fx", "factor", "adjustment"] {
            let mut c = complete();
            match field {
                "currency" => c.settlement_source_currency = Some("USD".into()),
                "amount" => c.settlement_source_picos = Some(600),
                "fx" => c.converted_picos = Some(90),
                "factor" => c.adjustment_factor_ppm = Some(-1),
                "adjustment" => c.adjustment_factor_ppm = Some(900_000),
                _ => unreachable!(),
            }
            assert_eq!(
                explanation(&c),
                ("PARTIAL", Some("EVIDENCE_INCONSISTENT")),
                "{field}"
            );
            assert!(project(c).subtotal_before_adjustment.is_some());
        }
        let mut c = complete();
        c.rating_status = "UNRATED".into();
        c.subtotal_before_picos = None;
        c.subtotal_after_picos = None;
        c.settlement_source_picos = None;
        c.converted_picos = None;
        assert_eq!(
            explanation(&c),
            ("UNKNOWN", Some("PRICE_EVIDENCE_UNAVAILABLE"))
        );
    }
}
