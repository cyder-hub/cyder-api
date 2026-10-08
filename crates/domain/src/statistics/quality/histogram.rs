use std::{collections::BTreeMap, sync::OnceLock};

use serde::{Deserialize, Serialize};

use super::QualityError;
use crate::statistics::StatisticsArithmeticError;

pub const QUALITY_HISTOGRAM_VERSION: u16 = 1;
pub const QUALITY_HISTOGRAM_MAX_MS: u64 = 86_400_000;

/// Inclusive upper bounds; index zero is exclusively the zero-value bucket.
pub fn quality_histogram_bounds() -> &'static [u64] {
    static BOUNDS: OnceLock<Vec<u64>> = OnceLock::new();
    BOUNDS.get_or_init(|| {
        let mut bounds = vec![0, 1];
        while *bounds.last().unwrap() < QUALITY_HISTOGRAM_MAX_MS {
            let previous = *bounds.last().unwrap();
            let next = (previous + 1).max((previous * 105).div_ceil(100));
            bounds.push(next.min(QUALITY_HISTOGRAM_MAX_MS));
        }
        bounds
    })
}

pub fn quality_histogram_bucket(value_ms: u64) -> u16 {
    quality_histogram_bounds().partition_point(|upper| *upper < value_ms) as u16
}

pub fn quality_histogram_interval(bucket: u16) -> Option<(u64, Option<u64>)> {
    let bounds = quality_histogram_bounds();
    let index = usize::from(bucket);
    if index > bounds.len() {
        return None;
    }
    let lower = if index == 0 { 0 } else { bounds[index - 1] + 1 };
    Some((lower, bounds.get(index).copied()))
}

/// Storage input must pass `try_from_snapshot`; counts and exact moments are
/// never accepted merely because deserialization succeeded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualityHistogramSnapshot {
    pub version: u16,
    pub buckets: BTreeMap<u16, u64>,
    pub count: u64,
    pub sum_ms: u128,
    pub min_ms: Option<u64>,
    pub max_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QualityHistogram(QualityHistogramSnapshot);

