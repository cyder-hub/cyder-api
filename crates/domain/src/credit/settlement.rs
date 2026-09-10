use serde::Serialize;
use thiserror::Error;

use crate::{
    cost::rating::RatingStatus,
    enums::{
        AccountCurrency, BillingMode, CostNonBillableReason, CreditSettlementStatus,
        CreditTransactionKind,
    },
    fx::{FxRatio, FxRatioError},
};

pub const CREDIT_SETTLEMENT_SCHEMA_VERSION: u16 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CreditSettlementFailureReason {
    Unrated,
    RatingFailed,
    FxConversionOverflow,
}

impl CreditSettlementFailureReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unrated => "UNRATED",
            Self::RatingFailed => "RATING_FAILED",
            Self::FxConversionOverflow => "FX_CONVERSION_OVERFLOW",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CreditSettlementDraft {
    pub schema_version: u16,
    pub api_key_id: i64,
    pub credit_account_id: i64,
    pub fx_rate_fact_id: i64,
    pub status: CreditSettlementStatus,
    pub account_currency: AccountCurrency,
    pub converted_amount_picos: Option<i64>,
    pub failure_reason: Option<CreditSettlementFailureReason>,
}

impl CreditSettlementDraft {
    pub fn validate(&self) -> Result<(), SettlementContractError> {
        if self.schema_version != CREDIT_SETTLEMENT_SCHEMA_VERSION {
            return Err(SettlementContractError::UnsupportedSchemaVersion);
        }
        if self.api_key_id <= 0 || self.credit_account_id <= 0 || self.fx_rate_fact_id <= 0 {
            return Err(SettlementContractError::InvalidIdentity);
        }
        let valid = match self.status {
            CreditSettlementStatus::Settled | CreditSettlementStatus::PartiallySettled => {
                self.converted_amount_picos
                    .is_some_and(|amount| amount >= 0)
                    && self.failure_reason.is_none()
            }
            CreditSettlementStatus::Unsettled => {
                self.converted_amount_picos.is_none() && self.failure_reason.is_some()
            }
        };
        if valid {
            Ok(())
        } else {
            Err(SettlementContractError::InvalidSettlementShape)
        }
    }

