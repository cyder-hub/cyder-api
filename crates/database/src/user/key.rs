//! Candidate-Schema downstream Key child. The User owns the account; issuing
//! or revoking a Key never creates, closes, or changes that account.

use diesel::{
    QueryableByName,
    result::{DatabaseErrorKind, Error as DieselError},
    sql_types::{BigInt, Binary, Bool, Integer, Nullable, Text},
};

use crate::{
    api_key::ApiKeyIssuance,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};

use super::UserRepositoryError;
use crate::operation_audit::{
    UserKeyAudit,
    user_key::{append_user_key_audit, validate_personal_key_source},
};
use cyder_domain::operation_audit::{AuditSummary, OperationKind};

pub struct UserKeyRepository;

#[derive(Clone, Debug)]
pub struct CreateUserKeyInput {
    pub user_id: i64,
    pub name: String,
    pub description: Option<String>,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserKeySnapshot {
    pub id: i64,
    pub user_id: i64,
    pub username: String,
    pub user_enabled: bool,
    pub account_id: i64,
    pub current_version_id: i64,
    pub credential_id: i64,
    pub revision: i64,
    pub name: String,
    pub description: Option<String>,
    pub default_action: String,
    pub key_prefix: String,
    pub key_last4: String,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub secret_tuple_complete: bool,
    pub secret_key_fingerprint: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserKeyPage {
    pub keys: Vec<UserKeySnapshot>,
    pub total: i64,
}

#[derive(Clone, Debug)]
pub struct UpdateUserKeyInput {
    pub expected_revision: i64,
    pub name: String,
    pub description: Option<String>,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub updated_at: i64,
}

#[derive(QueryableByName)]
struct KeyRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
    #[diesel(sql_type = BigInt)]
    user_id: i64,
    #[diesel(sql_type = Text)]
    username: String,
    #[diesel(sql_type = Bool)]
    user_enabled: bool,
    #[diesel(sql_type = BigInt)]
    account_id: i64,
    #[diesel(sql_type = BigInt)]
    current_version_id: i64,
    #[diesel(sql_type = BigInt)]
    credential_id: i64,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Text)]
    default_action: String,
    #[diesel(sql_type = Text)]
    key_prefix: String,
    #[diesel(sql_type = Text)]
    key_last4: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Nullable<BigInt>)]
    expires_at: Option<i64>,
    #[diesel(sql_type = Bool)]
    secret_tuple_complete: bool,
    #[diesel(sql_type = Nullable<Text>)]
    secret_key_fingerprint: Option<String>,
}

impl From<KeyRow> for UserKeySnapshot {
    fn from(row: KeyRow) -> Self {
        Self {
            id: row.id,
            user_id: row.user_id,
            username: row.username,
            user_enabled: row.user_enabled,
            account_id: row.account_id,
            current_version_id: row.current_version_id,
            credential_id: row.credential_id,
            revision: row.revision,
            name: row.name,
            description: row.description,
            default_action: row.default_action,
            key_prefix: row.key_prefix,
            key_last4: row.key_last4,
            is_enabled: row.is_enabled,
            expires_at: row.expires_at,
            secret_tuple_complete: row.secret_tuple_complete,
            secret_key_fingerprint: row.secret_key_fingerprint,
        }
    }
}

#[derive(QueryableByName)]
struct IdRow {
    #[diesel(sql_type = BigInt)]
    id: i64,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(QueryableByName)]
struct KeyPolicyLimitRow {
    #[diesel(sql_type = Integer)]
    max_keys_per_user: i32,
}

// The write takes a row lock on PostgreSQL and a writer reservation on SQLite.
// Every policy change and credential mutation takes it before reading counts.
macro_rules! lock_key_policy {
    ($conn:expr) => {{
        let locked = diesel_async::RunQueryDsl::execute(
            diesel::sql_query("UPDATE user_key_policy SET updated_at=updated_at WHERE id=1"),
            &mut *$conn,
        )
        .await?;
        if locked != 1 {
            return Err(UserRepositoryError::Inconsistent);
        }
        diesel_async::RunQueryDsl::get_result::<KeyPolicyLimitRow>(
            diesel::sql_query("SELECT max_keys_per_user FROM user_key_policy WHERE id=1"),
            &mut *$conn,
        )
        .await?
        .max_keys_per_user
    }};
}

