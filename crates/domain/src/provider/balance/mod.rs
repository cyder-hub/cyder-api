//! Current Provider balance-query configuration and precision-safe evaluation.

mod amount;
mod expression;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

use crate::cost::rate_card::CurrencyCode;

pub use amount::{ProviderBalanceAmount, ProviderBalanceAmountError};
pub use expression::{
    BALANCE_EXPRESSION_MAX_BYTES, BALANCE_EXPRESSION_MAX_DEPTH, BALANCE_EXPRESSION_MAX_NUM_CALLS,
    BALANCE_EXPRESSION_MAX_OPERATIONS, BALANCE_RESPONSE_MAX_JSON_DEPTH, CompiledBalanceExpression,
    ProviderBalanceExpressionError,
};

pub const BALANCE_QUERY_URL_MAX_BYTES: usize = 4_096;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ProviderBalanceAuthType {
    BearerApiKey,
    AnthropicApiKey,
    GeminiApiKey,
    VertexOauth,
}

impl ProviderBalanceAuthType {
    pub const ALL: [Self; 4] = [
        Self::BearerApiKey,
        Self::AnthropicApiKey,
        Self::GeminiApiKey,
        Self::VertexOauth,
    ];
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderBalanceQueryConfig {
    pub url: String,
    pub auth_type: ProviderBalanceAuthType,
    pub currency: CurrencyCode,
    pub use_proxy: bool,
    pub expression: String,
}

impl ProviderBalanceQueryConfig {
    pub fn validate(&self) -> Result<(), ProviderBalanceConfigError> {
        validate_balance_query_url(&self.url)?;
        CompiledBalanceExpression::compile(&self.expression)?;
        Ok(())
    }

    pub fn compile_expression(
        &self,
    ) -> Result<CompiledBalanceExpression, ProviderBalanceExpressionError> {
        CompiledBalanceExpression::compile(&self.expression)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ProviderBalanceConfigError {
    #[error("Provider balance query URL is invalid")]
    InvalidUrl,
    #[error(transparent)]
    InvalidExpression(#[from] ProviderBalanceExpressionError),
}

fn validate_balance_query_url(value: &str) -> Result<(), ProviderBalanceConfigError> {
    if value.is_empty()
        || value.len() > BALANCE_QUERY_URL_MAX_BYTES
        || value.chars().any(char::is_control)
    {
        return Err(ProviderBalanceConfigError::InvalidUrl);
    }
    let (scheme, remainder) = value
        .split_once("://")
        .filter(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
        })
        .ok_or(ProviderBalanceConfigError::InvalidUrl)?;
    let authority = remainder
        .split(['/', '?', '#'])
        .next()
        .filter(|authority| !authority.is_empty())
        .ok_or(ProviderBalanceConfigError::InvalidUrl)?;
    if scheme.is_empty() || authority.contains('@') {
        return Err(ProviderBalanceConfigError::InvalidUrl);
    }
    let parsed = Url::parse(value).map_err(|_| ProviderBalanceConfigError::InvalidUrl)?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.host_str().is_none()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err(ProviderBalanceConfigError::InvalidUrl);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
