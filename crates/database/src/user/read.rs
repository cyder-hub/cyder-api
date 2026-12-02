//! Joined User identity, admission and six-column wallet reads.
use super::{UserRepository, UserRepositoryError as Error, UserRootRow, UserSearch};
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute};
use cyder_domain::{
    credit::{
        AccountCurrency,
        wallet::{CreditWallet, WalletAmounts},
    },
    user::{UserAdmissionPolicy, UserAdmissionPolicyState, UserRoot},
};
use diesel::{
    OptionalExtension, QueryableByName,
    sql_types::{BigInt, Integer, Nullable, Text},
};
use diesel_async::RunQueryDsl;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSnapshot {
    pub user: UserRoot,
    pub admission_policy: UserAdmissionPolicy,
    pub wallet: CreditWallet,
    pub credential_revision: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSearchPage {
    pub users: Vec<UserSnapshot>,
    pub total: i64,
}
#[derive(QueryableByName)]
struct Row {
    #[diesel(embed)]
    user: UserRootRow,
    #[diesel(sql_type=Nullable<BigInt>)]
    policy_user_id: Option<i64>,
    #[diesel(sql_type=Nullable<Integer>)]
    policy_rate_limit_rpm: Option<i32>,
    #[diesel(sql_type=Nullable<Integer>)]
    policy_max_concurrent_requests: Option<i32>,
    #[diesel(sql_type=Nullable<BigInt>)]
    policy_revision: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    policy_created_at: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    policy_updated_at: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    wallet_user_id: Option<i64>,
    #[diesel(sql_type=Nullable<Text>)]
    wallet_currency_code: Option<String>,
    #[diesel(sql_type=Nullable<BigInt>)]
    available_amount_picos: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    consumed_amount_picos: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    wallet_revision: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    wallet_updated_at: Option<i64>,
    #[diesel(sql_type=BigInt)]
    credential_revision: i64,
}
#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
impl Row {
    fn decode(self) -> Result<UserSnapshot, Error> {
        let user = self.user.decode().map_err(|_| Error::Inconsistent)?;
        if self.policy_user_id != Some(user.id())
            || self.wallet_user_id != Some(user.id())
            || self.credential_revision < 1
        {
            return Err(Error::Inconsistent);
        }
        let admission_policy = UserAdmissionPolicy::from_state(UserAdmissionPolicyState {
            user_id: user.id(),
            rate_limit_rpm: self.policy_rate_limit_rpm,
            max_concurrent_requests: self.policy_max_concurrent_requests,
            revision: self.policy_revision.ok_or(Error::Inconsistent)?,
            created_at: self.policy_created_at.ok_or(Error::Inconsistent)?,
            updated_at: self.policy_updated_at.ok_or(Error::Inconsistent)?,
        })
        .map_err(|_| Error::Inconsistent)?;
        let wallet = CreditWallet::try_new(
            user.id(),
            self.wallet_currency_code
                .ok_or(Error::Inconsistent)?
                .parse::<AccountCurrency>()
                .map_err(|_| Error::Inconsistent)?,
            WalletAmounts::try_new(
                self.available_amount_picos.ok_or(Error::Inconsistent)?,
                self.consumed_amount_picos.ok_or(Error::Inconsistent)?,
            )
            .map_err(|_| Error::Inconsistent)?,
            self.wallet_revision.ok_or(Error::Inconsistent)?,
            self.wallet_updated_at.ok_or(Error::Inconsistent)?,
        )
        .map_err(|_| Error::Inconsistent)?;
        Ok(UserSnapshot {
            user,
            admission_policy,
            wallet,
            credential_revision: self.credential_revision,
        })
    }
}
const SELECT: &str = "SELECT u.id,u.username,u.nickname,u.role,u.is_enabled,u.revision,u.created_at,u.updated_at,p.user_id AS policy_user_id,p.rate_limit_rpm AS policy_rate_limit_rpm,p.max_concurrent_requests AS policy_max_concurrent_requests,p.revision AS policy_revision,p.created_at AS policy_created_at,p.updated_at AS policy_updated_at,a.user_id AS wallet_user_id,a.currency_code AS wallet_currency_code,a.available_amount_picos,a.consumed_amount_picos,a.revision AS wallet_revision,a.updated_at AS wallet_updated_at,u.credential_revision FROM users u LEFT JOIN user_admission_policy p ON p.user_id=u.id LEFT JOIN credit_account a ON a.user_id=u.id";
const FILTER: &str = "($1 IS NULL OR lower(u.username) LIKE $1 ESCAPE '!' OR lower(u.nickname) LIKE $1 ESCAPE '!') AND ($2 IS NULL OR EXISTS(SELECT 1 FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id WHERE k.user_id=u.id AND lower(c.key_mask) LIKE $2 ESCAPE '!'))";
impl UserRepository {
    pub async fn get(database: &DatabaseRuntime, user_id: i64) -> Result<UserSnapshot, Error> {
        if user_id <= 0 {
            return Err(cyder_domain::user::UserError::InvalidId.into());
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let query = diesel::sql_query(format!("{SELECT} WHERE u.id=$1"))
                        .bind::<BigInt, _>(user_id);
                    let row = match connection {
                        RuntimeConnection::Postgres(conn) => query.get_result::<Row>(conn).await,
                        RuntimeConnection::Sqlite(conn) => query.get_result::<Row>(conn).await,
                    }
                    .optional()?
                    .ok_or(Error::NotFound(user_id))?;
                    row.decode()
                })
            })
            .await
    }
    /// Count and one joined page share a repeatable read snapshot. The page
    /// already contains credential revisions; no per-User auth reads.
    pub async fn search(
        database: &DatabaseRuntime,
        filter: UserSearch,
    ) -> Result<UserSearchPage, Error> {
        if !(1..=100).contains(&filter.limit) || filter.offset < 0 {
            return Err(Error::InvalidSearch("User page bounds".into()));
        }
        let name = super::search::pattern(filter.name, true, true);
        let mask = super::search::pattern(filter.key_mask, true, true);
        let postgres = database.backend() == crate::runtime::DatabaseBackendKind::Postgres;
        database.run_domain_error(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            db_execute!(connection as conn,no_models,{
                use diesel_async::AsyncConnection;
                conn.transaction::<UserSearchPage,Error,_>(async move|conn|{
                    if postgres{diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let total=diesel_async::RunQueryDsl::get_result::<Count>(diesel::sql_query(format!("SELECT COUNT(*) AS value FROM users u WHERE {FILTER}")).bind::<Nullable<Text>,_>(&name).bind::<Nullable<Text>,_>(&mask),&mut *conn).await?.value;
                    let rows=diesel_async::RunQueryDsl::load::<Row>(diesel::sql_query(format!("{SELECT} WHERE {FILTER} ORDER BY u.username,u.id LIMIT $3 OFFSET $4")).bind::<Nullable<Text>,_>(name).bind::<Nullable<Text>,_>(mask).bind::<BigInt,_>(filter.limit).bind::<BigInt,_>(filter.offset),&mut *conn).await?;
                    Ok(UserSearchPage{users:rows.into_iter().map(Row::decode).collect::<Result<_,_>>()?,total})
                }).await
            })
        })).await
    }
    pub async fn list_after(
        database: &DatabaseRuntime,
        after: Option<i64>,
        limit: usize,
    ) -> Result<Vec<UserSnapshot>, Error> {
        if after.is_some_and(|id| id < 0) || !(1..=500).contains(&limit) {
            return Err(Error::InvalidSearch("User keyset bounds".into()));
        }
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    let query =
                        diesel::sql_query(format!("{SELECT} WHERE u.id>$1 ORDER BY u.id LIMIT $2"))
                            .bind::<BigInt, _>(after.unwrap_or(0))
                            .bind::<BigInt, _>(limit as i64);
                    let rows = match connection {
                        RuntimeConnection::Postgres(conn) => query.load::<Row>(conn).await,
                        RuntimeConnection::Sqlite(conn) => query.load::<Row>(conn).await,
                    }?;
                    rows.into_iter().map(Row::decode).collect()
                })
            })
            .await
    }
}