impl Default for QualityHistogram {
    fn default() -> Self {
        Self(QualityHistogramSnapshot {
            version: QUALITY_HISTOGRAM_VERSION,
            buckets: BTreeMap::new(),
            count: 0,
            sum_ms: 0,
            min_ms: None,
            max_ms: None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum QualityPercentile {
    P95,
    P99,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QualityQuantile {
    pub lower_ms: u64,
    pub upper_ms: Option<u64>,
    pub overflow: bool,
    pub sample_count: u64,
    pub rank: u64,
    pub unstable: bool,
}

/// Exact numerator/denominator, including the unit scale when appropriate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QualityRatio {
    pub numerator: u128,
    pub denominator: u128,
}

impl QualityHistogram {
    pub fn snapshot(&self) -> &QualityHistogramSnapshot {
        &self.0
    }

    pub fn try_from_snapshot(snapshot: QualityHistogramSnapshot) -> Result<Self, QualityError> {
        let invalid = || QualityError::InvalidHistogram;
        if snapshot.version != QUALITY_HISTOGRAM_VERSION {
            return Err(invalid());
        }
        if snapshot.count == 0 {
            return if snapshot.buckets.is_empty()
                && snapshot.sum_ms == 0
                && snapshot.min_ms.is_none()
                && snapshot.max_ms.is_none()
            {
                Ok(Self(snapshot))
            } else {
                Err(invalid())
            };
        }
        let (Some(min), Some(max)) = (snapshot.min_ms, snapshot.max_ms) else {
            return Err(invalid());
        };
        if min > max {
            return Err(invalid());
        }
        let mut count = 0u64;
        let mut lower_sum = 0u128;
        let mut upper_sum = 0u128;
        for (&bucket, &samples) in &snapshot.buckets {
            let (lower, upper) = quality_histogram_interval(bucket).ok_or_else(invalid)?;
            if samples == 0 || upper.unwrap_or(u64::MAX) < min || lower > max {
                return Err(invalid());
            }
            count = count.checked_add(samples).ok_or_else(invalid)?;
            lower_sum = lower_sum
                .checked_add(u128::from(lower.max(min)) * u128::from(samples))
                .ok_or_else(invalid)?;
            upper_sum = upper_sum
                .checked_add(u128::from(upper.unwrap_or(u64::MAX).min(max)) * u128::from(samples))
                .ok_or_else(invalid)?;
        }
        // The exact min and max must each occur, including when they share a
        // bucket. Merely bounding every sample by them would admit bad sums.
        let (max_lower, _) =
            quality_histogram_interval(quality_histogram_bucket(max)).ok_or_else(invalid)?;
        let (_, min_upper) =
            quality_histogram_interval(quality_histogram_bucket(min)).ok_or_else(invalid)?;
        lower_sum = lower_sum
            .checked_add(u128::from(max - max_lower.max(min)))
            .ok_or_else(invalid)?;
        upper_sum = upper_sum
            .checked_sub(u128::from(min_upper.unwrap_or(u64::MAX).min(max) - min))
            .ok_or_else(invalid)?;
        if count != snapshot.count
            || !snapshot
                .buckets
                .contains_key(&quality_histogram_bucket(min))
            || !snapshot
                .buckets
                .contains_key(&quality_histogram_bucket(max))
            || !(lower_sum..=upper_sum).contains(&snapshot.sum_ms)
            || (count == 1 && (min != max || snapshot.sum_ms != u128::from(min)))
        {
            return Err(invalid());
        }
        Ok(Self(snapshot))
    }

    pub fn add(&mut self, value_ms: u64) -> Result<(), QualityError> {
        let bucket = quality_histogram_bucket(value_ms);
        let current = self.0.buckets.get(&bucket).copied().unwrap_or(0);
        let next_bucket = current
            .checked_add(1)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        let count = self
            .0
            .count
            .checked_add(1)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        let sum = self
            .0
            .sum_ms
            .checked_add(u128::from(value_ms))
            .ok_or(StatisticsArithmeticError::Overflow)?;
        self.0.buckets.insert(bucket, next_bucket);
        self.0.count = count;
        self.0.sum_ms = sum;
        self.0.min_ms = Some(self.0.min_ms.map_or(value_ms, |v| v.min(value_ms)));
        self.0.max_ms = Some(self.0.max_ms.map_or(value_ms, |v| v.max(value_ms)));
        Ok(())
    }

    pub fn merge(&mut self, other: &Self) -> Result<(), QualityError> {
        let mut next = self.clone();
        next.0.count = next
            .0
            .count
            .checked_add(other.0.count)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        next.0.sum_ms = next
            .0
            .sum_ms
            .checked_add(other.0.sum_ms)
            .ok_or(StatisticsArithmeticError::Overflow)?;
        for (&bucket, &count) in &other.0.buckets {
            let value = next.0.buckets.entry(bucket).or_default();
            *value = value
                .checked_add(count)
                .ok_or(StatisticsArithmeticError::Overflow)?;
        }
        if let Some(min) = other.0.min_ms {
            next.0.min_ms = Some(next.0.min_ms.map_or(min, |v| v.min(min)));
        }
        if let Some(max) = other.0.max_ms {
            next.0.max_ms = Some(next.0.max_ms.map_or(max, |v| v.max(max)));
        }
        *self = next;
        Ok(())
    }

    pub fn mean_ms(&self) -> Option<QualityRatio> {
        (self.0.count > 0).then_some(QualityRatio {
            numerator: self.0.sum_ms,
            denominator: u128::from(self.0.count),
        })
    }

    pub fn quantile(&self, percentile: QualityPercentile) -> Option<QualityQuantile> {
        if self.0.count == 0 {
            return None;
        }
        let (percent, minimum) = match percentile {
            QualityPercentile::P95 => (95u128, 20),
            QualityPercentile::P99 => (99u128, 100),
        };
        let rank = (u128::from(self.0.count) * percent).div_ceil(100) as u64;
        let mut cumulative = 0u64;
        for (&bucket, &count) in &self.0.buckets {
            cumulative += count; // sealed histogram guarantees total <= u64::MAX
            if cumulative >= rank {
                let (lower_ms, upper_ms) = quality_histogram_interval(bucket)?;
                return Some(QualityQuantile {
                    lower_ms,
                    upper_ms,
                    overflow: upper_ms.is_none(),
                    sample_count: self.0.count,
                    rank,
                    unstable: self.0.count < minimum,
                });
            }
        }
        None
    }
}
