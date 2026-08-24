use std::{fmt, str::FromStr};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

use super::rate_card::MULTIPLIER_SCALE;

pub const PROMOTION_SCHEMA_VERSION: u16 = 1;
pub const MAX_PROMOTION_NAME_CHARS: usize = 120;
pub const MAX_PROMOTION_DESCRIPTION_CHARS: usize = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PromotionScope {
    Provider,
    Model,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PromotionTarget {
    Provider { provider_id: i64 },
    Model { model_id: i64 },
}

impl PromotionTarget {
    pub fn provider(provider_id: i64) -> Result<Self, PromotionValidationError> {
        validate_positive_id(provider_id, "provider_id")?;
        Ok(Self::Provider { provider_id })
    }

    pub fn model(model_id: i64) -> Result<Self, PromotionValidationError> {
        validate_positive_id(model_id, "model_id")?;
        Ok(Self::Model { model_id })
    }

    pub const fn scope(self) -> PromotionScope {
        match self {
            Self::Provider { .. } => PromotionScope::Provider,
            Self::Model { .. } => PromotionScope::Model,
        }
    }

    pub const fn target_id(self) -> i64 {
        match self {
            Self::Provider { provider_id } => provider_id,
            Self::Model { model_id } => model_id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PromotionMultiplier(i64);

impl PromotionMultiplier {
    pub fn from_ppm(value: i64) -> Result<Self, PromotionMultiplierParseError> {
        if !(0..=MULTIPLIER_SCALE).contains(&value) {
            return Err(PromotionMultiplierParseError);
        }
        Ok(Self(value))
    }

    pub const fn ppm(self) -> i64 {
        self.0
    }

    pub fn as_decimal_string(self) -> String {
        if self.0 == MULTIPLIER_SCALE {
            return "1".to_string();
        }
        if self.0 == 0 {
            return "0".to_string();
        }
        let fractional = format!("{:06}", self.0);
        format!("0.{}", fractional.trim_end_matches('0'))
    }
}

impl fmt::Display for PromotionMultiplier {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.as_decimal_string())
    }
}

impl FromStr for PromotionMultiplier {
    type Err = PromotionMultiplierParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (whole, fractional) = match value.split_once('.') {
            Some((whole, fractional)) => (whole, Some(fractional)),
            None => (value, None),
        };
        if whole.is_empty()
            || !whole.bytes().all(|byte| byte.is_ascii_digit())
            || fractional.is_some_and(|digits| {
                digits.is_empty()
                    || digits.len() > 6
                    || !digits.bytes().all(|byte| byte.is_ascii_digit())
            })
        {
            return Err(PromotionMultiplierParseError);
        }

        match whole {
            "0" => {
                let digits = fractional.unwrap_or("");
                let mut padded = digits.to_string();
                padded.extend(std::iter::repeat_n('0', 6 - digits.len()));
                let ppm = if padded.is_empty() {
                    0
                } else {
                    padded.parse().map_err(|_| PromotionMultiplierParseError)?
                };
                Self::from_ppm(ppm)
            }
            "1" if fractional.is_none_or(|digits| digits.bytes().all(|byte| byte == b'0')) => {
                Self::from_ppm(MULTIPLIER_SCALE)
            }
            _ => Err(PromotionMultiplierParseError),
        }
    }
}

impl Serialize for PromotionMultiplier {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.as_decimal_string())
    }
}

impl<'de> Deserialize<'de> for PromotionMultiplier {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        String::deserialize(deserializer)?
            .parse()
            .map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
#[error(
    "promotion multiplier must be a decimal string between 0 and 1 with at most six fractional digits"
)]
pub struct PromotionMultiplierParseError;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PromotionMetadata {
    name: String,
    description: Option<String>,
}

