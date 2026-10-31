use super::*;
use cyder_domain::{
    credit::{CreditTransactionKind, v2::*},
    request_evidence::v22::WalletSettlementStatusV22,
};
use diesel::{
    QueryableByName,
    sql_types::{Bool, Nullable, Text},
};

const PAGE: i64 = 256;
#[derive(QueryableByName)]
struct LedgerCheck {
    #[diesel(embed)]
    entry: TransactionRowV2,
    #[diesel(sql_type=Bool)]
    source_valid: bool,
}
#[derive(QueryableByName)]
struct ReceiptCheck {
    #[diesel(embed)]
    entry: ReceiptRowV2,
    #[diesel(sql_type=Nullable<BigInt>)]
    tx_id: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    tx_user: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    tx_kind: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    tx_amount: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    tx_at: Option<i64>,
}
#[derive(QueryableByName)]
struct RequestCheck {
    #[diesel(sql_type=BigInt)]
    record_id: i64,
    #[diesel(sql_type=BigInt)]
    received_at: i64,
    #[diesel(sql_type=Nullable<Text>)]
    wallet_settlement_status: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    record_format_version: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    wallet_currency_code: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    wallet_amount_picos: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    persisted_at: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    tx_amount: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    tx_user: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    tx_kind: Option<String>,
}
impl WalletRepositoryV2 {
    pub async fn audit(
        database: &DatabaseRuntime,
        user_id: i64,
        now: i64,
    ) -> Result<WalletReconciliationV2, Error> {
        Self::reconcile(database, user_id, now, false).await
    }
    pub async fn rebuild(
        database: &DatabaseRuntime,
        user_id: i64,
        now: i64,
    ) -> Result<WalletReconciliationV2, Error> {
        Self::reconcile(database, user_id, now, true).await
    }
    async fn reconcile(
        database: &DatabaseRuntime,
        user_id: i64,
        now: i64,
        repair: bool,
    ) -> Result<WalletReconciliationV2, Error> {
        if user_id <= 0 {
            return Err(CreditErrorV2::Invalid("User identity").into());
        }
        let backend = database.backend();
        database.run_domain_error(DatabaseWorkload::Background,move |connection|Box::pin(async move{
            wallet_transaction!(connection as conn,async move |conn|{
                let stored=load_wallet!(conn,backend,user_id,repair);
                // The wallet lock is the common publication boundary. Every
                // writer must hold it before inserting a request/ledger fact.
                stored.reconcile(stored.amounts(),now)?;
                let(mut available,mut consumed)=(0_i128,0_i128);
                let(mut transaction_count,mut request_count)=(0_usize,0_usize);
                let(mut last_time,mut last_id)=(-1_i64,0_i64);
                loop {
                    let page=diesel::sql_query("SELECT t.id,t.user_id,t.kind,t.amount_picos,t.adjustment_operation_id,t.request_record_id,t.replenishment_cycle_id,t.created_at,CASE WHEN t.adjustment_operation_id IS NOT NULL THEN EXISTS(SELECT 1 FROM credit_adjustment_receipt a WHERE a.operation_id=t.adjustment_operation_id AND a.user_id=t.user_id) WHEN t.request_record_id IS NOT NULL THEN EXISTS(SELECT 1 FROM request_record r WHERE r.record_id=t.request_record_id AND r.user_id=t.user_id) WHEN t.replenishment_cycle_id IS NOT NULL THEN EXISTS(SELECT 1 FROM credit_replenishment_cycle c JOIN credit_replenishment_plan_version v ON v.id=c.plan_version_id AND v.user_id=c.user_id WHERE c.id=t.replenishment_cycle_id AND c.user_id=t.user_id AND c.executed_at=t.created_at) ELSE TRUE END AS source_valid FROM credit_transaction t WHERE t.user_id=$1 AND (t.created_at,t.id)>($2,$3) ORDER BY t.created_at,t.id LIMIT $4")
                        .bind::<BigInt,_>(user_id).bind::<BigInt,_>(last_time).bind::<BigInt,_>(last_id).bind::<BigInt,_>(PAGE).load::<LedgerCheck>(&mut *conn).await?;
                    let len=page.len();
                    for row in page {
                        last_time=row.entry.created_at; last_id=row.entry.id;
                        if !row.source_valid || last_time>now { return Err(CreditErrorV2::Integrity("ledger source or time").into()); }
                        let tx=row.entry.decode()?;let entry=tx.entry();
                        available=available.checked_add(i128::from(entry.amount_picos())).ok_or(CreditErrorV2::Overflow)?;
                        if entry.kind()==CreditTransactionKind::CostDebit { consumed=consumed.checked_sub(i128::from(entry.amount_picos())).ok_or(CreditErrorV2::Overflow)?; }
                        transaction_count=transaction_count.checked_add(1).ok_or(CreditErrorV2::Overflow)?;
                    }
                    if len<PAGE as usize { break; }
                }
                let mut last_operation=String::new();
                loop {
                    let page=diesel::sql_query("SELECT a.operation_id,a.user_id,a.operation,a.requested_amount_picos,a.resulting_available_amount_picos,a.balance_revision,a.reason,a.created_at,t.id AS tx_id,t.user_id AS tx_user,t.kind AS tx_kind,t.amount_picos AS tx_amount,t.created_at AS tx_at FROM credit_adjustment_receipt a LEFT JOIN credit_transaction t ON t.adjustment_operation_id=a.operation_id WHERE a.user_id=$1 AND a.operation_id>$2 ORDER BY a.operation_id LIMIT $3")
                        .bind::<BigInt,_>(user_id).bind::<Text,_>(&last_operation).bind::<BigInt,_>(PAGE).load::<ReceiptCheck>(&mut *conn).await?;
                    let len=page.len();
                    for row in page {
                        last_operation=row.entry.operation_id.clone();let receipt=row.entry.decode()?;
                        let transaction=match(row.tx_id,row.tx_user,row.tx_kind,row.tx_amount,row.tx_at) {
                            (None,None,None,None,None)=>None,
                            (Some(id),Some(owner),Some(kind),Some(amount),Some(at))=>Some(TransactionRowV2{id,user_id:owner,kind,amount_picos:amount,adjustment_operation_id:Some(last_operation.clone()),request_record_id:None,replenishment_cycle_id:None,created_at:at}.decode()?),
                            _=>return Err(CreditErrorV2::Integrity("adjustment ledger shape").into()),
                        };
                        receipt.retry_delta(receipt.input(),transaction.as_ref())?;
                        if receipt.created_at()>now || receipt.balance_revision()>stored.revision() { return Err(CreditErrorV2::Integrity("receipt time or revision").into()); }
                    }
                    if len<PAGE as usize { break; }
                }
                let mut unknown=0_i64;last_time=-1;last_id=0;
                loop {
                    let page=diesel::sql_query("SELECT r.record_id,r.received_at,r.persisted_at,CASE WHEN (d.primary_wallet_settlement_status IN ('UNSETTLED','PARTIALLY_SETTLED') OR EXISTS(SELECT 1 FROM request_record_tool w WHERE w.request_record_id=r.record_id AND w.wallet_settlement_status IN ('UNSETTLED','PARTIALLY_SETTLED'))) THEN CASE WHEN CAST(d.primary_wallet_amount_picos+COALESCE((SELECT SUM(w.wallet_amount_picos) FROM request_record_tool w WHERE w.request_record_id=r.record_id),0) AS BIGINT)>0 THEN 'PARTIALLY_SETTLED' ELSE 'UNSETTLED' END WHEN ((d.accounting_flags&2)<>0 OR EXISTS(SELECT 1 FROM request_record_tool w WHERE w.request_record_id=r.record_id AND (w.accounting_flags&2)<>0)) THEN 'SETTLED' ELSE 'NOT_REQUIRED' END AS wallet_settlement_status,d.record_format_version,d.wallet_currency_code,CAST(d.primary_wallet_amount_picos+COALESCE((SELECT SUM(w.wallet_amount_picos) FROM request_record_tool w WHERE w.request_record_id=r.record_id),0) AS BIGINT) AS wallet_amount_picos,t.amount_picos AS tx_amount,t.user_id AS tx_user,t.kind AS tx_kind FROM request_record r LEFT JOIN request_record_data d ON d.request_record_id=r.record_id LEFT JOIN credit_transaction t ON t.request_record_id=r.record_id WHERE r.user_id=$1 AND (r.received_at,r.record_id)>($2,$3) ORDER BY r.received_at,r.record_id LIMIT $4")
                        .bind::<BigInt,_>(user_id).bind::<BigInt,_>(last_time).bind::<BigInt,_>(last_id).bind::<BigInt,_>(PAGE).load::<RequestCheck>(&mut *conn).await?;
                    let len=page.len();
                    for row in page {
                        last_time=row.received_at;last_id=row.record_id;
                        if row.record_format_version != Some(24) { return Err(CreditErrorV2::Integrity("request format").into()); }
                        let status=match row.wallet_settlement_status.as_deref(){Some("SETTLED")=>WalletSettlementStatusV22::Settled,Some("PARTIALLY_SETTLED")=>WalletSettlementStatusV22::PartiallySettled,Some("UNSETTLED")=>WalletSettlementStatusV22::Unsettled,Some("NOT_REQUIRED")=>WalletSettlementStatusV22::NotRequired,_=>return Err(CreditErrorV2::Integrity("request data or settlement status").into())};
                        let amount=row.wallet_amount_picos.ok_or(CreditErrorV2::Integrity("request amount missing"))?;
                        RequestWalletPostingV2::try_new(user_id,row.record_id,status,amount)?;
                        if row.persisted_at.is_none_or(|at|at>now) || row.wallet_currency_code.as_deref().is_some_and(|currency|currency!=stored.currency().as_str()) || status!=WalletSettlementStatusV22::NotRequired && row.wallet_currency_code.is_none() { return Err(CreditErrorV2::Integrity("request currency or time").into()); }
                        match(row.tx_amount,row.tx_user,row.tx_kind.as_deref()) {
                            (None,None,None) if amount==0=>{},
                            (Some(delta),Some(owner),Some("COST_DEBIT")) if amount>0 && owner==user_id && delta.checked_neg()==Some(amount)=>{},
                            _=>return Err(CreditErrorV2::Integrity("request debit mismatch").into()),
                        }
                        if matches!(status,WalletSettlementStatusV22::PartiallySettled|WalletSettlementStatusV22::Unsettled){unknown=unknown.checked_add(1).ok_or(CreditErrorV2::Overflow)?;}
                        request_count=request_count.checked_add(1).ok_or(CreditErrorV2::Overflow)?;
                    }
                    if len<PAGE as usize { break; }
                }
                let amounts=WalletAmountsV2::try_new(i64::try_from(available).map_err(|_|CreditErrorV2::Overflow)?,i64::try_from(consumed).map_err(|_|CreditErrorV2::Overflow)?,unknown)?;
                let authoritative=stored.reconcile(amounts,now)?;let changed=stored.amounts()!=authoritative.amounts();
                if repair && changed {
                    let count=diesel::sql_query("UPDATE credit_account SET available_amount_picos=$1,consumed_amount_picos=$2,unknown_exposure_count=$3,revision=$4,updated_at=$5 WHERE user_id=$6 AND revision=$7")
                        .bind::<BigInt,_>(amounts.available()).bind::<BigInt,_>(amounts.consumed()).bind::<BigInt,_>(amounts.unknown_exposure_count()).bind::<BigInt,_>(authoritative.revision()).bind::<BigInt,_>(now).bind::<BigInt,_>(user_id).bind::<BigInt,_>(stored.revision()).execute(&mut *conn).await?;
                    if count!=1 {return Err(CreditErrorV2::Conflict.into());}
                }
                Ok(WalletReconciliationV2{stored,authoritative,transaction_count,request_count,changed})
            })
        })).await
    }
}
