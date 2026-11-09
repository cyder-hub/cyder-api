use super::{CreditAdjustmentOperation, CreditTransactionKind};
use thiserror::Error;
use uuid::Uuid;

pub fn parse_credit_operation_id(value: &str) -> Result<Uuid, CreditOperationIdError> {
    let operation_id =
        Uuid::parse_str(value).map_err(|_| CreditOperationIdError::InvalidOperationId)?;
    if operation_id.hyphenated().to_string() == value {
        Ok(operation_id)
    } else {
        Err(CreditOperationIdError::InvalidOperationId)
    }
}

pub const fn adjustment_transaction_kind(
    operation: CreditAdjustmentOperation,
) -> CreditTransactionKind {
    match operation {
        CreditAdjustmentOperation::Add => CreditTransactionKind::ManualAdd,
        CreditAdjustmentOperation::Deduct => CreditTransactionKind::ManualDeduct,
        CreditAdjustmentOperation::SetTo => CreditTransactionKind::ManualSet,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum CreditOperationIdError {
    #[error("credit operation ID must be a canonical lowercase hyphenated UUID")]
    InvalidOperationId,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn operation_ids_are_canonical_lowercase_hyphenated_uuids() {
        assert!(parse_credit_operation_id("123e4567-e89b-42d3-a456-426614174000").is_ok());
        for invalid in [
            "123E4567-E89B-42D3-A456-426614174000",
            "123e4567e89b42d3a456426614174000",
            "not-a-uuid",
        ] {
            assert_eq!(
                parse_credit_operation_id(invalid),
                Err(CreditOperationIdError::InvalidOperationId)
            );
        }
    }
}
