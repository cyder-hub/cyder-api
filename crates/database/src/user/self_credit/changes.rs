use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSelfCreditChange {
    pub id: i64,
    pub kind: CreditTransactionKind,
    pub amount_picos: i64,
    pub balance_before_picos: i64,
    pub balance_after_picos: i64,
    pub created_at: i64,
}

pub struct UserSelfCreditChangesPage {
    pub currency: AccountCurrency,
    pub items: Vec<UserSelfCreditChange>,
    pub next: Option<UserSelfCreditPosition>,
}

#[derive(QueryableByName)]
struct ChangeRow {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=Text)]
    kind: String,
    #[diesel(sql_type=BigInt)]
    amount_picos: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    before_balance: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    after_balance: Option<i64>,
    #[diesel(sql_type=BigInt)]
    created_at: i64,
}

impl UserSelfCreditRepository {
    /// Start from funding sources, so request debit volume never expands this read.
    pub async fn changes(
        database: &DatabaseRuntime,
        user_id: i64,
        snapshot_at: i64,
        after: Option<UserSelfCreditPosition>,
        limit: i64,
    ) -> Result<UserSelfCreditChangesPage, PersistenceError> {
        validate_page(
            user_id,
            snapshot_at,
            after.map(|position| (position.created_at, position.id)),
            limit,
        )?;
        database.run_db(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let postgres = matches!(&*connection, RuntimeConnection::Postgres(_));
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<_, PersistenceError, _>(async move |conn| {
                    if postgres { diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"), &mut *conn).await?; }
                    let wallet = diesel_async::RunQueryDsl::get_result::<WalletRowV2>(diesel::sql_query(WALLET).bind::<BigInt,_>(user_id), &mut *conn).await.optional()?.ok_or(PersistenceError::NotFound(None))?.decode().map_err(|_| integrity())?;
                    crate::runtime::query_read::before_statement(conn).await?;
                    let mut rows = diesel_async::RunQueryDsl::load::<ChangeRow>(diesel::sql_query(
                        "WITH changes AS (
                          SELECT t.id,t.kind,t.amount_picos,t.created_at,CAST(NULL AS BIGINT) AS before_balance,a.resulting_available_amount_picos AS after_balance
                          FROM credit_adjustment_receipt a CROSS JOIN credit_transaction t
                          WHERE a.user_id=$1 AND t.adjustment_operation_id=a.operation_id AND t.user_id=a.user_id
                          UNION ALL
                          SELECT t.id,t.kind,t.amount_picos,t.created_at,c.balance_before_picos AS before_balance,CAST(NULL AS BIGINT) AS after_balance
                          FROM credit_replenishment_cycle c CROSS JOIN credit_transaction t
                          WHERE c.user_id=$1 AND t.replenishment_cycle_id=c.id AND t.user_id=c.user_id)
                         SELECT * FROM changes WHERE created_at<=$2 AND ($3 IS NULL OR created_at<$3 OR (created_at=$3 AND id<$4))
                         ORDER BY created_at DESC,id DESC LIMIT $5")
                        .bind::<BigInt,_>(user_id).bind::<BigInt,_>(snapshot_at).bind::<Nullable<BigInt>,_>(after.map(|position| position.created_at)).bind::<Nullable<BigInt>,_>(after.map(|position| position.id)).bind::<BigInt,_>(limit + 1), &mut *conn).await?;
                    let more = rows.len() > limit as usize; rows.truncate(limit as usize);
                    let next = more.then(|| rows.last().map(|row| UserSelfCreditPosition { created_at: row.created_at, id: row.id })).flatten();
                    let items = rows.into_iter().map(|row| {
                        let kind = match row.kind.as_str() {
                            "PERIODIC_GRANT" => CreditTransactionKind::PeriodicGrant,
                            "MANUAL_ADD" => CreditTransactionKind::ManualAdd,
                            "MANUAL_DEDUCT" => CreditTransactionKind::ManualDeduct,
                            "MANUAL_SET" => CreditTransactionKind::ManualSet,
                            _ => return Err(integrity()),
                        };
                        let before = match (row.before_balance, row.after_balance) {
                            (Some(before), None) => before,
                            (None, Some(after)) => after.checked_sub(row.amount_picos).ok_or_else(integrity)?,
                            _ => return Err(integrity()),
                        };
                        let after = before.checked_add(row.amount_picos).ok_or_else(integrity)?;
                        Ok(UserSelfCreditChange { id: row.id, kind, amount_picos: row.amount_picos, balance_before_picos: before, balance_after_picos: after, created_at: row.created_at })
                    }).collect::<Result<Vec<_>, PersistenceError>>()?;
                    Ok(UserSelfCreditChangesPage { currency: wallet.currency(), items, next })
                }).await
            })
        })).await
    }
}