macro_rules! check_key_capacity {
    ($conn:expr, $user_id:expr, $limit:expr, $replacing:expr) => {{
        let count = diesel_async::RunQueryDsl::get_result::<CountRow>(
            diesel::sql_query(
                "SELECT COUNT(*) AS value FROM api_key WHERE user_id=$1 AND deleted_at IS NULL",
            )
            .bind::<BigInt, _>($user_id),
            &mut *$conn,
        )
        .await?
        .value;
        let exceeded = if $replacing {
            count > i64::from($limit)
        } else {
            count >= i64::from($limit)
        };
        if exceeded {
            return Err(UserRepositoryError::KeyLimitExceeded {
                active_key_roots: count,
                max_keys_per_user: $limit,
            });
        }
    }};
}

const KEY_SELECT: &str = "SELECT k.id,k.user_id,u.username,u.is_enabled AS user_enabled,a.id AS account_id,k.current_version_id,c.id AS credential_id,k.revision,k.current_name AS name,k.description,v.default_action,c.key_prefix,c.key_last4,v.is_enabled,v.expires_at,CASE WHEN c.secret_ciphertext IS NOT NULL AND c.secret_nonce IS NOT NULL AND c.secret_format_version IS NOT NULL AND c.secret_key_fingerprint IS NOT NULL THEN TRUE ELSE FALSE END AS secret_tuple_complete,c.secret_key_fingerprint FROM api_key k JOIN users u ON u.id=k.user_id JOIN credit_account a ON a.user_id=u.id JOIN api_key_version v ON v.id=k.current_version_id AND v.api_key_id=k.id JOIN api_key_credential c ON c.api_key_id=k.id AND c.revoked_at IS NULL WHERE k.deleted_at IS NULL AND ";

fn map_key_error(error: DieselError) -> UserRepositoryError {
    match error {
        DieselError::DatabaseError(DatabaseErrorKind::UniqueViolation, _) => {
            UserRepositoryError::KeyConflict
        }
        other => UserRepositoryError::Database(other),
    }
}

