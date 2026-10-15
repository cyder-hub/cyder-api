//! USD coverage of verified posted wallet allocations. Valuation USD facts
//! cannot enter this path; source amounts must match the actual debit exactly.

use cyder_domain::{
    cost::rate_card::CurrencyCode,
    statistics::{
        operations::*,
        self_statistics::{SelfStatisticsWalletObservation, SelfStatisticsWalletTotals},
    },
};

use super::{
    PersistenceError, integrity,
    money::{AllocationRow, UsdRow},
};

pub(in crate::source27_statistics) fn project(
    wallet: SelfStatisticsWalletObservation,
    allocations: &[AllocationRow],
    usd: &[UsdRow],
    applicable: bool,
) -> Result<OperationsMoneyTotals, PersistenceError> {
    if usd.iter().any(|u| u.amount_kind != "WALLET_DEBIT") {
        return Err(integrity("valuation USD cannot enter wallet coverage"));
    }
    let verified = SelfStatisticsWalletTotals::observe(wallet);
    if !applicable {
        // A closed no-wallet policy may have a verified SETTLED zero receipt;
        // that receipt does not turn policy exclusion into a posted debit.
        if matches!(wallet, SelfStatisticsWalletObservation::Pending)
            || verified.known_debit_picos != 0
            || allocations.iter().any(|a| a.amount.is_some_and(|v| v != 0))
            || usd.iter().any(|u| {
                u.source_amount_picos.is_some_and(|v| v != 0)
                    || u.usd_amount_picos.is_some_and(|v| v != 0)
            })
        {
            return Err(integrity(
                "wallet-excluded source has a pending or nonzero debit",
            ));
        }
        return Ok(OperationsMoneyTotals::default());
    }
    if !matches!(wallet, SelfStatisticsWalletObservation::Debit(_)) {
        return OperationsMoneyTotals::default()
            .with_request_gaps(OperationsMoneyGaps {
                pending_settlement: matches!(wallet, SelfStatisticsWalletObservation::Pending),
                uncertain_settlement: matches!(wallet, SelfStatisticsWalletObservation::Unknown),
                ..OperationsMoneyGaps::default()
            })
            .map_err(integrity);
    }
    let currency = verified
        .currency
        .ok_or_else(|| integrity("verified wallet has no currency"))?;
    let mut source_total = 0_i128;
    let mut observations = Vec::new();
    for allocation in allocations {
        let projection = usd
            .iter()
            .find(|u| u.component_ordinal == allocation.component_ordinal);
        if projection.is_some_and(|u| {
            u.source_amount_picos != allocation.amount
                || u.source_currency_code != allocation.currency
        }) {
            return Err(integrity("wallet USD differs from actual allocation"));
        }
        let Some(amount) = allocation.amount else {
            if projection.is_some_and(|u| u.usd_amount_picos.is_some()) {
                return Err(integrity("wallet USD has no posted source allocation"));
            }
            continue;
        };
        if amount < 0 || allocation.currency.as_deref() != Some(currency.as_str()) {
            return Err(integrity("wallet allocation differs from debit currency"));
        }
        source_total = source_total
            .checked_add(i128::from(amount))
            .ok_or_else(|| integrity("wallet source overflow"))?;
        let usd_picos = if currency.as_str() == "USD" || amount == 0 {
            if projection.is_some_and(|u| u.usd_amount_picos.is_some_and(|v| v != amount))
                && currency.as_str() == "USD"
            {
                return Err(integrity("wallet USD identity differs from actual debit"));
            }
            if amount == 0 && projection.is_some_and(|u| u.usd_amount_picos.is_some_and(|v| v != 0))
            {
                return Err(integrity(
                    "zero wallet allocation has a positive USD amount",
                ));
            }
            Some(amount)
        } else {
            projection.and_then(|u| u.usd_amount_picos)
        };
        observations.push(OperationsMoneyObservation {
            amount: OperationsMoneyAmount::Known {
                currency: CurrencyCode::parse(currency.as_str()).map_err(integrity)?,
                picos: amount,
                usd_picos,
            },
            gaps: OperationsMoneyGaps {
                missing_fx: usd_picos.is_none(),
                pending_projection: usd_picos.is_none() && projection.is_none(),
                ..OperationsMoneyGaps::default()
            },
        });
    }
    if source_total != verified.known_debit_picos
        || usd.iter().any(|u| {
            !allocations
                .iter()
                .any(|a| a.component_ordinal == u.component_ordinal)
        })
    {
        return Err(integrity(
            "wallet USD source differs from verified ledger sum",
        ));
    }
    OperationsMoneyTotals::from_observations(&observations)
        .map_err(integrity)?
        .with_request_gaps(OperationsMoneyGaps {
            uncertain_settlement: verified.partial_requests > 0,
            ..OperationsMoneyGaps::default()
        })
        .map_err(integrity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::credit::{AccountCurrency, CreditSettlementStatus};

    #[test]
    fn wallet_fx_uses_posted_allocations_and_preserves_partial_coverage() {
        let wallet = SelfStatisticsWalletObservation::from_settlement(
            CreditSettlementStatus::Settled,
            AccountCurrency::Cny,
            Some(140),
            Some(-140),
            &[Some(60), Some(80)],
        )
        .unwrap();
        let allocations = [
            AllocationRow {
                component_ordinal: 0,
                currency: Some("CNY".into()),
                amount: Some(60),
            },
            AllocationRow {
                component_ordinal: 1,
                currency: Some("CNY".into()),
                amount: Some(80),
            },
        ];
        let mut usd = [
            UsdRow {
                amount_kind: "WALLET_DEBIT".into(),
                component_ordinal: 0,
                source_currency_code: Some("CNY".into()),
                source_amount_picos: Some(60),
                usd_amount_picos: Some(10),
            },
            UsdRow {
                amount_kind: "WALLET_DEBIT".into(),
                component_ordinal: 1,
                source_currency_code: Some("CNY".into()),
                source_amount_picos: Some(80),
                usd_amount_picos: None,
            },
        ];
        let partial = project(wallet, &allocations, &usd, true).unwrap();
        assert_eq!(
            partial.source_picos[&CurrencyCode::parse("CNY").unwrap()],
            140
        );
        assert_eq!(partial.known_usd_subtotal_picos(), Some(10));
        assert_eq!(partial.complete_usd_picos(), None);
        usd[1].usd_amount_picos = Some(20);
        assert_eq!(
            project(wallet, &allocations, &usd, true)
                .unwrap()
                .complete_usd_picos(),
            Some(30)
        );
        usd[1].source_amount_picos = Some(20);
        assert!(
            project(wallet, &allocations, &usd, true).is_err(),
            "valuation source amounts cannot impersonate wallet allocations"
        );
    }

    #[test]
    fn unknown_and_pending_wallet_evidence_has_no_invented_component() {
        for value in [
            SelfStatisticsWalletObservation::Unknown,
            SelfStatisticsWalletObservation::Pending,
        ] {
            let total = project(value, &[], &[], true).unwrap();
            assert_eq!(total.affected_requests, 1);
            assert_eq!(total.affected_components, 0);
            assert_eq!(total.known_usd_subtotal_picos(), None);
            assert_eq!(total.complete_usd_picos(), None);
        }
    }

    #[test]
    fn no_wallet_policy_accepts_only_verified_zero_receipts() {
        let zero = SelfStatisticsWalletObservation::from_settlement(
            CreditSettlementStatus::Settled,
            AccountCurrency::Usd,
            Some(0),
            None,
            &[Some(0)],
        )
        .unwrap();
        assert_eq!(
            project(zero, &[], &[], false).unwrap(),
            OperationsMoneyTotals::default()
        );
        let debit = SelfStatisticsWalletObservation::from_settlement(
            CreditSettlementStatus::Settled,
            AccountCurrency::Usd,
            Some(1),
            Some(-1),
            &[Some(1)],
        )
        .unwrap();
        assert!(project(debit, &[], &[], false).is_err());
        assert!(project(SelfStatisticsWalletObservation::Pending, &[], &[], false).is_err());
    }
}
