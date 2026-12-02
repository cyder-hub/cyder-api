//! User-bound wallet adjustments, independent of management operation records.
use super::UserRepositoryError;
pub use crate::credit_account::{
    WalletAdjustmentInput as UserWalletAdjustmentInput,
    WalletAdjustmentResult as UserWalletAdjustmentResult,
};
use crate::{
    credit_account::{WalletRepository, WalletRepositoryError},
    runtime::DatabaseRuntime,
};
use cyder_domain::credit::{CreditAmountError, wallet::CreditError};
pub struct UserWalletRepository;
impl From<WalletRepositoryError> for UserRepositoryError {
    fn from(error: WalletRepositoryError) -> Self {
        match error {
            WalletRepositoryError::NotFound(id) => Self::NotFound(id),
            WalletRepositoryError::Database(error) => Self::Database(error),
            WalletRepositoryError::Persistence(error) => Self::Runtime(error),
            WalletRepositoryError::Domain(error) => match error {
                CreditError::Conflict => Self::AdjustmentConflict,
                CreditError::Overflow => Self::InvalidAmount(CreditAmountError::ArithmeticOverflow),
                CreditError::Amount(error) => Self::InvalidAmount(error),
                CreditError::Invalid(message) => Self::InvalidKey(message.into()),
                CreditError::Integrity(_) | CreditError::Calendar(_) => Self::Inconsistent,
            },
        }
    }
}
impl UserWalletRepository {
    pub async fn adjust(
        database: &DatabaseRuntime,
        input: UserWalletAdjustmentInput,
    ) -> Result<UserWalletAdjustmentResult, UserRepositoryError> {
        Ok(WalletRepository::adjust(database, input).await?)
    }
}
