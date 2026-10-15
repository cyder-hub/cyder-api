//! Fixed Provider balance strategies and exact decimal response parsing.
mod amount;
#[cfg(any(test, feature = "test-support"))]
mod expression;
#[cfg(any(test, feature = "test-support"))]
mod historical;
mod strategy;

pub use amount::{ProviderBalanceAmount, ProviderBalanceAmountError};
#[cfg(any(test, feature = "test-support"))]
pub use expression::{
    BALANCE_EXPRESSION_MAX_BYTES, BALANCE_EXPRESSION_MAX_DEPTH, BALANCE_EXPRESSION_MAX_NUM_CALLS,
    BALANCE_EXPRESSION_MAX_OPERATIONS, BALANCE_RESPONSE_MAX_JSON_DEPTH, CompiledBalanceExpression,
    ProviderBalanceExpressionError,
};
#[cfg(any(test, feature = "test-support"))]
pub use historical::*;
pub use strategy::{ProviderBalanceParseError, ProviderBalanceStrategy};
#[cfg(test)]
mod tests;
