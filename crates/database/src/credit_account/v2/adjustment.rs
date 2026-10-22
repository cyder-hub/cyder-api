use super::rows::{kind_name, operation_name};
use super::*;
use crate::operation_audit::{
    DatabaseWalletAdjustmentAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::credit::{
    CreditAdjustmentOperation, ManagerAmountMicros, v2::CreditAdjustmentInputV2,
};
use diesel::sql_types::Text;
use uuid::Uuid;

#[derive(Clone, Debug)]
pub struct WalletAdjustmentInputV2 {
    pub user_id: i64,
    pub operation_id: Uuid,
    pub operation: CreditAdjustmentOperation,
    pub amount: ManagerAmountMicros,
    pub reason: String,
    pub created_at: i64,
}
enum Audit {
    Required(DatabaseWalletAdjustmentAudit),
    #[cfg(any(test, feature = "test-support"))]
    Fixture,
}
impl Audit {
    fn bind(
        &self,
        currency: cyder_domain::credit::AccountCurrency,
        result: &WalletAdjustmentResultV2,
    ) -> Result<Option<crate::operation_audit::DatabaseMutationAudit>, Error> {
        match self {
            Self::Required(audit) => Ok(Some(audit.bind_receipt_v2(currency, result).map_err(
                |_| {
                    PersistenceError::ParamInvalid(Some(
                        "wallet evidence does not match actual adjustment".into(),
                    ))
                },
            )?)),
            #[cfg(any(test, feature = "test-support"))]
            Self::Fixture => Ok(None),
        }
    }
}
impl WalletRepositoryV2 {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn adjust(
        database: &DatabaseRuntime,
        input: WalletAdjustmentInputV2,
    ) -> Result<WalletAdjustmentResultV2, Error> {
        Ok(Self::adjust_owned(database, input, Audit::Fixture)
            .await?
            .adjustment)
    }
    pub async fn adjust_audited(
        database: &DatabaseRuntime,
        input: WalletAdjustmentInputV2,
        audit: DatabaseWalletAdjustmentAudit,
    ) -> Result<AuditedWalletAdjustmentV2, Error> {
        Self::adjust_owned(database, input, Audit::Required(audit)).await
    }
    async fn adjust_owned(
        database: &DatabaseRuntime,
        input: WalletAdjustmentInputV2,
        audit: Audit,
    ) -> Result<AuditedWalletAdjustmentV2, Error> {
        let canonical = CreditAdjustmentInputV2::from_picos(
            input.operation_id,
            input.user_id,
            input.operation,
            input.amount.to_picos().map_err(CreditErrorV2::from)?,
            &input.reason,
        )?;
        if !(0..=9_007_199_254_740_991).contains(&input.created_at) {
            return Err(CreditErrorV2::Invalid("safe adjustment timestamp").into());
        }
        let user_id = input.user_id;
        let at = input.created_at;
        let operation_id = input.operation_id.hyphenated().to_string();
        let backend = database.backend();
        let ids = database.id_generator().clone();
        database.run_domain_error(DatabaseWorkload::Foreground,move |connection| Box::pin(async move {
            wallet_transaction!(connection as conn,async move |conn| {
                // A UUID is global, even when two requests target different
                // Users. Take this transaction lock before the wallet row.
                if backend==DatabaseBackendKind::Postgres {
                    let bytes=canonical.operation_id().as_u128();
                    let key=((bytes>>64) as u64 ^ bytes as u64 ^ 0x4359_4452_4144_4a32) as i64;
                    diesel::sql_query("SELECT pg_advisory_xact_lock($1)").bind::<BigInt,_>(key).execute(&mut *conn).await?;
                }
                let existing=diesel::sql_query("SELECT operation_id,user_id,operation,requested_amount_picos,resulting_available_amount_picos,balance_revision,reason,created_at FROM credit_adjustment_receipt WHERE operation_id=$1").bind::<Text,_>(&operation_id).get_result::<ReceiptRowV2>(&mut *conn).await.optional()?;
                let existing=existing.map(ReceiptRowV2::decode).transpose()?;
                if existing.as_ref().is_some_and(|receipt|receipt.input()!=&canonical) { return Err(CreditErrorV2::Conflict.into()); }
                let wallet=load_wallet!(conn,backend,user_id,true);
                if let Some(receipt)=existing {
                    let transaction=diesel::sql_query("SELECT id,user_id,kind,amount_picos,adjustment_operation_id,request_record_id,replenishment_cycle_id,created_at FROM credit_transaction WHERE adjustment_operation_id=$1").bind::<Text,_>(&operation_id).get_result::<TransactionRowV2>(&mut *conn).await.optional()?.map(TransactionRowV2::decode).transpose()?;
                    let delta=receipt.retry_delta(&canonical,transaction.as_ref())?;
                    if receipt.balance_revision()>wallet.revision() { return Err(CreditErrorV2::Integrity("receipt revision exceeds wallet").into()); }
                    let adjustment=WalletAdjustmentResultV2{receipt,applied_delta_picos:delta,created:false};
                    audit.bind(wallet.currency(),&adjustment)?;
                    return Ok(AuditedWalletAdjustmentV2{adjustment,committed_audit:None});
                }
                let plan=wallet.adjust_new(canonical,at)?;
                let adjustment=WalletAdjustmentResultV2{applied_delta_picos:plan.transaction.as_ref().map_or(0,|t|t.amount_picos()),receipt:plan.receipt,created:true};
                let bound=audit.bind(wallet.currency(),&adjustment)?;
                diesel::sql_query("INSERT INTO credit_adjustment_receipt(operation_id,user_id,operation,requested_amount_picos,resulting_available_amount_picos,balance_revision,reason,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                    .bind::<Text,_>(&operation_id).bind::<BigInt,_>(user_id).bind::<Text,_>(operation_name(input.operation)).bind::<BigInt,_>(adjustment.receipt.input().requested_amount_picos()).bind::<BigInt,_>(adjustment.receipt.resulting_available_amount_picos()).bind::<BigInt,_>(adjustment.receipt.balance_revision()).bind::<Text,_>(adjustment.receipt.input().reason()).bind::<BigInt,_>(at).execute(&mut *conn).await?;
                if let Some(entry)=plan.transaction {
                    diesel::sql_query("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,adjustment_operation_id,created_at) VALUES($1,$2,$3,$4,$5,$6)")
                        .bind::<BigInt,_>(ids.generate_id()).bind::<BigInt,_>(user_id).bind::<Text,_>(kind_name(entry.kind())).bind::<BigInt,_>(entry.amount_picos()).bind::<Text,_>(&operation_id).bind::<BigInt,_>(at).execute(&mut *conn).await?;
                    let changed=diesel::sql_query("UPDATE credit_account SET available_amount_picos=$1,revision=$2,updated_at=$3 WHERE user_id=$4 AND revision=$5")
                        .bind::<BigInt,_>(plan.wallet.amounts().available()).bind::<BigInt,_>(plan.wallet.revision()).bind::<BigInt,_>(plan.wallet.updated_at()).bind::<BigInt,_>(user_id).bind::<BigInt,_>(wallet.revision()).execute(&mut *conn).await?;
                    if changed!=1 { return Err(CreditErrorV2::Conflict.into()); }
                }
                if let Some(bound)=&bound { append_mutation_audit!(conn,MutationAudit::Required(bound.clone())); }
                Ok(AuditedWalletAdjustmentV2{adjustment,committed_audit:bound})
            })
        })).await
    }
}
