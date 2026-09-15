//! Money-domain contracts built independently from the retired pre-R7 cost runtime.

pub mod analysis;
mod money;
pub mod rate_card;
pub mod rating;
pub mod usd;

pub use money::{
    JSON_SAFE_INTEGER_MAX, MoneyOutputError, PICOS_PER_MICRO, average_picos_to_json_safe_micros,
    checked_divide_half_up, picos_to_json_safe_micros, relative_difference_ppm,
};
pub use usd::{
    COST_USD_SCHEMA_VERSION, USD_CURRENCY_CODE, UsdAvailableValuation, UsdCaptureSource,
    UsdCostCoverage, UsdCostError, UsdCostFact, UsdFxSnapshot, UsdInitialCapture, UsdSourceCost,
    UsdUnavailableReason, UsdUnavailableValuation, UsdValuation,
};
