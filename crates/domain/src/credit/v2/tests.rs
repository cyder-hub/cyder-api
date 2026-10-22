use super::*;
use crate::credit::{
    AccountCurrency, CreditAdjustmentOperation as Op, CreditReplenishmentInterval as Interval,
    CreditReplenishmentMode as Mode, CreditTransactionKind as Kind, MAX_MANAGER_AMOUNT_MICROS,
};
use crate::request_evidence::v22::WalletSettlementStatusV22 as Status;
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
fn wallet(available: i64, consumed: i64, exposure: i64, revision: i64) -> CreditWalletV2 {
    CreditWalletV2::try_new(
        USER,
        AccountCurrency::Cny,
        WalletAmountsV2::try_new(available, consumed, exposure).unwrap(),
        revision,
        now() - 86_400_000,
    )
    .unwrap()
}
fn input(op: Op, micros: i64, reason: &str) -> CreditAdjustmentInputV2 {
    CreditAdjustmentInputV2::from_micros(Uuid::from_u128(1), USER, op, micros, reason).unwrap()
}
fn rules(
    mode: Mode,
    amount: i64,
    cap: Option<i64>,
    interval: Interval,
    zone: Tz,
) -> CreditPlanRulesV2 {
    CreditPlanRulesV2::new(
        CreditTermsV2::try_new(mode, amount, cap).unwrap(),
        interval,
        zone,
    )
}
fn version(id: i64, rules: CreditPlanRulesV2, created: i64) -> CreditPlanVersionV2 {
    CreditPlanVersionV2::try_new(id, USER, rules, created).unwrap()
}
fn fixed() -> CreditPlanVersionV2 {
    version(
        1,
        rules(Mode::FixedGrant, 10, None, Interval::Daily, chrono_tz::UTC),
        now(),
    )
}
fn state(
    v: &CreditPlanVersionV2,
    enabled: bool,
    key: Option<&str>,
    due: Option<i64>,
    revision: i64,
) -> CreditPlanStateV2 {
    CreditPlanStateV2::from_storage(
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
