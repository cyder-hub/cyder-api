use cyder_domain::credit::{
    AccountCurrency, CreditAdjustmentOperation, CreditTransactionKind, v2::*,
};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};
use std::str::FromStr;
use uuid::Uuid;

#[derive(Clone, Debug, QueryableByName)]
pub struct WalletRowV2 {
    #[diesel(sql_type=BigInt)]
    pub user_id: i64,
    #[diesel(sql_type=Text)]
    pub currency_code: String,
    #[diesel(sql_type=BigInt)]
    pub available_amount_picos: i64,
    #[diesel(sql_type=BigInt)]
    pub consumed_amount_picos: i64,
    #[diesel(sql_type=BigInt)]
    pub unknown_exposure_count: i64,
    #[diesel(sql_type=BigInt)]
    pub revision: i64,
    #[diesel(sql_type=BigInt)]
    pub updated_at: i64,
}
impl WalletRowV2 {
    pub fn decode(self) -> Result<CreditWalletV2, CreditErrorV2> {
        CreditWalletV2::try_new(
            self.user_id,
            AccountCurrency::from_str(&self.currency_code)
                .map_err(|_| CreditErrorV2::Integrity("wallet currency"))?,
            WalletAmountsV2::try_new(
                self.available_amount_picos,
                self.consumed_amount_picos,
                self.unknown_exposure_count,
            )?,
            self.revision,
            self.updated_at,
        )
        .map_err(|_| CreditErrorV2::Integrity("stored wallet"))
    }
}
#[derive(Clone, Debug, QueryableByName)]
pub struct ReceiptRowV2 {
    #[diesel(sql_type=Text)]
    pub operation_id: String,
    #[diesel(sql_type=BigInt)]
    pub user_id: i64,
    #[diesel(sql_type=Text)]
    pub operation: String,
    #[diesel(sql_type=BigInt)]
    pub requested_amount_picos: i64,
    #[diesel(sql_type=BigInt)]
    pub resulting_available_amount_picos: i64,
    #[diesel(sql_type=BigInt)]
    pub balance_revision: i64,
    #[diesel(sql_type=Text)]
    pub reason: String,
    #[diesel(sql_type=BigInt)]
    pub created_at: i64,
}
pub(super) fn operation_name(op: CreditAdjustmentOperation) -> &'static str {
    match op {
        CreditAdjustmentOperation::Add => "ADD",
        CreditAdjustmentOperation::Deduct => "DEDUCT",
        CreditAdjustmentOperation::SetTo => "SET_TO",
    }
}
impl ReceiptRowV2 {
    pub fn decode(self) -> Result<CreditAdjustmentReceiptV2, CreditErrorV2> {
        let operation = match self.operation.as_str() {
            "ADD" => CreditAdjustmentOperation::Add,
            "DEDUCT" => CreditAdjustmentOperation::Deduct,
            "SET_TO" => CreditAdjustmentOperation::SetTo,
            _ => return Err(CreditErrorV2::Integrity("receipt operation")),
        };
        let id = Uuid::parse_str(&self.operation_id)
            .map_err(|_| CreditErrorV2::Integrity("receipt UUID"))?;
        if id.hyphenated().to_string() != self.operation_id {
            return Err(CreditErrorV2::Integrity("noncanonical receipt UUID"));
        }
        let input = CreditAdjustmentInputV2::from_picos(
            id,
            self.user_id,
            operation,
            self.requested_amount_picos,
            &self.reason,
        )
        .map_err(|_| CreditErrorV2::Integrity("stored receipt input"))?;
        if input.reason() != self.reason {
            return Err(CreditErrorV2::Integrity("noncanonical receipt reason"));
        }
        CreditAdjustmentReceiptV2::try_new(
            input,
            self.resulting_available_amount_picos,
            self.balance_revision,
            self.created_at,
        )
    }
}
#[derive(Clone, Debug, QueryableByName)]
pub struct TransactionRowV2 {
    #[diesel(sql_type=BigInt)]
    pub id: i64,
    #[diesel(sql_type=BigInt)]
    pub user_id: i64,
    #[diesel(sql_type=Text)]
    pub kind: String,
    #[diesel(sql_type=BigInt)]
    pub amount_picos: i64,
    #[diesel(sql_type=Nullable<Text>)]
    pub adjustment_operation_id: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub request_record_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub replenishment_cycle_id: Option<i64>,
    #[diesel(sql_type=BigInt)]
    pub created_at: i64,
}
pub(super) fn kind_name(kind: CreditTransactionKind) -> &'static str {
    match kind {
        CreditTransactionKind::OpeningGrant => "OPENING_GRANT",
        CreditTransactionKind::PeriodicGrant => "PERIODIC_GRANT",
        CreditTransactionKind::ManualAdd => "MANUAL_ADD",
        CreditTransactionKind::ManualDeduct => "MANUAL_DEDUCT",
        CreditTransactionKind::ManualSet => "MANUAL_SET",
        CreditTransactionKind::CostDebit => "COST_DEBIT",
    }
}
impl TransactionRowV2 {
    pub fn decode(self) -> Result<CreditTransactionV2, CreditErrorV2> {
        let kind = match self.kind.as_str() {
            "OPENING_GRANT" => CreditTransactionKind::OpeningGrant,
            "PERIODIC_GRANT" => CreditTransactionKind::PeriodicGrant,
            "MANUAL_ADD" => CreditTransactionKind::ManualAdd,
            "MANUAL_DEDUCT" => CreditTransactionKind::ManualDeduct,
            "MANUAL_SET" => CreditTransactionKind::ManualSet,
            "COST_DEBIT" => CreditTransactionKind::CostDebit,
            _ => return Err(CreditErrorV2::Integrity("ledger kind")),
        };
        let source = match (
            self.adjustment_operation_id,
            self.request_record_id,
            self.replenishment_cycle_id,
        ) {
            (None, None, None) => CreditSourceV2::Opening,
            (Some(id), None, None) => {
                let parsed =
                    Uuid::parse_str(&id).map_err(|_| CreditErrorV2::Integrity("ledger UUID"))?;
                if parsed.hyphenated().to_string() != id {
                    return Err(CreditErrorV2::Integrity("ledger UUID"));
                }
                CreditSourceV2::Adjustment(parsed)
            }
            (None, Some(id), None) => CreditSourceV2::Request(id),
            (None, None, Some(id)) => CreditSourceV2::Cycle(id),
            _ => return Err(CreditErrorV2::Integrity("ledger source shape")),
        };
        CreditTransactionDraftV2::try_new(
            self.user_id,
            kind,
            self.amount_picos,
            source,
            self.created_at,
        )?
        .materialize(self.id)
        .map_err(|_| CreditErrorV2::Integrity("stored ledger"))
    }
}
