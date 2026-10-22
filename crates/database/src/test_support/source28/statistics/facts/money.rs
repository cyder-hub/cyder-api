use cyder_domain::{
    cost::{
        accounting::{CostAttribution, RetainedAccountingPolicy},
        rate_card::CurrencyCode,
    },
    credit::{AccountCurrency, CreditSettlementStatus},
    statistics::{operations::*, self_statistics::SelfStatisticsWalletObservation},
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Binary, Nullable, Text},
};
use serde::Serialize;

use super::{PersistenceError, integrity};

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub(in crate::source28_statistics) struct UsdRow {
    #[diesel(sql_type = Text)]
    pub amount_kind: String,
    #[diesel(sql_type = BigInt)]
    pub component_ordinal: i64,
    #[diesel(sql_type = Nullable<Text>)]
    pub source_currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub source_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub usd_amount_picos: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub(in crate::source28_statistics) struct AppendRow {
    #[diesel(sql_type = Text)]
    pub amount_kind: String,
    #[diesel(sql_type = Binary)]
    pub fingerprint: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub(in crate::source28_statistics) struct IssueRow {
    #[diesel(sql_type = Nullable<BigInt>)]
    pub component_ordinal: Option<i64>,
    #[diesel(sql_type = Text)]
    pub code: String,
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub(in crate::source28_statistics) struct WalletRow {
    #[diesel(sql_type = Text)]
    pub status: String,
    #[diesel(sql_type = BigInt)]
    pub api_key_id: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub account_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub account_user_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    pub account_currency: Option<String>,
    #[diesel(sql_type = Nullable<Text>)]
    pub currency: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub amount: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub debit_account_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    pub debit_currency: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub debit_amount: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wallet_requires_one_verified_owner_currency_allocation_and_actual_debit() {
        let header = WalletRow {
            status: "SETTLED".into(),
            api_key_id: 1,
            account_id: Some(3),
            account_user_id: Some(4),
            account_currency: Some("USD".into()),
            currency: Some("USD".into()),
            amount: Some(10),
            debit_account_id: Some(3),
            debit_currency: Some("USD".into()),
            debit_amount: Some(-10),
        };
        let allocation = [AllocationRow {
            component_ordinal: 0,
            currency: Some("USD".into()),
            amount: Some(10),
        }];
        assert!(matches!(
            wallet(Some(&header), &allocation, Some(4), 1).unwrap(),
            SelfStatisticsWalletObservation::Debit(_)
        ));
        assert!(wallet(Some(&header), &allocation, Some(5), 1).is_err());
        assert!(wallet(Some(&header), &allocation, None, 1).is_err());
        assert!(wallet(Some(&header), &allocation, Some(4), 2).is_err());
        let mut wrong = header.clone();
        wrong.debit_account_id = Some(7);
        assert!(wallet(Some(&wrong), &allocation, Some(4), 1).is_err());
        let mut wrong = header.clone();
        wrong.debit_currency = Some("EUR".into());
        assert!(wallet(Some(&wrong), &allocation, Some(4), 1).is_err());
        let mut zero = header.clone();
        zero.amount = Some(0);
        zero.debit_account_id = None;
        zero.debit_currency = None;
        zero.debit_amount = None;
        let zero_allocation = [AllocationRow {
            component_ordinal: 0,
            currency: Some("USD".into()),
            amount: Some(0),
        }];
        assert!(matches!(
            wallet(Some(&zero), &zero_allocation, Some(4), 1).unwrap(),
            SelfStatisticsWalletObservation::Debit(_)
        ));
        zero.account_currency = Some("CNY".into());
        assert!(
            wallet(Some(&zero), &zero_allocation, Some(4), 1).is_err(),
            "zero settlement still requires the actual account currency"
        );
        let mut wrong = header;
        wrong.debit_amount = Some(-11);
        assert!(wallet(Some(&wrong), &allocation, Some(4), 1).is_err());
    }
}

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, Serialize)]
pub(in crate::source28_statistics) struct AllocationRow {
    #[diesel(sql_type = BigInt)]
    pub component_ordinal: i64,
    #[diesel(sql_type = Nullable<Text>)]
    pub currency: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub amount: Option<i64>,
}

pub(in crate::source28_statistics) fn wallet(
    header: Option<&WalletRow>,
    allocations: &[AllocationRow],
    trusted_user: Option<i64>,
    key_id: i64,
) -> Result<SelfStatisticsWalletObservation, PersistenceError> {
    let Some(header) = header else {
        return Ok(SelfStatisticsWalletObservation::Unknown);
    };
    if header.api_key_id != key_id
        || (header.debit_account_id.is_some() && header.debit_account_id != header.account_id)
        || (header.debit_currency.is_some() && header.debit_currency != header.currency)
        || (header.account_id.is_some()
            && (header.account_user_id != trusted_user
                || (header.currency.is_some() && header.account_currency != header.currency)))
        || (header.debit_amount.is_some() && trusted_user.is_none())
        || allocations
            .iter()
            .any(|row| row.amount.is_some() && row.currency != header.currency)
    {
        return Err(integrity("wallet ownership or ledger identity mismatch"));
    }
    let status: CreditSettlementStatus = match header.status.as_str() {
        "SETTLED" => CreditSettlementStatus::Settled,
        "PARTIALLY_SETTLED" => CreditSettlementStatus::PartiallySettled,
        "UNSETTLED" => CreditSettlementStatus::Unsettled,
        _ => return Err(integrity("invalid settlement status")),
    };
    // Native unsettled evidence may have no account snapshot. It establishes
    // terminal uncertainty, not a guessed account currency or zero debit.
    if status == CreditSettlementStatus::Unsettled && header.currency.is_none() {
        if header.amount.is_some()
            || header.debit_amount.is_some()
            || allocations.iter().any(|r| r.amount.is_some())
        {
            return Err(integrity("unsettled source has a debit"));
        }
        return Ok(SelfStatisticsWalletObservation::Unknown);
    }
    let currency = header
        .currency
        .as_deref()
        .ok_or_else(|| integrity("missing settlement currency"))?
        .parse::<AccountCurrency>()
        .map_err(|_| integrity("invalid settlement currency"))?;
    SelfStatisticsWalletObservation::from_settlement(
        status,
        currency,
        header.amount,
        header.debit_amount,
        &allocations.iter().map(|r| r.amount).collect::<Vec<_>>(),
    )
    .map_err(integrity)
}

pub(in crate::source28_statistics) fn observation(
    component: &super::source::ComponentRow,
    usd: Option<&UsdRow>,
    issues: &[IssueRow],
    wallet: SelfStatisticsWalletObservation,
    cost: bool,
) -> Result<OperationsMoneyObservation, PersistenceError> {
    if usd.is_some_and(|u| u.amount_kind != "VALUATION") {
        return Err(integrity(
            "non-valuation USD in a valuation/cost observation",
        ));
    }
    let policy = component
        .billing_mode
        .as_deref()
        .map(RetainedAccountingPolicy::from_storage)
        .transpose()
        .map_err(|_| integrity("invalid frozen accounting policy"))?;
    if cost && policy.is_some_and(|p| p.cost_attribution() == CostAttribution::Excluded) {
        return Ok(OperationsMoneyObservation {
            amount: OperationsMoneyAmount::Excluded(OperationsMoneyExclusion::Policy),
            gaps: OperationsMoneyGaps::default(),
        });
    }
    let mut gaps = OperationsMoneyGaps {
        unclassified_policy: policy.is_none()
            || (cost
                && policy.is_some_and(|p| p.cost_attribution() == CostAttribution::Unclassified)),
        pending_projection: component.cost_status.is_none(),
        ..OperationsMoneyGaps::default()
    };
    if policy.is_some_and(|p| p.requires_wallet()) {
        gaps.pending_settlement = matches!(wallet, SelfStatisticsWalletObservation::Pending);
        gaps.uncertain_settlement = matches!(wallet, SelfStatisticsWalletObservation::Unknown)
            || cyder_domain::statistics::self_statistics::SelfStatisticsWalletTotals::observe(
                wallet,
            )
            .partial_requests
                > 0;
    }
    for issue in issues.iter().filter(|i| {
        i.component_ordinal.is_none() || i.component_ordinal == Some(component.component_ordinal)
    }) {
        match issue.code.as_str() {
            "MISSING_USAGE" | "IMAGE_QUANTITY_CONFLICT" | "TIER_BASIS_UNKNOWN" => {
                gaps.unknown_usage = true
            }
            "MISSING_BINDING"
            | "MISSING_PRICE"
            | "UNKNOWN_SPEC"
            | "UNMATCHED_SPEC"
            | "PRICE_UNAVAILABLE"
            | "KNOWN_DISPATCH_PRICE_UNAVAILABLE" => gaps.unpriced = true,
            _ => {}
        }
    }
    // A retained partial/failed rating never proves a complete subtotal merely
    // because its detailed issue evidence is missing or from an older vocabulary.
    if matches!(
        component.cost_status.as_deref(),
        Some("PARTIALLY_RATED" | "UNRATED" | "RATING_FAILED")
    ) && !gaps.unpriced
        && !gaps.unknown_usage
    {
        gaps.unpriced = true;
    }
    let legacy_free = policy.is_some_and(|p| p.legacy_valuation_is_unrated());
    let amount = if cost && gaps.unclassified_policy {
        OperationsMoneyAmount::Unknown
    } else if !legacy_free {
        match (component.currency_code.as_deref(), component.amount_picos) {
            (Some(currency), Some(picos)) => {
                let currency = CurrencyCode::parse(currency).map_err(integrity)?;
                if usd.is_some_and(|u| {
                    u.source_currency_code.as_deref() != Some(currency.as_str())
                        || u.source_amount_picos != Some(picos)
                }) {
                    return Err(integrity("USD append differs from frozen source amount"));
                }
                let usd_picos = if currency.as_str() == "USD" {
                    if usd.is_some_and(|u| u.usd_amount_picos != Some(picos)) {
                        return Err(integrity("USD identity append differs from source amount"));
                    }
                    Some(picos)
                } else {
                    usd.and_then(|u| u.usd_amount_picos)
                };
                gaps.missing_fx = usd_picos.is_none();
                gaps.pending_projection |= currency.as_str() != "USD" && usd.is_none();
                OperationsMoneyAmount::Known {
                    currency,
                    picos,
                    usd_picos,
                }
            }
            (_, None) => {
                if component.cost_status.is_some() && !gaps.any() {
                    gaps.unpriced = true;
                }
                OperationsMoneyAmount::Unknown
            }
            _ => return Err(integrity("currency and stored amount disagree")),
        }
    } else {
        gaps.unpriced = true;
        OperationsMoneyAmount::Unknown
    };
    let observation = OperationsMoneyObservation { amount, gaps };
    observation.validate().map_err(integrity)?;
    Ok(observation)
}
