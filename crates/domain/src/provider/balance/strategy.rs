use serde::Deserialize;
use serde_json::value::RawValue;
use thiserror::Error;

use super::{ProviderBalanceAmount, ProviderBalanceAmountError};
use crate::{channel::ChannelType, cost::rate_card::CurrencyCode};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderBalanceStrategy {
    Deepseek,
    Openrouter,
    Siliconflow,
}

impl ProviderBalanceStrategy {
    pub const ALL: [Self; 3] = [Self::Deepseek, Self::Openrouter, Self::Siliconflow];

    pub const fn for_channel(channel: ChannelType) -> Option<Self> {
        match channel {
            ChannelType::Deepseek => Some(Self::Deepseek),
            ChannelType::Openrouter => Some(Self::Openrouter),
            ChannelType::Siliconflow => Some(Self::Siliconflow),
            ChannelType::Openai
            | ChannelType::Anthropic
            | ChannelType::Gemini
            | ChannelType::Clinepass
            | ChannelType::Cliproxyapi
            | ChannelType::VertexAi
            | ChannelType::OpenaiCompatible
            | ChannelType::ResponsesCompatible
            | ChannelType::AnthropicCompatible
            | ChannelType::GeminiCompatible
            | ChannelType::OpencodeZen
            | ChannelType::Xai
            | ChannelType::NewApi => None,
        }
    }

    pub const fn channel(self) -> ChannelType {
        match self {
            Self::Deepseek => ChannelType::Deepseek,
            Self::Openrouter => ChannelType::Openrouter,
            Self::Siliconflow => ChannelType::Siliconflow,
        }
    }

    pub const fn url(self) -> &'static str {
        match self {
            Self::Deepseek => "https://api.deepseek.com/user/balance",
            Self::Openrouter => "https://openrouter.ai/api/v1/credits",
            Self::Siliconflow => "https://api.siliconflow.cn/v1/user/info",
        }
    }

    pub fn currency(self) -> CurrencyCode {
        CurrencyCode::parse(match self {
            Self::Openrouter => "USD",
            _ => "CNY",
        })
        .expect("fixed registered balance currency")
    }

    pub fn parse(self, body: &str) -> Result<ProviderBalanceAmount, ProviderBalanceParseError> {
        if body.len() > 64 * 1024 {
            return Err(ProviderBalanceParseError::InvalidResponse);
        }
        match self {
            Self::Deepseek => {
                let response: DeepseekResponse = decode(body)?;
                let _available = response.is_available;
                let mut cny = response
                    .balance_infos
                    .into_iter()
                    .filter(|item| item.currency == "CNY");
                let item = cny
                    .next()
                    .ok_or(ProviderBalanceParseError::InvalidResponse)?;
                if cny.next().is_some() {
                    return Err(ProviderBalanceParseError::InvalidResponse);
                }
                ProviderBalanceAmount::parse_exact(&item.total_balance)
                    .map_err(ProviderBalanceParseError::Amount)
            }
            Self::Openrouter => {
                let response: OpenrouterResponse = decode(body)?;
                ProviderBalanceAmount::parse_exact(response.data.total_credits.get())?
                    .checked_sub_exact(ProviderBalanceAmount::parse_exact(
                        response.data.total_usage.get(),
                    )?)
                    .map_err(ProviderBalanceParseError::Amount)
            }
            Self::Siliconflow => {
                let response: SiliconflowResponse = decode(body)?;
                if response.code != 20000 || !response.status {
                    return Err(ProviderBalanceParseError::UpstreamBusinessFailure);
                }
                let data = response
                    .data
                    .ok_or(ProviderBalanceParseError::InvalidResponse)?;
                let balance: SiliconflowBalance = decode(data.get())?;
                ProviderBalanceAmount::parse_exact(&balance.total_balance)
                    .map_err(ProviderBalanceParseError::Amount)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ProviderBalanceParseError {
    #[error("balance response does not match the fixed contract")]
    InvalidResponse,
    #[error("upstream balance operation failed")]
    UpstreamBusinessFailure,
    #[error(transparent)]
    Amount(#[from] ProviderBalanceAmountError),
}

fn decode<'a, T: Deserialize<'a>>(body: &'a str) -> Result<T, ProviderBalanceParseError> {
    serde_json::from_str(body).map_err(|_| ProviderBalanceParseError::InvalidResponse)
}

#[derive(Deserialize)]
struct DeepseekResponse {
    is_available: bool,
    balance_infos: Vec<DeepseekBalance>,
}
#[derive(Deserialize)]
struct DeepseekBalance {
    currency: String,
    total_balance: String,
}
#[derive(Deserialize)]
struct OpenrouterResponse {
    data: OpenrouterCredits,
}
#[derive(Deserialize)]
struct OpenrouterCredits {
    total_credits: Box<RawValue>,
    total_usage: Box<RawValue>,
}
#[derive(Deserialize)]
struct SiliconflowResponse {
    code: i64,
    status: bool,
    data: Option<Box<RawValue>>,
}
#[derive(Deserialize)]
struct SiliconflowBalance {
    #[serde(rename = "totalBalance")]
    total_balance: String,
}

#[cfg(test)]
#[path = "strategy_tests.rs"]
mod tests;
