//! User-bound entry point for Current29 wallet adjustments.
use super::UserRepositoryError;
pub use crate::credit_account::v2::{
    AuditedWalletAdjustmentV2 as AuditedUserWalletAdjustmentResult,
    WalletAdjustmentInputV2 as UserWalletAdjustmentInput,
    WalletAdjustmentResultV2 as UserWalletAdjustmentResult,
};
use crate::{
    credit_account::v2::{WalletRepositoryErrorV2, WalletRepositoryV2},
    operation_audit::DatabaseWalletAdjustmentAudit,
    runtime::DatabaseRuntime,
};
use cyder_domain::credit::{CreditAmountError, v2::CreditErrorV2};
pub struct UserWalletRepository;
impl From<WalletRepositoryErrorV2> for UserRepositoryError {
    fn from(error: WalletRepositoryErrorV2) -> Self {
        match error {
            WalletRepositoryErrorV2::NotFound(id) => Self::NotFound(id),
            WalletRepositoryErrorV2::Database(error) => Self::Database(error),
            WalletRepositoryErrorV2::Persistence(error) => Self::Runtime(error),
            WalletRepositoryErrorV2::Domain(error) => match error {
                CreditErrorV2::Conflict => Self::AdjustmentConflict,
                CreditErrorV2::Overflow => {
                    Self::InvalidAmount(CreditAmountError::ArithmeticOverflow)
                }
                CreditErrorV2::Amount(error) => Self::InvalidAmount(error),
                CreditErrorV2::Invalid(message) => Self::InvalidKey(message.into()),
                CreditErrorV2::Integrity(_) | CreditErrorV2::Calendar(_) => Self::Inconsistent,
            },
        }
    }
}
impl UserWalletRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn adjust(
        database: &DatabaseRuntime,
        input: UserWalletAdjustmentInput,
    ) -> Result<UserWalletAdjustmentResult, UserRepositoryError> {
        Ok(WalletRepositoryV2::adjust(database, input).await?)
    }
    pub async fn adjust_audited(
        database: &DatabaseRuntime,
        input: UserWalletAdjustmentInput,
        audit: DatabaseWalletAdjustmentAudit,
    ) -> Result<AuditedUserWalletAdjustmentResult, UserRepositoryError> {
        Ok(WalletRepositoryV2::adjust_audited(database, input, audit).await?)
    }
}
