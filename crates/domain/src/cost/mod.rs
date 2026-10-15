//! Money-domain contracts built independently from the retired pre-R7 cost runtime.

pub mod accounting;
pub mod analysis;
mod money;
pub mod preflight;
pub mod price_calculation;
pub mod pricing_adjustment;
pub mod pricing_schedule;
pub mod rate_card;
pub mod rating;

pub use money::{
    JSON_SAFE_INTEGER_MAX, MoneyOutputError, PICOS_PER_MICRO, average_picos_to_json_safe_micros,
    checked_divide_half_up, picos_to_json_safe_micros, relative_difference_ppm,
};