impl UserKeyRepository {
    #[cfg(any(test, feature = "test-support"))]
    pub async fn update_metadata_for_user(
        database: &DatabaseRuntime,
        user_id: i64,
        key_id: i64,
        input: UpdateUserKeyInput,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        Self::update_metadata_for_user_internal(
            database,
            user_id,
            key_id,
            input,
            UserKeyAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn update_metadata_for_user_with_audit_source(
        database: &DatabaseRuntime,
        user_id: i64,
        key_id: i64,
        input: UpdateUserKeyInput,
        source: UserKeyAudit,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        Self::update_metadata_for_user_internal(database, user_id, key_id, input, source).await
    }

    async fn update_metadata_for_user_internal(
        database: &DatabaseRuntime,
        user_id: i64,
        key_id: i64,
        input: UpdateUserKeyInput,
        source: UserKeyAudit,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        if user_id <= 0
            || key_id <= 0
            || input.expected_revision < 0
            || input.updated_at < 0
            || input.name.is_empty()
            || input.name.chars().count() > 120
            || input
                .description
                .as_ref()
                .is_some_and(|value| value.chars().count() > 500)
            || input.expires_at.is_some_and(|value| value < 0)
        {
            return Err(UserRepositoryError::InvalidKey(
                "invalid Key metadata".into(),
            ));
        }
        let version_id = database.id_generator().generate_id();
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<UserKeySnapshot, UserRepositoryError, _>(async move |conn| {
                    validate_personal_key_source!(conn, source, user_id, input.updated_at);
                    let current = diesel_async::RunQueryDsl::get_result::<KeyRow>(
                        diesel::sql_query(format!("{KEY_SELECT} k.user_id=$1 AND k.id=$2"))
                            .bind::<BigInt,_>(user_id).bind::<BigInt,_>(key_id), &mut *conn,
                    ).await.optional()?.ok_or(UserRepositoryError::NotFound(key_id))?;
                    if current.revision != input.expected_revision { return Err(UserRepositoryError::RevisionConflict); }
                    let next_revision = input.expected_revision.checked_add(1).ok_or(UserRepositoryError::RevisionConflict)?;
                    let version_no = diesel_async::RunQueryDsl::get_result::<CountRow>(
                        diesel::sql_query("SELECT COALESCE(MAX(version_no),0) AS value FROM api_key_version WHERE api_key_id=$1")
                            .bind::<BigInt,_>(key_id), &mut *conn,
                    ).await?.value.checked_add(1).ok_or(UserRepositoryError::RevisionConflict)?;
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,expires_at,default_action,rate_limit_rpm,max_concurrent_requests,quota_daily_requests,quota_daily_tokens,quota_monthly_tokens,created_at) VALUES($1,$2,$3,$4,$5,$6,'DENY',NULL,NULL,NULL,NULL,NULL,$7)")
                            .bind::<BigInt,_>(version_id).bind::<BigInt,_>(key_id).bind::<BigInt,_>(version_no)
                            .bind::<Text,_>(&input.name).bind::<Bool,_>(input.is_enabled)
                            .bind::<Nullable<BigInt>,_>(input.expires_at)
                            .bind::<BigInt,_>(input.updated_at), &mut *conn,
                    ).await.map_err(map_key_error)?;
                    let changed = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("UPDATE api_key SET current_version_id=$1,current_name=$2,description=$3,revision=$4,updated_at=$5 WHERE id=$6 AND user_id=$7 AND revision=$8 AND deleted_at IS NULL")
                            .bind::<BigInt,_>(version_id).bind::<Text,_>(&input.name)
                            .bind::<Nullable<Text>,_>(&input.description).bind::<BigInt,_>(next_revision)
                            .bind::<BigInt,_>(input.updated_at).bind::<BigInt,_>(key_id)
                            .bind::<BigInt,_>(user_id).bind::<BigInt,_>(input.expected_revision), &mut *conn,
                    ).await?;
                    if changed != 1 { return Err(UserRepositoryError::RevisionConflict); }
                    let fresh = diesel_async::RunQueryDsl::get_result::<KeyRow>(
                        diesel::sql_query(format!("{KEY_SELECT} k.user_id=$1 AND k.id=$2"))
                            .bind::<BigInt,_>(user_id).bind::<BigInt,_>(key_id), &mut *conn,
                    ).await?;
                    source.require(&[OperationKind::UserKeyUpdate], user_id, key_id, fresh.revision,
                        &AuditSummary::Key { is_enabled: Some(fresh.is_enabled), credential_changed: false })?;
                    append_user_key_audit!(conn, source);
                    Ok(fresh.into())
                }).await
            })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn rotate_credential_for_user(
        database: &DatabaseRuntime,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        issuance: &ApiKeyIssuance,
        now: i64,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        Self::rotate_credential_for_user_internal(
            database,
            user_id,
            key_id,
            expected_revision,
            issuance,
            now,
            UserKeyAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn rotate_credential_for_user_with_audit_source(
        database: &DatabaseRuntime,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        issuance: &ApiKeyIssuance,
        now: i64,
        source: UserKeyAudit,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        Self::rotate_credential_for_user_internal(
            database,
            user_id,
            key_id,
            expected_revision,
            issuance,
            now,
            source,
        )
        .await
    }

    async fn rotate_credential_for_user_internal(
        database: &DatabaseRuntime,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        issuance: &ApiKeyIssuance,
        now: i64,
        source: UserKeyAudit,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        if user_id <= 0 || key_id <= 0 || expected_revision < 0 || issuance.id <= 0 || now < 0 {
            return Err(UserRepositoryError::InvalidKey(
                "invalid Key rotation".into(),
            ));
        }
        let credential_id = issuance.id;
        let hash = issuance.api_key_hash.clone();
        let prefix = issuance.key_prefix.clone();
        let last4 = issuance.key_last4.clone();
        let encrypted = issuance.encrypted_secret.as_ref().map(|value| {
            (
                value.ciphertext().to_vec(),
                value.nonce().to_vec(),
                value.format_version(),
                value.key_fingerprint().to_owned(),
            )
        });
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<UserKeySnapshot, UserRepositoryError, _>(async move |conn| {
                    let max_keys_per_user = lock_key_policy!(conn);
                    validate_personal_key_source!(conn, source, user_id, now);

                    let current = diesel_async::RunQueryDsl::get_result::<KeyRow>(
                        diesel::sql_query(format!("{KEY_SELECT} k.user_id=$1 AND k.id=$2"))
                            .bind::<BigInt,_>(user_id).bind::<BigInt,_>(key_id), &mut *conn,
                    ).await.optional()?.ok_or(UserRepositoryError::NotFound(key_id))?;
                    check_key_capacity!(conn, user_id, max_keys_per_user, true);
                    if current.revision != expected_revision { return Err(UserRepositoryError::RevisionConflict); }
                    let next_revision = expected_revision.checked_add(1).ok_or(UserRepositoryError::RevisionConflict)?;
                    let revoked = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("UPDATE api_key_credential SET api_key_hash=NULL,secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,revoked_at=$1 WHERE id=$2 AND api_key_id=$3 AND revoked_at IS NULL AND created_at<=$1")
                            .bind::<BigInt,_>(now).bind::<BigInt,_>(current.credential_id).bind::<BigInt,_>(key_id), &mut *conn,
                    ).await?;
                    if revoked != 1 { return Err(UserRepositoryError::RevisionConflict); }
                    let (ciphertext,nonce,format_version,fingerprint) = encrypted
                        .map(|(c,n,v,f)| (Some(c),Some(n),Some(v),Some(f)))
                        .unwrap_or((None,None,None,None));
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,created_at,revoked_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,NULL)")
                            .bind::<BigInt,_>(credential_id).bind::<BigInt,_>(key_id).bind::<Text,_>(&hash)
                            .bind::<Text,_>(&prefix).bind::<Text,_>(&last4)
                            .bind::<Nullable<Binary>,_>(ciphertext).bind::<Nullable<Binary>,_>(nonce)
                            .bind::<Nullable<Integer>,_>(format_version).bind::<Nullable<Text>,_>(fingerprint)
                            .bind::<BigInt,_>(now), &mut *conn,
                    ).await.map_err(map_key_error)?;
                    let changed = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("UPDATE api_key SET revision=$1,updated_at=$2 WHERE id=$3 AND user_id=$4 AND revision=$5 AND deleted_at IS NULL")
                            .bind::<BigInt,_>(next_revision).bind::<BigInt,_>(now).bind::<BigInt,_>(key_id)
                            .bind::<BigInt,_>(user_id).bind::<BigInt,_>(expected_revision), &mut *conn,
                    ).await?;
                    if changed != 1 { return Err(UserRepositoryError::RevisionConflict); }
                    let fresh = diesel_async::RunQueryDsl::get_result::<KeyRow>(
                        diesel::sql_query(format!("{KEY_SELECT} k.user_id=$1 AND k.id=$2"))
                            .bind::<BigInt,_>(user_id).bind::<BigInt,_>(key_id), &mut *conn,
                    ).await?;
                    let kinds = if matches!(source, UserKeyAudit::Personal { .. }) {
                        &[OperationKind::UserKeyRotate][..]
                    } else { &[OperationKind::UserKeyRotate, OperationKind::UserKeySecretReplace][..] };
                    source.require(kinds, user_id, key_id, fresh.revision,
                        &AuditSummary::Key { is_enabled: None, credential_changed: true })?;
                    append_user_key_audit!(conn, source);
                    Ok(fresh.into())
                }).await
            })
        })).await
    }

    pub async fn get_for_user(
        database: &DatabaseRuntime,
        user_id: i64,
        key_id: i64,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        if user_id <= 0 || key_id <= 0 {
            return Err(UserRepositoryError::InvalidKey(
                "invalid User Key identity".into(),
            ));
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<KeyRow>(
                            diesel::sql_query(format!("{KEY_SELECT} k.user_id=$1 AND k.id=$2"))
                                .bind::<BigInt, _>(user_id)
                                .bind::<BigInt, _>(key_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                    })?;
                    row.map(Into::into)
                        .ok_or(UserRepositoryError::NotFound(key_id))
                })
            })
            .await
    }

    /// Internal Key lookup for a request that already froze its Key identity.
    /// Manager mutations use `get_for_user` instead.
    pub async fn get_by_id(
        database: &DatabaseRuntime,
        key_id: i64,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        if key_id <= 0 {
            return Err(UserRepositoryError::InvalidKey(
                "invalid Key identity".into(),
            ));
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<KeyRow>(
                            diesel::sql_query(format!("{KEY_SELECT} k.id=$1"))
                                .bind::<BigInt, _>(key_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                    })?;
                    row.map(Into::into)
                        .ok_or(UserRepositoryError::NotFound(key_id))
                })
            })
            .await
    }

    pub async fn list_for_user(
        database: &DatabaseRuntime,
        user_id: i64,
        limit: i64,
        offset: i64,
    ) -> Result<UserKeyPage, UserRepositoryError> {
        if user_id <= 0 || !(1..=100).contains(&limit) || offset < 0 {
            return Err(UserRepositoryError::InvalidSearch(
                "invalid User Key page".into(),
            ));
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            let (total, keys) = async_db_execute!(connection as conn, no_models, {
                let total = diesel_async::RunQueryDsl::get_result::<CountRow>(
                    diesel::sql_query("SELECT COUNT(*) AS value FROM api_key WHERE user_id=$1 AND deleted_at IS NULL")
                        .bind::<BigInt,_>(user_id), &mut **conn,
                ).await?.value;
                let keys = diesel_async::RunQueryDsl::load::<KeyRow>(
                    diesel::sql_query(format!("{KEY_SELECT} k.user_id=$1 ORDER BY k.created_at DESC,k.id DESC LIMIT $2 OFFSET $3"))
                        .bind::<BigInt,_>(user_id).bind::<BigInt,_>(limit).bind::<BigInt,_>(offset), &mut **conn,
                ).await?;
                Ok::<_, UserRepositoryError>((total, keys))
            })?;
            Ok(UserKeyPage { keys: keys.into_iter().map(Into::into).collect(), total })
        })).await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn issue(
        database: &DatabaseRuntime,
        input: CreateUserKeyInput,
        issuance: &ApiKeyIssuance,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        Self::issue_internal(database, input, issuance, UserKeyAudit::HistoricalFixture).await
    }

    pub async fn issue_with_audit_source(
        database: &DatabaseRuntime,
        input: CreateUserKeyInput,
        issuance: &ApiKeyIssuance,
        source: UserKeyAudit,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        Self::issue_internal(database, input, issuance, source).await
    }

    async fn issue_internal(
        database: &DatabaseRuntime,
        input: CreateUserKeyInput,
        issuance: &ApiKeyIssuance,
        source: UserKeyAudit,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        if input.user_id <= 0 || issuance.id <= 0 {
            return Err(UserRepositoryError::InvalidKey(
                "IDs must be positive".into(),
            ));
        }
        if input.name.is_empty() || input.name.chars().count() > 120 {
            return Err(UserRepositoryError::InvalidKey(
                "name must be 1–120 characters".into(),
            ));
        }
        if input
            .description
            .as_ref()
            .is_some_and(|value| value.chars().count() > 500)
        {
            return Err(UserRepositoryError::InvalidKey(
                "description is too long".into(),
            ));
        }
        if input.created_at < 0 || input.expires_at.is_some_and(|value| value < 0) {
            return Err(UserRepositoryError::InvalidKey("invalid timestamp".into()));
        }
        let key_id = issuance.id;
        let key_hash = issuance.api_key_hash.clone();
        let key_prefix = issuance.key_prefix.clone();
        let key_last4 = issuance.key_last4.clone();
        let encrypted = issuance.encrypted_secret.as_ref().map(|value| {
            (
                value.ciphertext().to_vec(),
                value.nonce().to_vec(),
                value.format_version(),
                value.key_fingerprint().to_owned(),
            )
        });
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    use diesel_async::AsyncConnection;
                    conn.transaction::<UserKeySnapshot, UserRepositoryError, _>(async move |conn| {
                        let max_keys_per_user = lock_key_policy!(conn);
                        validate_personal_key_source!(conn, source, input.user_id, input.created_at);
                        let owner = diesel_async::RunQueryDsl::get_result::<IdRow>(
                            diesel::sql_query("SELECT id FROM users WHERE id=$1")
                                .bind::<BigInt,_>(input.user_id), &mut *conn,
                        ).await.optional()?.map(|row| row.id);
                        if owner.is_none() { return Err(UserRepositoryError::NotFound(input.user_id)); }
                        check_key_capacity!(conn, input.user_id, max_keys_per_user, false);
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO api_key(id,user_id,current_version_id,current_name,description,revision,deleted_at,created_at,updated_at) VALUES($1,$2,$1,$3,$4,0,NULL,$5,$5)")
                                .bind::<BigInt,_>(key_id).bind::<BigInt,_>(input.user_id)
                                .bind::<Text,_>(&input.name).bind::<Nullable<Text>,_>(&input.description)
                                .bind::<BigInt,_>(input.created_at), &mut *conn,
                        ).await.map_err(map_key_error)?;
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,expires_at,default_action,rate_limit_rpm,max_concurrent_requests,quota_daily_requests,quota_daily_tokens,quota_monthly_tokens,created_at) VALUES($1,$1,1,$2,$3,$4,'DENY',NULL,NULL,NULL,NULL,NULL,$5)")
                                .bind::<BigInt,_>(key_id).bind::<Text,_>(&input.name)
                                .bind::<Bool,_>(input.is_enabled).bind::<Nullable<BigInt>,_>(input.expires_at)
                                .bind::<BigInt,_>(input.created_at), &mut *conn,
                        ).await?;
                        let (ciphertext,nonce,format_version,fingerprint) = encrypted
                            .map(|(c,n,v,f)| (Some(c),Some(n),Some(v),Some(f)))
                            .unwrap_or((None,None,None,None));
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,created_at,revoked_at) VALUES($1,$1,$2,$3,$4,$5,$6,$7,$8,$9,NULL)")
                                .bind::<BigInt,_>(key_id).bind::<Text,_>(&key_hash)
                                .bind::<Text,_>(&key_prefix).bind::<Text,_>(&key_last4)
                                .bind::<Nullable<Binary>,_>(ciphertext).bind::<Nullable<Binary>,_>(nonce)
                                .bind::<Nullable<Integer>,_>(format_version).bind::<Nullable<Text>,_>(fingerprint)
                                .bind::<BigInt,_>(input.created_at), &mut *conn,
                        ).await.map_err(map_key_error)?;
                        let row = diesel_async::RunQueryDsl::get_result::<KeyRow>(
                            diesel::sql_query(format!("{KEY_SELECT} k.id=$1"))
                                .bind::<BigInt,_>(key_id), &mut *conn,
                        ).await?;
                        source.require(&[OperationKind::UserKeyCreate], row.user_id, row.id, row.revision,
                            &AuditSummary::Key { is_enabled: Some(row.is_enabled), credential_changed: true })?;
                        append_user_key_audit!(conn, source);
                        Ok(row.into())
                    }).await
                })
            })
        }).await
    }

    /// Resolves the stored verifier only. The runtime enforces User and Key
    /// enabled state using the returned flags before execution.
    pub async fn get_by_hash(
        database: &DatabaseRuntime,
        hash: &str,
    ) -> Result<Option<UserKeySnapshot>, UserRepositoryError> {
        let hash = hash.to_owned();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = async_db_execute!(connection as conn, no_models, {
                        diesel_async::RunQueryDsl::get_result::<KeyRow>(
                            diesel::sql_query(format!("{KEY_SELECT} c.api_key_hash=$1"))
                                .bind::<Text, _>(&hash),
                            &mut **conn,
                        )
                        .await
                        .optional()
                    })?;
                    Ok(row.map(Into::into))
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn revoke(
        database: &DatabaseRuntime,
        key_id: i64,
        expected_revision: i64,
        now: i64,
    ) -> Result<(), UserRepositoryError> {
        Self::revoke_internal(
            database,
            key_id,
            expected_revision,
            now,
            UserKeyAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn revoke_with_audit_source(
        database: &DatabaseRuntime,
        key_id: i64,
        expected_revision: i64,
        now: i64,
        source: UserKeyAudit,
    ) -> Result<(), UserRepositoryError> {
        Self::revoke_internal(database, key_id, expected_revision, now, source).await
    }

    async fn revoke_internal(
        database: &DatabaseRuntime,
        key_id: i64,
        expected_revision: i64,
        now: i64,
        source: UserKeyAudit,
    ) -> Result<(), UserRepositoryError> {
        if key_id <= 0 || expected_revision < 0 || now < 0 {
            return Err(UserRepositoryError::InvalidKey(
                "invalid revocation input".into(),
            ));
        }
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    use diesel_async::AsyncConnection;
                    conn.transaction::<(), UserRepositoryError, _>(async move |conn| {
                        lock_key_policy!(conn);
                        let owner = diesel_async::RunQueryDsl::get_result::<IdRow>(
                            diesel::sql_query("SELECT user_id AS id FROM api_key WHERE id=$1 AND deleted_at IS NULL")
                                .bind::<BigInt,_>(key_id), &mut *conn,
                        ).await.optional()?.ok_or(UserRepositoryError::NotFound(key_id))?.id;
                        validate_personal_key_source!(conn, source, owner, now);
                        let next_revision = expected_revision.checked_add(1)
                            .ok_or_else(|| UserRepositoryError::InvalidKey("revision overflow".into()))?;
                        let changed = diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("UPDATE api_key SET deleted_at=$1,updated_at=$1,revision=$2 WHERE id=$3 AND revision=$4 AND deleted_at IS NULL AND created_at<=$1")
                                .bind::<BigInt,_>(now).bind::<BigInt,_>(next_revision)
                                .bind::<BigInt,_>(key_id).bind::<BigInt,_>(expected_revision), &mut *conn,
                        ).await?;
                        if changed != 1 { return Err(UserRepositoryError::RevisionConflict); }
                        let revoked = diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("UPDATE api_key_credential SET api_key_hash=NULL,secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,revoked_at=$1 WHERE api_key_id=$2 AND revoked_at IS NULL AND created_at<=$1")
                                .bind::<BigInt,_>(now).bind::<BigInt,_>(key_id), &mut *conn,
                        ).await?;
                        if revoked != 1 { return Err(UserRepositoryError::Inconsistent); }
                        source.require(&[OperationKind::UserKeyRevoke], owner, key_id, next_revision,
                            &AuditSummary::Key { is_enabled: Some(false), credential_changed: true })?;
                        append_user_key_audit!(conn, source);
                        Ok(())
                    }).await
                })
            })
        }).await
    }
}
