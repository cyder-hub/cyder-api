use super::rows::*;
use super::*;
use crate::runtime::statement::Statement;
use crate::{
    credit_account::v2::WalletRowV2,
    runtime::{DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
};
use cyder_domain::{
    credit::v2::RequestWalletPostingV2, request_evidence::v22::WalletSettlementStatusV22,
};
use diesel::{
    OptionalExtension,
    backend::DieselReserveSpecialization,
    deserialize::FromSql,
    serialize::ToSql,
    sql_types::{BigInt, Binary, Bool, HasSqlType, Integer, SmallInt, Text},
};
use diesel_async::{AsyncConnection, RunQueryDsl};

#[derive(Clone, Default)]
pub struct TerminalWriteControlV23 {
    #[cfg(any(test, feature = "test-support"))]
    now_ms: Option<i64>,
    #[cfg(any(test, feature = "test-support"))]
    fault: Option<TerminalWriteFaultV23>,
    #[cfg(any(test, feature = "test-support"))]
    barrier: Option<TerminalWriteBarrierV23>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WriteStage {
    Root,
    Data,
    Tool,
    Artifacts,
    Auxiliary,
    Wallet,
    Ledger,
}
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalWriteFaultV23 {
    AfterRoot,
    AfterData,
    AfterTool,
    AfterArtifacts,
    AfterAuxiliary,
    AfterWallet,
    AfterLedger,
    LostReplyAfterCommit,
}
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Default)]
pub struct TerminalWriteBarrierV23 {
    entered: std::sync::Arc<tokio::sync::Notify>,
    release: std::sync::Arc<tokio::sync::Notify>,
}
#[cfg(any(test, feature = "test-support"))]
impl TerminalWriteBarrierV23 {
    pub async fn wait_until_locked(&self) {
        self.entered.notified().await;
    }
    pub fn release(&self) {
        self.release.notify_one();
    }
}
impl TerminalWriteControlV23 {
    /// Keep request, manual and scheduled postings on the same fixture clock.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_now_ms(now_ms: i64) -> Self {
        Self {
            now_ms: Some(now_ms),
            ..Self::default()
        }
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_fault(fault: TerminalWriteFaultV23) -> Self {
        Self {
            fault: Some(fault),
            ..Self::default()
        }
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_barrier(barrier: TerminalWriteBarrierV23) -> Self {
        Self {
            barrier: Some(barrier),
            ..Self::default()
        }
    }
    pub(super) fn check(&self, stage: WriteStage) -> Result<(), TerminalStoreV23Error> {
        #[cfg(any(test, feature = "test-support"))]
        if self.fault.is_some_and(|f| {
            matches!(
                (f, stage),
                (TerminalWriteFaultV23::AfterRoot, WriteStage::Root)
                    | (TerminalWriteFaultV23::AfterData, WriteStage::Data)
                    | (TerminalWriteFaultV23::AfterTool, WriteStage::Tool)
                    | (TerminalWriteFaultV23::AfterArtifacts, WriteStage::Artifacts)
                    | (TerminalWriteFaultV23::AfterAuxiliary, WriteStage::Auxiliary)
                    | (TerminalWriteFaultV23::AfterWallet, WriteStage::Wallet)
                    | (TerminalWriteFaultV23::AfterLedger, WriteStage::Ledger)
            )
        }) {
            return Err(TerminalStoreV23Error::InjectedFailure);
        }
        let _ = stage;
        Ok(())
    }
    pub(super) async fn after_model_locks(&self) {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(barrier) = &self.barrier {
            barrier.entered.notify_one();
            barrier.release.notified().await;
        }
    }
}
impl TerminalStoreV23 {
    pub async fn persist(
        database: &DatabaseRuntime,
        input: TerminalRequestInputV23,
    ) -> Result<TerminalPersistOutcomeV23, TerminalStoreV23Error> {
        Self::persist_controlled(database, input, TerminalWriteControlV23::default()).await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn persist_with_test_control(
        database: &DatabaseRuntime,
        input: TerminalRequestInputV23,
        control: TerminalWriteControlV23,
    ) -> Result<TerminalPersistOutcomeV23, TerminalStoreV23Error> {
        Self::persist_controlled(database, input, control).await
    }
    async fn persist_controlled(
        database: &DatabaseRuntime,
        input: TerminalRequestInputV23,
        control: TerminalWriteControlV23,
    ) -> Result<TerminalPersistOutcomeV23, TerminalStoreV23Error> {
        let tx_id = database.id_generator().generate_id();
        #[cfg(any(test, feature = "test-support"))]
        let lost_reply = control.fault == Some(TerminalWriteFaultV23::LostReplyAfterCommit);
        let result = database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    match connection {
                        RuntimeConnection::Postgres(conn) => {
                            conn.transaction::<_, TerminalStoreV23Error, _>(async move |conn| {
                                // Deterministic advisory identity locks precede every business row lock.
                                // Collisions only serialize unrelated requests; uniqueness remains SQL-owned.
                                let r = &input.terminal.input().record;
                                let mut locks = [
                                    format!("terminal-v22-record:{}", r.record_id.get()),
                                    format!("terminal-v22-request:{}", r.request_id.as_str()),
                                ];
                                locks.sort();
                                for key in locks {
                                    diesel::sql_query(
                                        "SELECT pg_advisory_xact_lock(hashtextextended($1,0))",
                                    )
                                    .bind::<Text, _>(key)
                                    .execute(&mut *conn)
                                    .await?;
                                }
                                commit(conn, input, tx_id, true, &control).await
                            })
                            .await
                        }
                        RuntimeConnection::Sqlite(conn) => {
                            conn.immediate_transaction::<_, TerminalStoreV23Error, _>(
                                async move |conn| commit(conn, input, tx_id, false, &control).await,
                            )
                            .await
                        }
                    }
                })
            })
            .await;
        #[cfg(any(test, feature = "test-support"))]
        if lost_reply && result.is_ok() {
            return Err(PersistenceError::ResultChannelClosed.into());
        }
        result
    }
}

