use super::*;
use crate::credit::{
    AccountCurrency, CreditAdjustmentOperation as Op, CreditReplenishmentInterval as Interval,
    CreditReplenishmentMode as Mode, CreditTransactionKind as Kind, MAX_MANAGER_AMOUNT_MICROS,
};
use crate::request_evidence::facts::WalletSettlementStatus as Status;
use chrono::DateTime;
use chrono_tz::Tz;
use uuid::Uuid;

mod calendar;
mod money;
mod plans;

const USER: i64 = 17;
fn at(s: &str) -> i64 {
    DateTime::parse_from_rfc3339(s).unwrap().timestamp_millis()
}
fn now() -> i64 {
    at("2026-10-20T12:00:00Z")
}
fn wallet(available: i64, consumed: i64, revision: i64) -> CreditWallet {
    CreditWallet::try_new(
        USER,
        AccountCurrency::Cny,
        WalletAmounts::try_new(available, consumed).unwrap(),
        revision,
        now() - 86_400_000,
    )
    .unwrap()
}
fn input(op: Op, micros: i64, reason: &str) -> CreditAdjustmentInput {
    CreditAdjustmentInput::from_micros(Uuid::from_u128(1), USER, op, micros, reason).unwrap()
}
fn rules(
    mode: Mode,
    amount: i64,
    cap: Option<i64>,
    interval: Interval,
    zone: Tz,
) -> CreditPlanRules {
    CreditPlanRules::new(
        CreditTerms::try_new(mode, amount, cap).unwrap(),
        interval,
        zone,
    )
}
fn version(id: i64, rules: CreditPlanRules, created: i64) -> CreditPlanVersion {
    CreditPlanVersion::try_new(id, USER, rules, created).unwrap()
}
fn fixed() -> CreditPlanVersion {
    version(
        1,
        rules(Mode::FixedGrant, 10, None, Interval::Daily, chrono_tz::UTC),
        now(),
    )
}
fn state(
    v: &CreditPlanVersion,
    enabled: bool,
    key: Option<&str>,
    due: Option<i64>,
    revision: i64,
) -> CreditPlanState {
    CreditPlanState::from_storage(
        USER,
        v.id(),
        revision,
        enabled,
        key.map(|s| s.parse().unwrap()),
        due,
        now(),
        now(),
    )
    .unwrap()
}
