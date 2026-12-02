use super::{QualityError, QualityHistogram, QualityRatio};
use crate::{
    enums::{ActualResponseMode, RequestOperation, RequestRecordStatus},
    request_evidence::RequestTiming,
    statistics::{
        StatisticsArithmeticError,
        operations::{OperationsComponent, OperationsRequestCounts},
    },
    usage::observation::{UsageComponentRole, UsageFactFinality},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualitySample {
    Valid(u64),
    Missing,
    NotApplicable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QualityMetric {
    pub histogram: QualityHistogram,
    pub missing_samples: u64,
    pub not_applicable_samples: u64,
}
impl QualityMetric {
    pub fn add(&mut self, sample: QualitySample) -> Result<(), QualityError> {
        match sample {
            QualitySample::Valid(value) => self.histogram.add(value)?,
            QualitySample::Missing => {
                self.missing_samples = self
                    .missing_samples
                    .checked_add(1)
                    .ok_or(StatisticsArithmeticError::Overflow)?
            }
            QualitySample::NotApplicable => {
                self.not_applicable_samples = self
                    .not_applicable_samples
                    .checked_add(1)
                    .ok_or(StatisticsArithmeticError::Overflow)?
            }
        }
        Ok(())
    }
    pub fn merge(&mut self, other: &Self) -> Result<(), QualityError> {
        let mut next = self.clone();
        next.histogram.merge(&other.histogram)?;
        next.missing_samples = next
            .missing_samples
            .checked_add(other.missing_samples)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        next.not_applicable_samples = next
            .not_applicable_samples
            .checked_add(other.not_applicable_samples)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        *self = next;
        Ok(())
    }
}

/// Nullable historical evidence. Missing milestones are never filled from
/// headers, first byte, wall clocks, or today's response configuration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QualityTiming {
    pub total_duration_ms: Option<u64>,
    pub upstream_request_sent_after_ms: Option<u64>,
    pub first_response_body_after_ms: Option<u64>,
    pub first_token_after_ms: Option<u64>,
}
impl QualityTiming {
    pub fn from_request(timing: &RequestTiming) -> Result<Self, QualityError> {
        let convert = |v: i64| u64::try_from(v).map_err(|_| QualityError::InvalidTiming);
        Self {
            total_duration_ms: Some(convert(timing.total_duration_ms)?),
            upstream_request_sent_after_ms: timing
                .upstream_request_sent_after_ms
                .map(convert)
                .transpose()?,
            first_response_body_after_ms: timing
                .first_response_body_after_ms
                .map(convert)
                .transpose()?,
            first_token_after_ms: timing.first_token_after_ms.map(convert).transpose()?,
        }
        .validate()
    }
    pub fn validate(self) -> Result<Self, QualityError> {
        if self.total_duration_ms.is_some_and(|total| {
            [
                self.upstream_request_sent_after_ms,
                self.first_response_body_after_ms,
                self.first_token_after_ms,
            ]
            .into_iter()
            .flatten()
            .any(|v| v > total)
        }) {
            return Err(QualityError::InvalidTiming);
        }
        for (a, b) in [
            (
                self.upstream_request_sent_after_ms,
                self.first_response_body_after_ms,
            ),
            (
                self.upstream_request_sent_after_ms,
                self.first_token_after_ms,
            ),
            (self.first_response_body_after_ms, self.first_token_after_ms),
        ] {
            if matches!((a,b),(Some(a),Some(b)) if a > b) {
                return Err(QualityError::InvalidTiming);
            }
        }
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QualitySelection {
    /// None means successful samples; error/cancelled require explicit choice.
    pub status: Option<RequestRecordStatus>,
}
impl QualitySelection {
    pub fn accepts(self, status: RequestRecordStatus) -> bool {
        status == self.status.unwrap_or(RequestRecordStatus::Success)
    }
}

pub struct QualityRequestInput<'a> {
    pub status: RequestRecordStatus,
    pub operation: RequestOperation,
    pub response_mode: Option<ActualResponseMode>,
    pub dispatched: Option<bool>,
    pub timing: QualityTiming,
    pub primary: Option<&'a OperationsComponent>,
    pub primary_finality: Option<UsageFactFinality>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QualityOutputRate {
    pub output_tokens: u128,
    pub interval_ms: u128,
    pub valid_samples: u64,
    pub missing_samples: u64,
    pub not_applicable_samples: u64,
}
impl QualityOutputRate {
    pub fn tokens_per_second(self) -> Result<Option<QualityRatio>, QualityError> {
        if self.valid_samples == 0 || self.interval_ms == 0 {
            return Ok(None);
        }
        Ok(Some(QualityRatio {
            numerator: self
                .output_tokens
                .checked_mul(1000)
                .ok_or(StatisticsArithmeticError::Overflow)?,
            denominator: self.interval_ms,
        }))
    }
    pub fn merge(&mut self, other: Self) -> Result<(), QualityError> {
        let next = Self {
            output_tokens: self
                .output_tokens
                .checked_add(other.output_tokens)
                .ok_or(StatisticsArithmeticError::Overflow)?,
            interval_ms: self
                .interval_ms
                .checked_add(other.interval_ms)
                .ok_or(StatisticsArithmeticError::Overflow)?,
            valid_samples: self
                .valid_samples
                .checked_add(other.valid_samples)
                .ok_or(StatisticsArithmeticError::Overflow)?,
            missing_samples: self
                .missing_samples
                .checked_add(other.missing_samples)
                .ok_or(StatisticsArithmeticError::Overflow)?,
            not_applicable_samples: self
                .not_applicable_samples
                .checked_add(other.not_applicable_samples)
                .ok_or(StatisticsArithmeticError::Overflow)?,
        };
        *self = next;
        Ok(())
    }
    fn observe(input: &QualityRequestInput<'_>) -> Self {
        let missing = Self {
            missing_samples: 1,
            ..Self::default()
        };
        let inapplicable = Self {
            not_applicable_samples: 1,
            ..Self::default()
        };
        if input.status != RequestRecordStatus::Success
            || input.operation != RequestOperation::Conversation
            || matches!(
                input.response_mode,
                Some(ActualResponseMode::NonStreaming | ActualResponseMode::NotFormed)
            )
            || input.dispatched == Some(false)
        {
            return inapplicable;
        }
        if input.response_mode.is_none()
            || input.dispatched.is_none()
            || input.primary_finality != Some(UsageFactFinality::Final)
        {
            return missing;
        }
        let Some(primary) = input.primary else {
            return missing;
        };
        if primary.identity().role != UsageComponentRole::Primary {
            return missing;
        }
        let output = primary.tokens().output;
        if output.unknown_samples > 0 || output.known_samples != 1 {
            return missing;
        }
        let (Some(first), Some(total)) = (
            input.timing.first_token_after_ms,
            input.timing.total_duration_ms,
        ) else {
            return missing;
        };
        let Some(interval) = total.checked_sub(first).filter(|v| *v > 0) else {
            return inapplicable;
        };
        Self {
            output_tokens: output.known_sum,
            interval_ms: u128::from(interval),
            valid_samples: 1,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OperationsQualityTotals {
    pub requests: OperationsRequestCounts,
    pub total_duration: QualityMetric,
    /// Each persisted/query row retains its actual response-mode dimension.
    pub first_response: QualityMetric,
    pub ttft: QualityMetric,
    pub output_rate: QualityOutputRate,
    pub end_to_end_output_rate: QualityOutputRate,
}
impl OperationsQualityTotals {
    pub fn observe(
        input: &QualityRequestInput<'_>,
        selection: QualitySelection,
    ) -> Result<Self, QualityError> {
        let timing = input.timing.validate()?;
        if (input.dispatched == Some(false) && timing.upstream_request_sent_after_ms.is_some())
            || (input.response_mode == Some(ActualResponseMode::NotFormed)
                && timing.first_response_body_after_ms.is_some())
        {
            return Err(QualityError::InvalidTiming);
        }
        let mut result = Self {
            requests: OperationsRequestCounts::one(input.status),
            ..Self::default()
        };
        if !selection.accepts(input.status) {
            return Ok(result);
        }
        result.total_duration.add(
            timing
                .total_duration_ms
                .map_or(QualitySample::Missing, QualitySample::Valid),
        )?;
        result.first_response.add(
            if input.response_mode == Some(ActualResponseMode::NotFormed) {
                QualitySample::NotApplicable
            } else {
                timing
                    .first_response_body_after_ms
                    .map_or(QualitySample::Missing, QualitySample::Valid)
            },
        )?;
        result.ttft.add(
            if input.operation != RequestOperation::Conversation || input.dispatched == Some(false)
            {
                QualitySample::NotApplicable
            } else {
                match (
                    timing.upstream_request_sent_after_ms,
                    timing.first_token_after_ms,
                ) {
                    (Some(sent), Some(token)) => QualitySample::Valid(token - sent),
                    _ => QualitySample::Missing,
                }
            },
        )?;
        result.output_rate = QualityOutputRate::observe(input);
        Ok(result)
    }
    pub fn merge(&mut self, other: &Self) -> Result<(), QualityError> {
        let mut next = self.clone();
        next.requests.merge(other.requests).map_err(|e| match e {
            crate::statistics::operations::OperationsError::Arithmetic(e) => {
                QualityError::Arithmetic(e)
            }
            _ => QualityError::InvalidTiming,
        })?;
        next.total_duration.merge(&other.total_duration)?;
        next.first_response.merge(&other.first_response)?;
        next.ttft.merge(&other.ttft)?;
        next.output_rate.merge(other.output_rate)?;
        next.end_to_end_output_rate
            .merge(other.end_to_end_output_rate)?;
        *self = next;
        Ok(())
    }
}