async fn wallet<C>(
    conn: &mut C,
    user: i64,
    postgres: bool,
    write: bool,
) -> Result<CreditWalletV2, TerminalStoreV23Error>
where
    C: AsyncConnection + Send,
    for<'a> &'a mut C: RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Integer>
        + HasSqlType<SmallInt>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    i32: ToSql<Integer, C::Backend> + FromSql<Integer, C::Backend>,
    i16: ToSql<SmallInt, C::Backend> + FromSql<SmallInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
    ExistingRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    IdRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    ModelRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    ProfileRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    CardRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    ScheduleRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    AdjustmentRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    FxRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PatchRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    WalletRowV2: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let sql = match (postgres, write) {
        (true, true) => {
            "SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at FROM credit_account WHERE user_id=$1 FOR UPDATE"
        }
        (true, false) => {
            "SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at FROM credit_account WHERE user_id=$1 FOR SHARE"
        }
        _ => {
            "SELECT user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at FROM credit_account WHERE user_id=$1"
        }
    };
    let row = Statement::new(sql)
        .bind::<BigInt, _>(user)
        .get_result::<WalletRowV2>(&mut *conn)
        .await
        .optional()?
        .ok_or(TerminalStoreV23Error::OwnerMismatch)?;
    Ok(row.decode()?)
}