impl PromotionMetadata {
    pub fn try_new(
        name: impl Into<String>,
        description: Option<String>,
    ) -> Result<Self, PromotionValidationError> {
        let name = name.into().trim().to_string();
        if name.is_empty() || name.chars().count() > MAX_PROMOTION_NAME_CHARS {
            return Err(PromotionValidationError::InvalidName);
        }
        if name.chars().any(char::is_control) {
            return Err(PromotionValidationError::ControlCharacter("name"));
        }
        if let Some(value) = &description {
            if value.chars().count() > MAX_PROMOTION_DESCRIPTION_CHARS {
                return Err(PromotionValidationError::DescriptionTooLong);
            }
            if value.chars().any(char::is_control) {
                return Err(PromotionValidationError::ControlCharacter("description"));
            }
        }
        Ok(Self { name, description })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PromotionPhase {
    Future,
    Current,
    Historical,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PromotionSnapshot {
    id: i64,
    revision: i64,
    target: PromotionTarget,
    multiplier: PromotionMultiplier,
    starts_at: i64,
    ends_at: Option<i64>,
    cancelled_at: Option<i64>,
    terminated_at: Option<i64>,
}

impl PromotionSnapshot {
    #[allow(clippy::too_many_arguments)]
    pub fn try_new(
        id: i64,
        revision: i64,
        target: PromotionTarget,
        multiplier: PromotionMultiplier,
        starts_at: i64,
        ends_at: Option<i64>,
        cancelled_at: Option<i64>,
        terminated_at: Option<i64>,
    ) -> Result<Self, PromotionValidationError> {
        validate_positive_id(id, "promotion_id")?;
        if revision < 0 {
            return Err(PromotionValidationError::InvalidRevision);
        }
        validate_timestamp(starts_at)?;
        if let Some(value) = ends_at {
            validate_timestamp(value)?;
            if value <= starts_at {
                return Err(PromotionValidationError::InvalidInterval);
            }
        }
        if cancelled_at.is_some() && terminated_at.is_some() {
            return Err(PromotionValidationError::ConflictingTerminalState);
        }
        if let Some(value) = cancelled_at {
            validate_timestamp(value)?;
        }
        if let Some(value) = terminated_at {
            validate_timestamp(value)?;
            if ends_at != Some(value) {
                return Err(PromotionValidationError::TerminationDoesNotMatchEnd);
            }
        }
        Ok(Self {
            id,
            revision,
            target,
            multiplier,
            starts_at,
            ends_at,
            cancelled_at,
            terminated_at,
        })
    }

    pub const fn id(&self) -> i64 {
        self.id
    }

    pub const fn revision(&self) -> i64 {
        self.revision
    }

    pub const fn target(&self) -> PromotionTarget {
        self.target
    }

    pub const fn multiplier(&self) -> PromotionMultiplier {
        self.multiplier
    }

    pub const fn starts_at(&self) -> i64 {
        self.starts_at
    }

    pub const fn ends_at(&self) -> Option<i64> {
        self.ends_at
    }

    pub const fn cancelled_at(&self) -> Option<i64> {
        self.cancelled_at
    }

    pub const fn terminated_at(&self) -> Option<i64> {
        self.terminated_at
    }

    pub fn phase_at(&self, now: i64) -> Result<PromotionPhase, PromotionValidationError> {
        validate_timestamp(now)?;
        if self.cancelled_at.is_some() {
            return Ok(PromotionPhase::Cancelled);
        }
        if now < self.starts_at {
            return Ok(PromotionPhase::Future);
        }
        if self.ends_at.is_some_and(|ends_at| now >= ends_at) {
            return Ok(PromotionPhase::Historical);
        }
        Ok(PromotionPhase::Current)
    }

    pub fn is_effective_at(&self, pricing_at: i64) -> bool {
        self.cancelled_at.is_none()
            && pricing_at >= self.starts_at
            && self.ends_at.is_none_or(|ends_at| pricing_at < ends_at)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum PromotionValidationError {
    #[error("promotion name must contain between 1 and 120 Unicode characters after trimming")]
    InvalidName,
    #[error("promotion description must contain at most 1000 Unicode characters")]
    DescriptionTooLong,
    #[error("promotion {0} must not contain control characters")]
    ControlCharacter(&'static str),
    #[error("{0} must be a positive identifier")]
    InvalidIdentifier(&'static str),
    #[error("promotion revision must be non-negative")]
    InvalidRevision,
    #[error("promotion timestamp must be a representable non-negative UTC millisecond timestamp")]
    InvalidTimestamp,
    #[error("promotion ends_at must be later than starts_at")]
    InvalidInterval,
    #[error("promotion cannot be both cancelled and terminated")]
    ConflictingTerminalState,
    #[error("promotion terminated_at must equal ends_at")]
    TerminationDoesNotMatchEnd,
}

fn validate_positive_id(value: i64, field: &'static str) -> Result<(), PromotionValidationError> {
    if value <= 0 {
        return Err(PromotionValidationError::InvalidIdentifier(field));
    }
    Ok(())
}

fn validate_timestamp(value: i64) -> Result<(), PromotionValidationError> {
    if value < 0 || DateTime::<Utc>::from_timestamp_millis(value).is_none() {
        return Err(PromotionValidationError::InvalidTimestamp);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplier_decimal_contract_is_exact_and_canonical() {
        for (input, ppm, canonical) in [
            ("0", 0, "0"),
            ("0.000001", 1, "0.000001"),
            ("0.1", 100_000, "0.1"),
            ("0.500000", 500_000, "0.5"),
            ("1.000000", 1_000_000, "1"),
        ] {
            let multiplier: PromotionMultiplier = input.parse().unwrap();
            assert_eq!(multiplier.ppm(), ppm);
            assert_eq!(multiplier.to_string(), canonical);
            assert_eq!(
                serde_json::to_string(&multiplier).unwrap(),
                format!("\"{canonical}\"")
            );
        }

        for input in [
            "",
            ".5",
            "00",
            "01",
            "1.1",
            "-0.1",
            "+0.1",
            "0.0000001",
            "0.",
            " 0.5 ",
            "NaN",
        ] {
            assert_eq!(
                input.parse::<PromotionMultiplier>(),
                Err(PromotionMultiplierParseError)
            );
        }
    }

    #[test]
    fn target_is_xor_and_metadata_enforces_unicode_contract() {
        let provider = PromotionTarget::provider(4).unwrap();
        let model = PromotionTarget::model(7).unwrap();
        assert_eq!(provider.scope(), PromotionScope::Provider);
        assert_eq!(provider.target_id(), 4);
        assert_eq!(model.scope(), PromotionScope::Model);
        assert_eq!(model.target_id(), 7);
        assert!(PromotionTarget::provider(0).is_err());
        assert!(PromotionTarget::model(-1).is_err());

        let metadata =
            PromotionMetadata::try_new("  六一优惠  ", Some("说明".to_string())).unwrap();
        assert_eq!(metadata.name(), "六一优惠");
        assert_eq!(metadata.description(), Some("说明"));
        assert!(PromotionMetadata::try_new("   ", None).is_err());
        assert!(PromotionMetadata::try_new("x\ny", None).is_err());
        assert!(PromotionMetadata::try_new("x", Some("bad\ttext".to_string())).is_err());
    }

    #[test]
    fn snapshot_uses_half_open_utc_interval_and_derived_phase() {
        let snapshot = PromotionSnapshot::try_new(
            1,
            0,
            PromotionTarget::provider(2).unwrap(),
            "0.8".parse().unwrap(),
            1_000,
            Some(2_000),
            None,
            None,
        )
        .unwrap();
        assert_eq!(snapshot.phase_at(999).unwrap(), PromotionPhase::Future);
        assert_eq!(snapshot.phase_at(1_000).unwrap(), PromotionPhase::Current);
        assert!(snapshot.is_effective_at(1_999));
        assert!(!snapshot.is_effective_at(2_000));
        assert_eq!(
            snapshot.phase_at(2_000).unwrap(),
            PromotionPhase::Historical
        );

        let cancelled = PromotionSnapshot::try_new(
            2,
            1,
            PromotionTarget::model(3).unwrap(),
            "0".parse().unwrap(),
            3_000,
            None,
            Some(2_500),
            None,
        )
        .unwrap();
        assert_eq!(
            cancelled.phase_at(2_000).unwrap(),
            PromotionPhase::Cancelled
        );
        assert!(!cancelled.is_effective_at(3_000));
    }
}
