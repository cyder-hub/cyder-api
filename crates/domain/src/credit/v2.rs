//! Phase-two User wallets and natural-cycle replenishment. Pure decisions only;
//! callers commit their wallet, ledger, receipt/cycle and plan changes atomically.
mod ledger;
mod money;
mod plan;
mod schedule;

pub use ledger::*;
pub use money::*;
pub use plan::*;
pub use schedule::*;

use thiserror::Error;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CreditErrorV2 {
    #[error("invalid credit input or state: {0}")]
    Invalid(&'static str),
    #[error("credit arithmetic or revision overflow")]
    Overflow,
    #[error("credit revision or idempotent input conflict")]
    Conflict,
    #[error("inconsistent credit facts: {0}")]
    Integrity(&'static str),
    #[error(transparent)]
    Amount(#[from] super::CreditAmountError),
    #[error(transparent)]
    Calendar(#[from] super::CreditScheduleError),
}

fn positive_id(id: i64) -> Result<(), CreditErrorV2> {
    if id <= 0 {
        return Err(CreditErrorV2::Invalid("identity"));
    }
    Ok(())
}
fn timestamp(at: i64) -> Result<(), CreditErrorV2> {
    if !(0..=9_007_199_254_740_991).contains(&at) {
        return Err(CreditErrorV2::Invalid("safe timestamp"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
