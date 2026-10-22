//! Current29 User reads and test creation. The wallet is the native seven-column
//! aggregate, with no independent identity, lifecycle or projection aliases.
use super::{UserRepositoryError as Error, UserRootRow, UserSearch};
use crate::{
    credit_account::v2::WalletRowV2,
    runtime::{DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute},
};
use cyder_domain::{
    credit::v2::CreditWalletV2,
    user::{UserAdmissionPolicy, UserAdmissionPolicyState, UserRoot},
};
use diesel::{
    OptionalExtension, QueryableByName,
    sql_types::{BigInt, Bool, Integer, Nullable, Text},
};
use diesel_async::RunQueryDsl;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSnapshotV2 {
    pub user: UserRoot,
    pub admission_policy: UserAdmissionPolicy,
    pub wallet: CreditWalletV2,
    pub has_password: bool,
    pub credential_revision: i64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserPageV2 {
    pub users: Vec<UserSnapshotV2>,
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
    unknown_exposure_count: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    wallet_revision: Option<i64>,
    #[diesel(sql_type=Nullable<BigInt>)]
    wallet_updated_at: Option<i64>,
    #[diesel(sql_type=Bool)]
    has_password: bool,
    #[diesel(sql_type=BigInt)]
    credential_revision: i64,
}
#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
impl Row {
    fn decode(self) -> Result<UserSnapshotV2, Error> {
        let user = self.user.decode().map_err(|_| Error::Inconsistent)?;
        if self.policy_user_id != Some(user.id())
            || self.wallet_user_id != Some(user.id())
            || self.credential_revision < 0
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
        let wallet = WalletRowV2 {
            user_id: user.id(),
            currency_code: self.wallet_currency_code.ok_or(Error::Inconsistent)?,
            available_amount_picos: self.available_amount_picos.ok_or(Error::Inconsistent)?,
            consumed_amount_picos: self.consumed_amount_picos.ok_or(Error::Inconsistent)?,
            unknown_exposure_count: self.unknown_exposure_count.ok_or(Error::Inconsistent)?,
            revision: self.wallet_revision.ok_or(Error::Inconsistent)?,
            updated_at: self.wallet_updated_at.ok_or(Error::Inconsistent)?,
        }
        .decode()
        .map_err(|_| Error::Inconsistent)?;
        Ok(UserSnapshotV2 {
            user,
            admission_policy,
            wallet,
            has_password: self.has_password,
            credential_revision: self.credential_revision,
        })
    }
}
const SELECT: &str = "SELECT u.id,u.username,u.nickname,u.role,u.is_enabled,u.revision,u.created_at,u.updated_at,p.user_id AS policy_user_id,p.rate_limit_rpm AS policy_rate_limit_rpm,p.max_concurrent_requests AS policy_max_concurrent_requests,p.revision AS policy_revision,p.created_at AS policy_created_at,p.updated_at AS policy_updated_at,a.user_id AS wallet_user_id,a.currency_code AS wallet_currency_code,a.available_amount_picos,a.consumed_amount_picos,a.unknown_exposure_count,a.revision AS wallet_revision,a.updated_at AS wallet_updated_at,(u.password_verifier IS NOT NULL) AS has_password,u.credential_revision FROM users u LEFT JOIN user_admission_policy p ON p.user_id=u.id LEFT JOIN credit_account a ON a.user_id=u.id";
const FILTER: &str = "($1 IS NULL OR lower(u.username) LIKE $1 ESCAPE '!' OR lower(u.nickname) LIKE $1 ESCAPE '!') AND ($2 IS NULL OR EXISTS(SELECT 1 FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id WHERE k.user_id=u.id AND lower(c.key_mask) LIKE $2 ESCAPE '!'))";
pub struct UserRepositoryV2;
impl UserRepositoryV2 {
    pub async fn get(database: &DatabaseRuntime, user_id: i64) -> Result<UserSnapshotV2, Error> {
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
    /// already contains credential booleans/revisions; no per-User auth reads.
    pub async fn search(
        database: &DatabaseRuntime,
        filter: UserSearch,
    ) -> Result<UserPageV2, Error> {
        if !(1..=100).contains(&filter.limit) || filter.offset < 0 {
            return Err(Error::InvalidSearch("User page bounds".into()));
        }
        let name = super::search::pattern(filter.name, true, true);
        let mask = super::search::pattern(filter.key_mask, true, true);
        let postgres = database.backend() == crate::runtime::DatabaseBackendKind::Postgres;
        database.run_domain_error(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            db_execute!(connection as conn,no_models,{
                use diesel_async::AsyncConnection;
                conn.transaction::<UserPageV2,Error,_>(async move|conn|{
                    if postgres{diesel_async::RunQueryDsl::execute(diesel::sql_query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY"),&mut *conn).await?;}
                    let total=diesel_async::RunQueryDsl::get_result::<Count>(diesel::sql_query(format!("SELECT COUNT(*) AS value FROM users u WHERE {FILTER}")).bind::<Nullable<Text>,_>(&name).bind::<Nullable<Text>,_>(&mask),&mut *conn).await?.value;
                    let rows=diesel_async::RunQueryDsl::load::<Row>(diesel::sql_query(format!("{SELECT} WHERE {FILTER} ORDER BY u.username,u.id LIMIT $3 OFFSET $4")).bind::<Nullable<Text>,_>(name).bind::<Nullable<Text>,_>(mask).bind::<BigInt,_>(filter.limit).bind::<BigInt,_>(filter.offset),&mut *conn).await?;
                    Ok(UserPageV2{users:rows.into_iter().map(Row::decode).collect::<Result<_,_>>()?,total})
                }).await
            })
        })).await
    }
    pub async fn list_after(
        database: &DatabaseRuntime,
        after: Option<i64>,
        limit: usize,
    ) -> Result<Vec<UserSnapshotV2>, Error> {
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
    #[cfg(any(test, feature = "test-support"))]
    pub async fn create_with_wallet(
        database: &DatabaseRuntime,
        input: super::CreateUserInput,
    ) -> Result<UserSnapshotV2, Error> {
        let ids = database.id_generator().clone();
        let user_id = ids.generate_id();
        let user = UserRoot::create(user_id, input.username, input.nickname, input.created_at)?;
        let state = user.state();
        let amount = input.opening_balance.to_picos()?;
        let currency = input.currency;
        let epoch = uuid::Uuid::new_v4().to_string();
        database.run_domain_error(DatabaseWorkload::Foreground,move|connection|Box::pin(async move{
            db_execute!(connection as conn,no_models,write_transaction(Error),async move|conn|{
                let group=crate::system_setting::creation_default_group!(conn);
                diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES($1,$2,$3,TRUE,0,$4,$4,'user',NULL,$5,0)").bind::<BigInt,_>(user_id).bind::<Text,_>(state.username).bind::<Text,_>(state.nickname).bind::<BigInt,_>(state.created_at).bind::<Text,_>(epoch),&mut *conn).await.map_err(super::map_user_insert_error)?;
                diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO user_admission_policy(user_id,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at) VALUES($1,NULL,NULL,1,$2,$2)").bind::<BigInt,_>(user_id).bind::<BigInt,_>(state.created_at),&mut *conn).await?;
                diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO credit_account(user_id,currency_code,available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at) VALUES($1,$2,$3,0,0,$4,$5)").bind::<BigInt,_>(user_id).bind::<Text,_>(currency.as_str()).bind::<BigInt,_>(amount).bind::<BigInt,_>(i64::from(amount>0)).bind::<BigInt,_>(state.created_at),&mut *conn).await?;
                if amount>0{diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) VALUES($1,$2,'OPENING_GRANT',$3,$4)").bind::<BigInt,_>(ids.generate_id()).bind::<BigInt,_>(user_id).bind::<BigInt,_>(amount).bind::<BigInt,_>(state.created_at),&mut *conn).await?;}
                if let Some(group)=group{diesel_async::RunQueryDsl::execute(diesel::sql_query("INSERT INTO user_group_member(user_id,group_id) VALUES($1,$2)").bind::<BigInt,_>(user_id).bind::<BigInt,_>(group),&mut *conn).await?;}
                Ok(())
            })
        })).await?;
        Self::get(database, user_id).await
    }
}
