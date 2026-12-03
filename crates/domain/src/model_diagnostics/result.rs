use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use thiserror::Error;

use crate::{cost::rate_card::CurrencyCode, enums::RequestRecordStatus};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticExecutionStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Interrupted,
    NotExecuted,
    NotApplicable,
}

impl DiagnosticExecutionStatus {
    pub const ALL: [Self; 7] = [
        Self::Pending,
        Self::Running,
        Self::Succeeded,
        Self::Failed,
        Self::Interrupted,
        Self::NotExecuted,
        Self::NotApplicable,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticAssertionStatus {
    NotEvaluated,
    Passed,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticCaseResult {
    pub status: DiagnosticExecutionStatus,
    pub request_statuses: Vec<RequestRecordStatus>,
    pub assertion_status: DiagnosticAssertionStatus,
    pub cost: DiagnosticCostSummary,
}

impl DiagnosticCaseResult {
    pub fn passed(&self) -> bool {
        self.status == DiagnosticExecutionStatus::Succeeded
            && !self.request_statuses.is_empty()
            && self
                .request_statuses
                .iter()
                .all(|status| *status == RequestRecordStatus::Success)
            && self.assertion_status == DiagnosticAssertionStatus::Passed
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ExactPicos(i128);

impl ExactPicos {
    pub const ZERO: Self = Self(0);

    pub fn try_new(value: i128) -> Result<Self, ExactPicosError> {
        if value < 0 {
            return Err(ExactPicosError::NegativeAmount);
        }
        Ok(Self(value))
    }

    pub const fn get(self) -> i128 {
        self.0
    }

    pub fn checked_add(self, other: Self) -> Result<Self, ExactPicosError> {
        self.0
            .checked_add(other.0)
            .ok_or(ExactPicosError::Overflow)
            .and_then(Self::try_new)
    }
}

impl Serialize for ExactPicos {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for ExactPicos {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        let parsed = value
            .parse::<i128>()
            .map_err(|_| de::Error::custom("amount_picos must be a canonical integer string"))?;
        if parsed.to_string() != value {
            return Err(de::Error::custom(
                "amount_picos must be a canonical integer string",
            ));
        }
        Self::try_new(parsed).map_err(de::Error::custom)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ExactPicosError {
    #[error("diagnostic cost cannot be negative")]
    NegativeAmount,
    #[error("diagnostic cost arithmetic overflow")]
    Overflow,
    #[error("known diagnostic cost requires a currency")]
    CurrencyRequired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticCostSource {
    Primary,
    HostedImageTool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticCostComponent {
    pub request_id: String,
    pub source: DiagnosticCostSource,
    pub currency: Option<CurrencyCode>,
    pub amount_picos: Option<i64>,
    pub pricing_complete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CostCompleteness {
    Complete,
    Partial,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagnosticCostExemption {
    CostDisabled,
    NoEffectiveRateCard,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticMoneyTotal {
    pub currency: CurrencyCode,
    pub amount_picos: ExactPicos,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DiagnosticCostSummary {
    pub completeness: CostCompleteness,
    pub known_totals: Vec<DiagnosticMoneyTotal>,
    pub unknown_component_count: u32,
    pub incomplete_component_count: u32,
    pub request_ids: Vec<String>,
    pub sources: Vec<DiagnosticCostSource>,
}

impl DiagnosticCostSummary {
    pub fn from_components(
        components: &[DiagnosticCostComponent],
    ) -> Result<Self, ExactPicosError> {
        let mut totals = BTreeMap::<CurrencyCode, ExactPicos>::new();
        let mut unknown_component_count = 0u32;
        let mut incomplete_component_count = 0u32;
        let mut request_ids = BTreeSet::new();
        let mut sources = BTreeSet::new();
        for component in components {
            request_ids.insert(component.request_id.clone());
            sources.insert(component.source);
            match (component.currency.clone(), component.amount_picos) {
                (Some(currency), Some(amount)) => {
                    let amount = ExactPicos::try_new(i128::from(amount))?;
                    let current = totals.get(&currency).copied().unwrap_or(ExactPicos::ZERO);
                    totals.insert(currency, current.checked_add(amount)?);
                    if !component.pricing_complete {
                        incomplete_component_count = incomplete_component_count
                            .checked_add(1)
                            .ok_or(ExactPicosError::Overflow)?;
                    }
                }
                (None, Some(_)) => return Err(ExactPicosError::CurrencyRequired),
                (_, None) => {
                    unknown_component_count = unknown_component_count
                        .checked_add(1)
                        .ok_or(ExactPicosError::Overflow)?;
                }
            }
        }
        let completeness = if components.is_empty() {
            CostCompleteness::Unknown
        } else if unknown_component_count == 0 && incomplete_component_count == 0 {
            CostCompleteness::Complete
        } else if totals.is_empty() {
            CostCompleteness::Unknown
        } else {
            CostCompleteness::Partial
        };
        Ok(Self {
            completeness,
            known_totals: totals
                .into_iter()
                .map(|(currency, amount_picos)| DiagnosticMoneyTotal {
                    currency,
                    amount_picos,
                })
                .collect(),
            unknown_component_count,
            incomplete_component_count,
            request_ids: request_ids.into_iter().collect(),
            sources: sources.into_iter().collect(),
        })
    }
}
