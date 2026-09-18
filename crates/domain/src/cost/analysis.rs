use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{
    channel::{ChannelApiId, ChannelType},
    enums::{DownstreamProtocol, ModelKind, RequestRecordStatus, UpstreamProtocol},
    logical_model::{RequestedModelNamespace, RequestedModelVariant},
    {
        cost::{rate_card::CurrencyCode, rating::RatingStatus},
        usage::{UsageCompleteness, UsageFinality},
    },
};

pub use crate::payload::{
    AnalysisMeasureBoundError, MAX_ANALYSIS_GAPS, MAX_ANALYSIS_MEASURE_DETAIL_BYTES,
    MAX_ANALYSIS_SAFE_MESSAGE_CHARS, validate_analysis_measure_bounds,
};

mod detail;
mod logical;

pub use detail::*;
pub use logical::*;

pub const MAX_ANALYSIS_RANGE_DAYS: i64 = 1_827;
pub const MAX_ANALYSIS_RANGE_MS: i64 = MAX_ANALYSIS_RANGE_DAYS * 86_400_000;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CostAnalysisFilter {
    pub api_key_id: Option<i64>,
    pub provider_id: Option<i64>,
    pub model_id: Option<i64>,
    pub channel_type: Option<ChannelType>,
    pub api_id: Option<ChannelApiId>,
    pub logical_model_id: Option<i64>,
    pub requested_model_namespace: Option<RequestedModelNamespace>,
    pub requested_model_variant: Option<RequestedModelVariant>,
    pub downstream_protocol: Option<DownstreamProtocol>,
    pub upstream_protocol: Option<UpstreamProtocol>,
    pub model_kind: Option<ModelKind>,
    pub request_status: Option<RequestRecordStatus>,
    pub usage_completeness: Option<UsageCompleteness>,
    pub usage_finality: Option<UsageFinality>,
    pub rating_status: Option<RatingStatus>,
    pub currency_code: Option<CurrencyCode>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CostAnalysisTimeRange {
    pub start_time: i64,
    pub end_time: i64,
}

impl CostAnalysisTimeRange {
    pub fn try_new(start_time: i64, end_time: i64) -> Result<Self, TimeRangeError> {
        if start_time < 0 || end_time <= start_time {
            return Err(TimeRangeError::InvalidBounds);
        }
        let span = end_time
            .checked_sub(start_time)
            .ok_or(TimeRangeError::InvalidBounds)?;
        if span > MAX_ANALYSIS_RANGE_MS {
            return Err(TimeRangeError::RangeTooLarge);
        }
        Ok(Self {
            start_time,
            end_time,
        })
    }

    pub const fn span_ms(self) -> i64 {
        self.end_time - self.start_time
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum TimeRangeError {
    #[error("analysis time range must be a non-empty non-negative [start_time, end_time) interval")]
    InvalidBounds,
    #[error("analysis time range exceeds 1,827 days")]
    RangeTooLarge,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_and_filter_contracts_are_strict_without_application_dependencies() {
        assert_eq!(
            CostAnalysisTimeRange::try_new(0, MAX_ANALYSIS_RANGE_MS)
                .unwrap()
                .span_ms(),
            MAX_ANALYSIS_RANGE_MS
        );
        assert_eq!(
            CostAnalysisTimeRange::try_new(0, MAX_ANALYSIS_RANGE_MS + 1),
            Err(TimeRangeError::RangeTooLarge)
        );
        assert!(serde_json::from_str::<CostAnalysisFilter>(r#"{"workspace_id":1}"#).is_err());
        assert!(serde_json::from_str::<CostAnalysisFilter>(r#"{"source_id":1}"#).is_err());
        let filter: CostAnalysisFilter =
            serde_json::from_str(r#"{"channel_type":"OPENAI","api_id":"chat_completions"}"#)
                .unwrap();
        assert_eq!(filter.channel_type, Some(ChannelType::Openai));
        assert_eq!(filter.api_id, Some(ChannelApiId::ChatCompletions));
        assert!(serde_json::from_str::<CostAnalysisFilter>(r#"{"api_id":"custom_path"}"#).is_err());
    }
}
