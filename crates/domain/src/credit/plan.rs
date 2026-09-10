use chrono::{TimeZone, Utc};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::{
    CreditAmountError, CreditReplenishmentInterval, CreditReplenishmentMode,
    CreditReplenishmentTerms, CreditScheduleError, ManagerAmountMicros, cycle_containing,
    next_cycle,
};

pub const CREDIT_REPLENISHMENT_PLAN_SCHEMA_VERSION: u16 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreditReplenishmentPlanPayload {
    pub mode: CreditReplenishmentMode,
    pub interval: CreditReplenishmentInterval,
    pub grant_amount_micros: Option<i64>,
    pub cap_amount_micros: Option<i64>,
    pub target_amount_micros: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedCreditReplenishmentPlan {
    pub schema_version: u16,
    pub mode: CreditReplenishmentMode,
    pub interval: CreditReplenishmentInterval,
    pub timezone: String,
    pub amount_picos: i64,
    pub cap_amount_picos: Option<i64>,
    pub effective_from: i64,
    pub next_scheduled_at: i64,
}

impl CreditReplenishmentPlanPayload {
    pub fn validate_at(
        &self,
        now_ms: i64,
        timezone: Tz,
    ) -> Result<ValidatedCreditReplenishmentPlan, CreditReplenishmentPlanValidationError> {
        if now_ms < 0 {
            return Err(CreditReplenishmentPlanValidationError::Validation(
                "timestamp must be non-negative",
            ));
        }
        let (amount_picos, cap_amount_picos) = match self.mode {
            CreditReplenishmentMode::FixedGrant => {
                if self.target_amount_micros.is_some() {
                    return Err(CreditReplenishmentPlanValidationError::Validation(
                        "FIXED_GRANT does not accept target_amount_micros",
                    ));
                }
                let grant = ManagerAmountMicros::try_new(self.grant_amount_micros.ok_or(
                    CreditReplenishmentPlanValidationError::Validation(
                        "FIXED_GRANT requires grant_amount_micros",
                    ),
                )?)?
                .to_picos()?;
                let cap = ManagerAmountMicros::try_new(self.cap_amount_micros.ok_or(
                    CreditReplenishmentPlanValidationError::Validation(
                        "FIXED_GRANT requires cap_amount_micros",
                    ),
                )?)?
                .to_picos()?;
                let _ = CreditReplenishmentTerms::fixed_grant(grant, cap)?;
                (grant, Some(cap))
            }
            CreditReplenishmentMode::TopUpTo => {
                if self.grant_amount_micros.is_some() || self.cap_amount_micros.is_some() {
                    return Err(CreditReplenishmentPlanValidationError::Validation(
                        "TOP_UP_TO does not accept grant_amount_micros or cap_amount_micros",
                    ));
                }
                let target = ManagerAmountMicros::try_new(self.target_amount_micros.ok_or(
                    CreditReplenishmentPlanValidationError::Validation(
                        "TOP_UP_TO requires target_amount_micros",
                    ),
                )?)?
                .to_picos()?;
                let _ = CreditReplenishmentTerms::top_up_to(target)?;
                (target, None)
            }
        };
        let instant = Utc.timestamp_millis_opt(now_ms).single().ok_or(
            CreditReplenishmentPlanValidationError::Validation(
                "timestamp is outside the supported calendar range",
            ),
        )?;
        let next = next_cycle(&cycle_containing(self.interval, timezone, instant)?)?;
        Ok(ValidatedCreditReplenishmentPlan {
            schema_version: CREDIT_REPLENISHMENT_PLAN_SCHEMA_VERSION,
            mode: self.mode,
            interval: self.interval,
            timezone: timezone.name().to_string(),
            amount_picos,
            cap_amount_picos,
            effective_from: now_ms,
            next_scheduled_at: next.scheduled_at_ms,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CreditReplenishmentPlanValidationError {
    #[error("credit replenishment plan is invalid: {0}")]
    Validation(&'static str),
    #[error(transparent)]
    Amount(#[from] CreditAmountError),
    #[error(transparent)]
    Schedule(#[from] CreditScheduleError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_payload_is_strict_and_mode_specific() {
        assert!(
            serde_json::from_value::<CreditReplenishmentPlanPayload>(serde_json::json!({
                "mode": "FIXED_GRANT",
                "interval": "DAILY",
                "grant_amount_micros": 10,
                "cap_amount_micros": 100,
                "target_amount_micros": null,
                "workspace_id": 7
            }))
            .is_err()
        );
        let invalid = CreditReplenishmentPlanPayload {
            mode: CreditReplenishmentMode::FixedGrant,
            interval: CreditReplenishmentInterval::Daily,
            grant_amount_micros: Some(10),
            cap_amount_micros: Some(100),
            target_amount_micros: Some(1),
        };
        assert!(matches!(
            invalid.validate_at(1_777_000_000_000, chrono_tz::UTC),
            Err(CreditReplenishmentPlanValidationError::Validation(_))
        ));
    }

    #[test]
    fn plan_payload_preserves_manager_micros_as_integer_picos() {
        let fixed = CreditReplenishmentPlanPayload {
            mode: CreditReplenishmentMode::FixedGrant,
            interval: CreditReplenishmentInterval::Weekly,
            grant_amount_micros: Some(7),
            cap_amount_micros: Some(19),
            target_amount_micros: None,
        }
        .validate_at(1_777_000_000_000, chrono_tz::Asia::Shanghai)
        .unwrap();
        assert_eq!(
            fixed.schema_version,
            CREDIT_REPLENISHMENT_PLAN_SCHEMA_VERSION
        );
        assert_eq!(fixed.amount_picos, 7_000_000);
        assert_eq!(fixed.cap_amount_picos, Some(19_000_000));
        assert_eq!(fixed.timezone, "Asia/Shanghai");

        let top_up = CreditReplenishmentPlanPayload {
            mode: CreditReplenishmentMode::TopUpTo,
            interval: CreditReplenishmentInterval::Monthly,
            grant_amount_micros: None,
            cap_amount_micros: None,
            target_amount_micros: Some(23),
        }
        .validate_at(1_777_000_000_000, chrono_tz::UTC)
        .unwrap();
        assert_eq!(top_up.amount_picos, 23_000_000);
        assert_eq!(top_up.cap_amount_picos, None);
    }
}