    pub const fn adds_unknown_exposure(&self) -> bool {
        matches!(
            self.status,
            CreditSettlementStatus::PartiallySettled | CreditSettlementStatus::Unsettled
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct CreditTransactionDraft {
    pub kind: CreditTransactionKind,
    pub amount_picos: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct CreditProjectionMutationDraft {
    pub available_amount_delta_picos: i64,
    pub consumed_amount_delta_picos: i64,
    pub unknown_exposure_delta: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalCreditSettlementDraft {
    pub settlement: CreditSettlementDraft,
    pub transaction: Option<CreditTransactionDraft>,
    pub projection: CreditProjectionMutationDraft,
}

impl TerminalCreditSettlementDraft {
    #[allow(clippy::too_many_arguments)]
    pub fn from_metered_cost(
        api_key_id: i64,
        credit_account_id: i64,
        fx_rate_fact_id: i64,
        account_currency: AccountCurrency,
        ratio: FxRatio,
        rating_status: RatingStatus,
        source_amount_picos: Option<i64>,
    ) -> Result<Self, SettlementContractError> {
        if api_key_id <= 0 || credit_account_id <= 0 || fx_rate_fact_id <= 0 {
            return Err(SettlementContractError::InvalidIdentity);
        }
        let basis = SettlementBasis::from_metered_rating(rating_status, source_amount_picos)?;
        let (status, converted_amount_picos, failure_reason) = match basis.source_amount_picos {
            Some(source_amount_picos) => match ratio.convert_picos(source_amount_picos) {
                Ok(converted) => (basis.status, Some(converted), None),
                Err(FxRatioError::ArithmeticOverflow) => (
                    CreditSettlementStatus::Unsettled,
                    None,
                    Some(CreditSettlementFailureReason::FxConversionOverflow),
                ),
                Err(FxRatioError::NegativeAmount | FxRatioError::NonPositiveRate) => {
                    return Err(SettlementContractError::InvalidFxConversion);
                }
            },
            None => (
                CreditSettlementStatus::Unsettled,
                None,
                Some(match rating_status {
                    RatingStatus::Unrated => CreditSettlementFailureReason::Unrated,
                    RatingStatus::RatingFailed => CreditSettlementFailureReason::RatingFailed,
                    _ => return Err(SettlementContractError::RatingAmountMismatch),
                }),
            ),
        };
        let unknown_exposure_delta = if status == CreditSettlementStatus::Settled {
            0
        } else {
            1
        };
        let transaction = converted_amount_picos
            .filter(|amount| *amount > 0)
            .map(|amount| {
                amount
                    .checked_neg()
                    .map(|amount_picos| CreditTransactionDraft {
                        kind: CreditTransactionKind::CostDebit,
                        amount_picos,
                    })
                    .ok_or(SettlementContractError::ArithmeticOverflow)
            })
            .transpose()?;
        let debit = converted_amount_picos.unwrap_or_default();
        Ok(Self {
            settlement: CreditSettlementDraft {
                schema_version: CREDIT_SETTLEMENT_SCHEMA_VERSION,
                api_key_id,
                credit_account_id,
                fx_rate_fact_id,
                status,
                account_currency,
                converted_amount_picos,
                failure_reason,
            },
            transaction,
            projection: CreditProjectionMutationDraft {
                available_amount_delta_picos: debit
                    .checked_neg()
                    .ok_or(SettlementContractError::ArithmeticOverflow)?,
                consumed_amount_delta_picos: debit,
                unknown_exposure_delta,
            },
        })
        .inspect(|draft| {
            debug_assert!(draft.settlement.validate().is_ok());
        })
    }

    pub const fn is_unknown(&self) -> bool {
        self.settlement.adds_unknown_exposure()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BillingContract {
    Free {
        rating_status: RatingStatus,
        non_billable_reason: CostNonBillableReason,
    },
    Metered,
}

impl BillingContract {
    pub const fn for_mode(mode: BillingMode) -> Self {
        match mode {
            BillingMode::Free => Self::Free {
                rating_status: RatingStatus::NotBillable,
                non_billable_reason: CostNonBillableReason::ModelFree,
            },
            BillingMode::Metered => Self::Metered,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettlementBasis {
    pub status: CreditSettlementStatus,
    pub source_amount_picos: Option<i64>,
    pub unknown_exposure_delta: u64,
}

impl SettlementBasis {
    pub fn from_metered_rating(
        status: RatingStatus,
        source_amount_picos: Option<i64>,
    ) -> Result<Self, SettlementContractError> {
        if source_amount_picos.is_some_and(|value| value < 0) {
            return Err(SettlementContractError::NegativeSourceAmount);
        }
        match (status, source_amount_picos) {
            (RatingStatus::Rated, Some(source_amount_picos)) => Ok(Self {
                status: CreditSettlementStatus::Settled,
                source_amount_picos: Some(source_amount_picos),
                unknown_exposure_delta: 0,
            }),
            (RatingStatus::PartiallyRated, Some(source_amount_picos)) => Ok(Self {
                status: CreditSettlementStatus::PartiallySettled,
                source_amount_picos: Some(source_amount_picos),
                unknown_exposure_delta: 1,
            }),
            (RatingStatus::Unrated | RatingStatus::RatingFailed, None) => Ok(Self {
                status: CreditSettlementStatus::Unsettled,
                source_amount_picos: None,
                unknown_exposure_delta: 1,
            }),
            (RatingStatus::NotBillable, _) => Err(SettlementContractError::NotBillableIsNotMetered),
            _ => Err(SettlementContractError::RatingAmountMismatch),
        }
    }

    pub fn debit_delta_picos(
        self,
        converted_amount_picos: i64,
    ) -> Result<i64, SettlementContractError> {
        if converted_amount_picos < 0 {
            return Err(SettlementContractError::NegativeConvertedAmount);
        }
        converted_amount_picos
            .checked_neg()
            .ok_or(SettlementContractError::ArithmeticOverflow)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum SettlementContractError {
    #[error("unsupported credit settlement schema version")]
    UnsupportedSchemaVersion,
    #[error("settlement account and FX fact identifiers must be positive")]
    InvalidIdentity,
    #[error("metered source cost must be non-negative")]
    NegativeSourceAmount,
    #[error("rating status and source amount nullability disagree")]
    RatingAmountMismatch,
    #[error("NOT_BILLABLE facts do not create credit settlements")]
    NotBillableIsNotMetered,
    #[error("converted settlement amount must be non-negative")]
    NegativeConvertedAmount,
    #[error("settlement arithmetic overflow")]
    ArithmeticOverflow,
    #[error("settlement FX conversion violated the frozen positive-ratio contract")]
    InvalidFxConversion,
    #[error("settlement status, amount, and failure reason disagree")]
    InvalidSettlementShape,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_and_metered_billing_modes_are_exhaustive_and_model_free_is_explicit() {
        assert_eq!(
            BillingContract::for_mode(BillingMode::Free),
            BillingContract::Free {
                rating_status: RatingStatus::NotBillable,
                non_billable_reason: CostNonBillableReason::ModelFree,
            }
        );
        assert_eq!(
            BillingContract::for_mode(BillingMode::Metered),
            BillingContract::Metered
        );
    }

    #[test]
    fn metered_rating_maps_to_all_three_settlement_states_without_zeroing_unknowns() {
        assert_eq!(
            SettlementBasis::from_metered_rating(RatingStatus::Rated, Some(0)),
            Ok(SettlementBasis {
                status: CreditSettlementStatus::Settled,
                source_amount_picos: Some(0),
                unknown_exposure_delta: 0,
            })
        );
        assert_eq!(
            SettlementBasis::from_metered_rating(RatingStatus::PartiallyRated, Some(7)),
            Ok(SettlementBasis {
                status: CreditSettlementStatus::PartiallySettled,
                source_amount_picos: Some(7),
                unknown_exposure_delta: 1,
            })
        );
        for status in [RatingStatus::Unrated, RatingStatus::RatingFailed] {
            assert_eq!(
                SettlementBasis::from_metered_rating(status, None),
                Ok(SettlementBasis {
                    status: CreditSettlementStatus::Unsettled,
                    source_amount_picos: None,
                    unknown_exposure_delta: 1,
                })
            );
        }
        assert_eq!(
            SettlementBasis::from_metered_rating(RatingStatus::NotBillable, None),
            Err(SettlementContractError::NotBillableIsNotMetered)
        );
    }

    #[test]
    fn settlement_rejects_invalid_amount_shapes_and_owns_the_debit_sign() {
        assert_eq!(
            SettlementBasis::from_metered_rating(RatingStatus::Rated, None),
            Err(SettlementContractError::RatingAmountMismatch)
        );
        assert_eq!(
            SettlementBasis::from_metered_rating(RatingStatus::Unrated, Some(0)),
            Err(SettlementContractError::RatingAmountMismatch)
        );
        assert_eq!(
            SettlementBasis::from_metered_rating(RatingStatus::Rated, Some(-1)),
            Err(SettlementContractError::NegativeSourceAmount)
        );
        let basis = SettlementBasis::from_metered_rating(RatingStatus::Rated, Some(4)).unwrap();
        assert_eq!(basis.debit_delta_picos(0), Ok(0));
        assert_eq!(basis.debit_delta_picos(4), Ok(-4));
        assert_eq!(
            basis.debit_delta_picos(-1),
            Err(SettlementContractError::NegativeConvertedAmount)
        );
    }

    #[test]
    fn terminal_settlement_draft_covers_positive_zero_partial_unknown_and_overflow() {
        let positive = TerminalCreditSettlementDraft::from_metered_cost(
            9,
            10,
            20,
            AccountCurrency::Cny,
            FxRatio::try_new(7, 1).unwrap(),
            RatingStatus::Rated,
            Some(3),
        )
        .unwrap();
        assert_eq!(positive.settlement.status, CreditSettlementStatus::Settled);
        assert_eq!(
            positive.settlement.schema_version,
            CREDIT_SETTLEMENT_SCHEMA_VERSION
        );
        assert_eq!(positive.settlement.api_key_id, 9);
        assert_eq!(positive.settlement.converted_amount_picos, Some(21));
        assert_eq!(positive.transaction.unwrap().amount_picos, -21);
        assert_eq!(positive.projection.available_amount_delta_picos, -21);
        assert_eq!(positive.projection.consumed_amount_delta_picos, 21);
        assert!(!positive.is_unknown());

        let zero = TerminalCreditSettlementDraft::from_metered_cost(
            9,
            10,
            20,
            AccountCurrency::Usd,
            FxRatio::same_currency(),
            RatingStatus::Rated,
            Some(0),
        )
        .unwrap();
        assert!(zero.transaction.is_none());
        assert_eq!(zero.settlement.converted_amount_picos, Some(0));
        assert_eq!(zero.projection.available_amount_delta_picos, 0);

        let partial = TerminalCreditSettlementDraft::from_metered_cost(
            9,
            10,
            20,
            AccountCurrency::Cny,
            FxRatio::try_new(7, 1).unwrap(),
            RatingStatus::PartiallyRated,
            Some(2),
        )
        .unwrap();
        assert_eq!(
            partial.settlement.status,
            CreditSettlementStatus::PartiallySettled
        );
        assert!(partial.settlement.adds_unknown_exposure());
        assert_eq!(partial.transaction.unwrap().amount_picos, -14);

        for (status, reason) in [
            (
                RatingStatus::Unrated,
                CreditSettlementFailureReason::Unrated,
            ),
            (
                RatingStatus::RatingFailed,
                CreditSettlementFailureReason::RatingFailed,
            ),
        ] {
            let unknown = TerminalCreditSettlementDraft::from_metered_cost(
                9,
                10,
                20,
                AccountCurrency::Cny,
                FxRatio::try_new(7, 1).unwrap(),
                status,
                None,
            )
            .unwrap();
            assert_eq!(unknown.settlement.status, CreditSettlementStatus::Unsettled);
            assert_eq!(unknown.settlement.failure_reason, Some(reason));
            assert!(unknown.transaction.is_none());
            assert_eq!(unknown.projection.unknown_exposure_delta, 1);
        }

        let overflow = TerminalCreditSettlementDraft::from_metered_cost(
            9,
            10,
            20,
            AccountCurrency::Cny,
            FxRatio::try_new(i64::MAX, 1).unwrap(),
            RatingStatus::Rated,
            Some(i64::MAX),
        )
        .unwrap();
        assert_eq!(
            overflow.settlement.status,
            CreditSettlementStatus::Unsettled
        );
        assert_eq!(
            overflow.settlement.failure_reason,
            Some(CreditSettlementFailureReason::FxConversionOverflow)
        );
        assert!(overflow.transaction.is_none());
    }

    #[test]
    fn terminal_settlement_row_shape_is_closed_and_versioned() {
        let valid = CreditSettlementDraft {
            schema_version: CREDIT_SETTLEMENT_SCHEMA_VERSION,
            api_key_id: 9,
            credit_account_id: 10,
            fx_rate_fact_id: 20,
            status: CreditSettlementStatus::Unsettled,
            account_currency: AccountCurrency::Usd,
            converted_amount_picos: None,
            failure_reason: Some(CreditSettlementFailureReason::Unrated),
        };
        assert_eq!(valid.validate(), Ok(()));

        let mut invalid = valid.clone();
        invalid.schema_version += 1;
        assert_eq!(
            invalid.validate(),
            Err(SettlementContractError::UnsupportedSchemaVersion)
        );
        invalid = valid.clone();
        invalid.converted_amount_picos = Some(0);
        assert_eq!(
            invalid.validate(),
            Err(SettlementContractError::InvalidSettlementShape)
        );
        invalid = valid;
        invalid.api_key_id = 0;
        assert_eq!(
            invalid.validate(),
            Err(SettlementContractError::InvalidIdentity)
        );
    }
}