async fn commit<C>(
    conn: &mut C,
    input: TerminalRequestInputV23,
    tx_id: i64,
    postgres: bool,
    control: &TerminalWriteControlV23,
) -> Result<TerminalPersistOutcomeV23, TerminalStoreV23Error>
where
    C: AsyncConnection + Send,
    for<'a> &'a mut C: RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Integer>
        + HasSqlType<SmallInt>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    i32: ToSql<Integer, C::Backend> + FromSql<Integer, C::Backend>,
    i16: ToSql<SmallInt, C::Backend> + FromSql<SmallInt, C::Backend>,
    bool: ToSql<Bool, C::Backend> + FromSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    String: FromSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
    ExistingRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    IdRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    ModelRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    ProfileRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    CardRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    ScheduleRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    AdjustmentRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    FxRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    PatchRow: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
    WalletRowV2: diesel::deserialize::FromSqlRow<diesel::sql_types::Untyped, C::Backend>,
{
    let terminal = input.terminal.input();
    let r = &terminal.record;
    let d = &terminal.data;
    let expected_tool = if postgres {
        "CASE WHEN d.billing_json::jsonb->'tool' IS NOT NULL THEN 1 ELSE 0 END"
    } else {
        "CASE WHEN json_type(d.billing_json,'$.tool') IS NOT NULL THEN 1 ELSE 0 END"
    };
    let sql = format!(
        "SELECT r.record_id,r.request_id,r.user_id,r.api_key_id,r.api_key_credential_id,r.persisted_at,d.record_format_version,d.wallet_amount_picos,d.wallet_currency_code,d.wallet_settlement_status,CAST({expected_tool} AS BIGINT) AS tool_expected,(SELECT count(*) FROM request_record_tool t WHERE t.request_record_id=r.record_id) AS tool_count,(SELECT count(*) FROM credit_transaction c WHERE c.request_record_id=r.record_id AND c.kind='COST_DEBIT') AS debit_count,(SELECT MIN(amount_picos) FROM credit_transaction c WHERE c.request_record_id=r.record_id AND c.kind='COST_DEBIT') AS debit_amount,(SELECT MIN(user_id) FROM credit_transaction c WHERE c.request_record_id=r.record_id AND c.kind='COST_DEBIT') AS debit_user_id FROM request_record r LEFT JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.record_id=$1 OR r.request_id=$2 ORDER BY r.record_id"
    );
    let existing = diesel::sql_query(sql)
        .bind::<BigInt, _>(r.record_id.get())
        .bind::<Text, _>(r.request_id.as_str())
        .load::<ExistingRow>(&mut *conn)
        .await?;
    if !existing.is_empty() {
        let [e] = existing.as_slice() else {
            return Err(TerminalStoreV23Error::IdempotencyConflict);
        };
        if e.record_id != r.record_id.get() || e.request_id != r.request_id.as_str() {
            return Err(TerminalStoreV23Error::IdempotencyConflict);
        }
        if e.user_id != r.user_id.get()
            || e.api_key_id != r.api_key_id.get()
            || e.api_key_credential_id != r.api_key_credential_id.get()
        {
            return Err(TerminalStoreV23Error::OwnerMismatch);
        }
        let amount = e
            .wallet_amount_picos
            .ok_or(TerminalStoreV23Error::InconsistentRecord)?;
        if !matches!(e.record_format_version, Some(22 | 23))
            || e.tool_count != e.tool_expected
            || e.debit_count != i64::from(amount > 0)
            || (amount > 0
                && (e.debit_amount != Some(-amount) || e.debit_user_id != Some(e.user_id)))
        {
            return Err(TerminalStoreV23Error::InconsistentRecord);
        }
        // Only a wallet-participating original request refreshes its current scalar
        // revision. A replay never rereads a price or overwrites Artifact state.
        let wallet = if e
            .wallet_settlement_status
            .as_deref()
            .is_some_and(|s| s != "NOT_REQUIRED")
        {
            let wallet = wallet(conn, e.user_id, postgres, false).await?;
            if Some(wallet.currency().as_str()) != e.wallet_currency_code.as_deref() {
                return Err(TerminalStoreV23Error::InconsistentRecord);
            }
            Some(wallet)
        } else {
            if e.wallet_currency_code.is_some() {
                return Err(TerminalStoreV23Error::InconsistentRecord);
            }
            None
        };
        return Ok(TerminalPersistOutcomeV23::Existing(TerminalCommitV23 {
            record_id: e.record_id,
            request_id: e.request_id.clone(),
            persisted_at: e.persisted_at,
            wallet,
        }));
    }
    input.verify_first_write()?;
    validate_auxiliary(&input)?;
    if Statement::new("UPDATE users SET revision=revision WHERE id=$1")
        .bind::<BigInt, _>(r.user_id.get())
        .execute(&mut *conn)
        .await?
        != 1
    {
        return Err(TerminalStoreV23Error::OwnerMismatch);
    }
    // A logical version owns its selected physical target. Its current pointer,
    // enabled/deleted state may change after admission and is not reselected.
    let owner=Statement::new("SELECT k.id FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id WHERE k.id=$1 AND k.user_id=$2 AND c.id=$3 AND ($4 IS NULL OR EXISTS (SELECT 1 FROM logical_model_version l WHERE l.id=$4 AND l.logical_model_id=$5 AND ($6 IS NULL OR l.target_model_id=$6)))")
        .bind::<BigInt,_>(r.api_key_id.get()).bind::<BigInt,_>(r.user_id.get()).bind::<BigInt,_>(r.api_key_credential_id.get())
        .bind::<diesel::sql_types::Nullable<BigInt>,_>(r.logical_model_version_id.map(|id|id.get()))
        .bind::<diesel::sql_types::Nullable<BigInt>,_>(r.logical_model_id.map(|id|id.get()))
        .bind::<diesel::sql_types::Nullable<BigInt>,_>(r.model_id.map(|id|id.get()))
        .get_result::<IdRow>(&mut *conn).await.optional()?;
    if owner.is_none_or(|owner| owner.id != r.api_key_id.get()) {
        return Err(TerminalStoreV23Error::OwnerMismatch);
    }
    let current_wallet = if d.wallet_settlement_status != WalletSettlementStatusV22::NotRequired {
        Some(wallet(conn, r.user_id.get(), postgres, true).await?)
    } else {
        None
    };
    if let Some(wallet) = &current_wallet {
        if Some(wallet.currency().as_str())
            != d.wallet_currency_code
                .as_ref()
                .map(super::write::enum_text)
                .transpose()?
                .as_deref()
        {
            return Err(TerminalStoreV23Error::OwnerMismatch);
        }
    }
    super::references::validate(conn, &input, postgres, control).await?;
    let now = chrono::Utc::now().timestamp_millis();
    #[cfg(any(test, feature = "test-support"))]
    let now = control.now_ms.unwrap_or(now);
    if now < r.received_at {
        return Err(TerminalStoreV23Error::InvalidInput);
    }
    super::write::insert_rows(conn, &input, control).await?;
    let committed_wallet = if let Some(wallet) = current_wallet {
        let plan = wallet.settle_request(
            RequestWalletPostingV2::try_new(
                r.user_id.get(),
                r.record_id.get(),
                d.wallet_settlement_status,
                d.wallet_amount_picos.get(),
            )?,
            now,
        )?;
        let next = &plan.wallet;
        if next != &wallet {
            let changed=Statement::new("UPDATE credit_account SET available_amount_picos=$1,consumed_amount_picos=$2,unknown_exposure_count=$3,revision=$4,updated_at=$5 WHERE user_id=$6 AND revision=$7")
    .bind::<BigInt,_>(next.amounts().available()).bind::<BigInt,_>(next.amounts().consumed()).bind::<BigInt,_>(next.amounts().unknown_exposure_count()).bind::<BigInt,_>(next.revision()).bind::<BigInt,_>(next.updated_at()).bind::<BigInt,_>(next.user_id()).bind::<BigInt,_>(wallet.revision()).execute(&mut *conn).await?;
            if changed != 1 {
                return Err(cyder_domain::credit::v2::CreditErrorV2::Conflict.into());
            }
        }
        control.check(WriteStage::Wallet)?;
        if let Some(tx) = plan.transaction {
            Statement::new("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,request_record_id,created_at) VALUES($1,$2,'COST_DEBIT',$3,$4,$5)").bind::<BigInt,_>(tx_id).bind::<BigInt,_>(tx.user_id()).bind::<BigInt,_>(tx.amount_picos()).bind::<BigInt,_>(r.record_id.get()).bind::<BigInt,_>(now).execute(&mut *conn).await?;
        }
        control.check(WriteStage::Ledger)?;
        Some(plan.wallet)
    } else {
        control.check(WriteStage::Wallet)?;
        control.check(WriteStage::Ledger)?;
        None
    };
    Ok(TerminalPersistOutcomeV23::Inserted(TerminalCommitV23 {
        record_id: r.record_id.get(),
        request_id: r.request_id.as_str().to_owned(),
        persisted_at: r.persisted_at,
        wallet: committed_wallet,
    }))
}

fn validate_auxiliary(input: &TerminalRequestInputV23) -> Result<(), TerminalStoreV23Error> {
    let terminal = input.terminal.input();
    let r = &terminal.record;
    if let Some(s) = &input.sensitive {
        let summary = s
            .validate()
            .map_err(|_| TerminalStoreV23Error::InvalidInput)?;
        let facts = summary.input();
        if summary.request_id() != &r.request_id
            || facts.user_id != r.user_id.get()
            || facts.provider_id != r.provider_id.map(|id| id.get())
            || (r.operation != cyder_domain::enums::RequestOperation::Conversation
                && facts.status != cyder_domain::sensitive_content::EvaluationStatus::NotApplicable)
        {
            return Err(TerminalStoreV23Error::InvalidInput);
        }
    }
    Ok(())
}
