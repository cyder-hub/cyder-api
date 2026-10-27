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

pub struct UserKeyRepository;

#[derive(Clone, Debug, PartialEq, Eq, QueryableByName, serde::Serialize)]
pub struct UserKeySummary {
    #[diesel(sql_type=BigInt)]
    pub total: i64,
    #[diesel(sql_type=BigInt)]
    pub active: i64,
    #[diesel(sql_type=BigInt)]
    pub expiring: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    pub next_expires_at: Option<i64>,
}

/// A current personal-console session, captured after browser authorization.
/// Each write rechecks its User/epoch and session under the existing locks.
/// No Deserialize: a Key payload cannot supply or widen its ownership.
#[derive(Clone)]
pub struct PersonalKeySession {
    pub user_id: i64,
    pub session_id: i64,
    pub credential_epoch: String,
}

macro_rules! validate_personal_key_session {
    ($connection:expr, $personal:expr, $user_id:expr, $now_ms:expr) => {
        if let Some(PersonalKeySession { user_id, session_id, credential_epoch }) = &$personal {
            if *user_id != $user_id { return Err($crate::error::PersistenceError::ParamInvalid(None).into()); }
            // Serialize against role/epoch conversion, disable and logout-all.
            let owner = diesel_async::RunQueryDsl::execute(
                diesel::sql_query("UPDATE users SET updated_at=updated_at WHERE id=$1 AND is_enabled=TRUE AND credential_epoch=$2")
                    .bind::<diesel::sql_types::BigInt,_>(*user_id)
                    .bind::<diesel::sql_types::Text,_>(credential_epoch), &mut *$connection,
            ).await?;
            let session = diesel_async::RunQueryDsl::execute(
                diesel::sql_query("UPDATE user_auth_session SET last_rotated_at=last_rotated_at WHERE id=$1 AND user_id=$2 AND credential_epoch=$3 AND revoked_at IS NULL AND idle_expires_at>$4 AND absolute_expires_at>$4")
                    .bind::<diesel::sql_types::BigInt,_>(*session_id)
                    .bind::<diesel::sql_types::BigInt,_>(*user_id)
                    .bind::<diesel::sql_types::Text,_>(credential_epoch)
                    .bind::<diesel::sql_types::BigInt,_>($now_ms), &mut *$connection,
            ).await?;
            if owner != 1 || session != 1 { return Err($crate::error::PersistenceError::ParamInvalid(None).into()); }
        }
    };
}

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
    pub credential_id: i64,
    pub revision: i64,
    pub name: String,
    pub description: Option<String>,
    pub key_mask: String,
    pub is_enabled: bool,
    pub expires_at: Option<i64>,
    pub created_at: i64,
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
    credential_id: i64,
    #[diesel(sql_type = BigInt)]
    revision: i64,
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = Nullable<Text>)]
    description: Option<String>,
    #[diesel(sql_type = Text)]
    key_mask: String,
    #[diesel(sql_type = Bool)]
    is_enabled: bool,
    #[diesel(sql_type = Nullable<BigInt>)]
    expires_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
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
            credential_id: row.credential_id,
            revision: row.revision,
            name: row.name,
            description: row.description,
            key_mask: row.key_mask,
            is_enabled: row.is_enabled,
            expires_at: row.expires_at,
            created_at: row.created_at,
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

// This is the first lock for all Key commands; it is not an authorization gate.
macro_rules! lock_key_policy {
    ($conn:expr) => {{
        let setting = crate::system_setting::lock_setting!(
            $conn,
            cyder_domain::system_setting::SystemSettingKey::UserMaxKeysPerUser
        );
        let cyder_domain::system_setting::SystemSettingValue::UserMaxKeysPerUser(limit) =
            setting.value()
        else {
            return Err(UserRepositoryError::Inconsistent);
        };
        limit
    }};
}

macro_rules! check_key_capacity {
    ($conn:expr, $user_id:expr, $limit:expr, $replacing:expr) => {{
        let count = diesel_async::RunQueryDsl::get_result::<CountRow>(
            diesel::sql_query(
                "SELECT COUNT(*) AS value FROM api_key WHERE user_id=$1 AND revoked_at IS NULL",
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

const KEY_SELECT: &str = "SELECT k.id,k.user_id,u.username,u.is_enabled AS user_enabled,c.id AS credential_id,k.revision,k.name,k.description,c.key_mask,k.is_enabled,k.expires_at,k.created_at,CASE WHEN c.secret_ciphertext IS NOT NULL AND c.secret_nonce IS NOT NULL AND c.secret_format_version IS NOT NULL AND c.secret_key_fingerprint IS NOT NULL THEN TRUE ELSE FALSE END AS secret_tuple_complete,c.secret_key_fingerprint FROM api_key k JOIN users u ON u.id=k.user_id JOIN api_key_credential c ON c.api_key_id=k.id AND c.revoked_at IS NULL WHERE k.revoked_at IS NULL AND ";

fn map_key_error(error: DieselError) -> UserRepositoryError {
    match error {
        DieselError::DatabaseError(DatabaseErrorKind::UniqueViolation, _) => {
            UserRepositoryError::KeyConflict
        }
        other => UserRepositoryError::Database(other),
    }
}

impl UserKeyRepository {
    pub async fn update_metadata_for_user(
        database: &DatabaseRuntime,
        user_id: i64,
        key_id: i64,
        input: UpdateUserKeyInput,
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
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                use diesel_async::AsyncConnection;
                conn.transaction::<UserKeySnapshot, UserRepositoryError, _>(async move |conn| {
                    lock_key_policy!(conn);
                    let current = diesel_async::RunQueryDsl::get_result::<KeyRow>(
                        diesel::sql_query(format!("{KEY_SELECT} k.user_id=$1 AND k.id=$2"))
                            .bind::<BigInt,_>(user_id).bind::<BigInt,_>(key_id), &mut *conn,
                    ).await.optional()?.ok_or(UserRepositoryError::NotFound(key_id))?;
                    if current.revision != input.expected_revision { return Err(UserRepositoryError::RevisionConflict); }
                    if current.name == input.name && current.description == input.description && current.is_enabled == input.is_enabled && current.expires_at == input.expires_at { return Ok(current.into()); }
                    let next_revision = input.expected_revision.checked_add(1).ok_or(UserRepositoryError::RevisionConflict)?;
                    let changed = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("UPDATE api_key SET name=$1,description=$2,is_enabled=$3,expires_at=$4,revision=$5,updated_at=$6 WHERE id=$7 AND user_id=$8 AND revision=$9 AND revoked_at IS NULL AND updated_at<=$6")
                            .bind::<Text,_>(&input.name).bind::<Nullable<Text>,_>(&input.description)
                            .bind::<Bool,_>(input.is_enabled).bind::<Nullable<BigInt>,_>(input.expires_at)
                            .bind::<BigInt,_>(next_revision).bind::<BigInt,_>(input.updated_at)
                            .bind::<BigInt,_>(key_id).bind::<BigInt,_>(user_id).bind::<BigInt,_>(input.expected_revision), &mut *conn,
                    ).await.map_err(map_key_error)?;
                    if changed != 1 { return Err(UserRepositoryError::RevisionConflict); }
                    let fresh = diesel_async::RunQueryDsl::get_result::<KeyRow>(
                        diesel::sql_query(format!("{KEY_SELECT} k.user_id=$1 AND k.id=$2"))
                            .bind::<BigInt,_>(user_id).bind::<BigInt,_>(key_id), &mut *conn,
                    ).await?;


                    Ok(fresh.into())
                }).await
            })
        })).await
    }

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
            None,
        )
        .await
    }

    pub async fn rotate_credential_for_user_personal(
        database: &DatabaseRuntime,
        user_id: i64,
        key_id: i64,
        expected_revision: i64,
        issuance: &ApiKeyIssuance,
        now: i64,
        session: PersonalKeySession,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        Self::rotate_credential_for_user_internal(
            database,
            user_id,
            key_id,
            expected_revision,
            issuance,
            now,
            Some(session),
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
        personal: Option<PersonalKeySession>,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        if user_id <= 0 || key_id <= 0 || expected_revision < 0 || issuance.id <= 0 || now < 0 {
            return Err(UserRepositoryError::InvalidKey(
                "invalid Key rotation".into(),
            ));
        }
        let credential_id = issuance.id;
        let hash = issuance.api_key_hash.clone();
        let mask = issuance.key_mask.clone();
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
                    validate_personal_key_session!(conn, personal, user_id, now);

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
                        diesel::sql_query("INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,created_at,revoked_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,NULL)")
                            .bind::<BigInt,_>(credential_id).bind::<BigInt,_>(key_id).bind::<Text,_>(&hash)
                            .bind::<Text,_>(&mask)
                            .bind::<Nullable<Binary>,_>(ciphertext).bind::<Nullable<Binary>,_>(nonce)
                            .bind::<Nullable<Integer>,_>(format_version).bind::<Nullable<Text>,_>(fingerprint)
                            .bind::<BigInt,_>(now), &mut *conn,
                    ).await.map_err(map_key_error)?;
                    let changed = diesel_async::RunQueryDsl::execute(
                        diesel::sql_query("UPDATE api_key SET revision=$1,updated_at=$2 WHERE id=$3 AND user_id=$4 AND revision=$5 AND revoked_at IS NULL AND updated_at<=$2")
                            .bind::<BigInt,_>(next_revision).bind::<BigInt,_>(now).bind::<BigInt,_>(key_id)
                            .bind::<BigInt,_>(user_id).bind::<BigInt,_>(expected_revision), &mut *conn,
                    ).await?;
                    if changed != 1 { return Err(UserRepositoryError::RevisionConflict); }
                    let fresh = diesel_async::RunQueryDsl::get_result::<KeyRow>(
                        diesel::sql_query(format!("{KEY_SELECT} k.user_id=$1 AND k.id=$2"))
                            .bind::<BigInt,_>(user_id).bind::<BigInt,_>(key_id), &mut *conn,
                    ).await?;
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

    pub async fn summary_for_user(
        database: &DatabaseRuntime,
        user_id: i64,
        now_ms: i64,
    ) -> Result<UserKeySummary, UserRepositoryError> {
        if user_id <= 0 || now_ms < 0 {
            return Err(UserRepositoryError::InvalidSearch(
                "invalid User Key summary".into(),
            ));
        }
        let soon = now_ms.saturating_add(7 * 86_400_000);
        // SQLite assigns parameter slots in first-appearance order, including SELECT expressions.
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| Box::pin(async move {
            async_db_execute!(connection as conn, no_models, {
                diesel_async::RunQueryDsl::get_result::<UserKeySummary>(
                    diesel::sql_query("SELECT COUNT(*) AS total,COUNT(CASE WHEN k.is_enabled AND (k.expires_at IS NULL OR k.expires_at>$1) AND EXISTS(SELECT 1 FROM api_key_credential c WHERE c.api_key_id=k.id AND c.revoked_at IS NULL) THEN 1 END) AS active,COUNT(CASE WHEN k.is_enabled AND k.expires_at>$1 AND k.expires_at<=$2 AND EXISTS(SELECT 1 FROM api_key_credential c WHERE c.api_key_id=k.id AND c.revoked_at IS NULL) THEN 1 END) AS expiring,MIN(CASE WHEN k.is_enabled AND k.expires_at>$1 AND EXISTS(SELECT 1 FROM api_key_credential c WHERE c.api_key_id=k.id AND c.revoked_at IS NULL) THEN k.expires_at END) AS next_expires_at FROM api_key k WHERE k.user_id=$3 AND k.revoked_at IS NULL")
                        .bind::<BigInt,_>(now_ms).bind::<BigInt,_>(soon).bind::<BigInt,_>(user_id), &mut **conn,
                ).await.map_err(UserRepositoryError::from)
            })
        })).await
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
                    diesel::sql_query("SELECT COUNT(*) AS value FROM api_key WHERE user_id=$1 AND revoked_at IS NULL")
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

    pub async fn issue(
        database: &DatabaseRuntime,
        input: CreateUserKeyInput,
        issuance: &ApiKeyIssuance,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        Self::issue_internal(database, input, issuance, None).await
    }

    pub async fn issue_personal(
        database: &DatabaseRuntime,
        input: CreateUserKeyInput,
        issuance: &ApiKeyIssuance,
        session: PersonalKeySession,
    ) -> Result<UserKeySnapshot, UserRepositoryError> {
        Self::issue_internal(database, input, issuance, Some(session)).await
    }

    async fn issue_internal(
        database: &DatabaseRuntime,
        input: CreateUserKeyInput,
        issuance: &ApiKeyIssuance,
        personal: Option<PersonalKeySession>,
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
        let mask = issuance.key_mask.clone();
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
                        validate_personal_key_session!(conn, personal, input.user_id, input.created_at);
                        let owner = diesel_async::RunQueryDsl::get_result::<IdRow>(
                            diesel::sql_query("SELECT id FROM users WHERE id=$1")
                                .bind::<BigInt,_>(input.user_id), &mut *conn,
                        ).await.optional()?.map(|row| row.id);
                        if owner.is_none() { return Err(UserRepositoryError::NotFound(input.user_id)); }
                        check_key_capacity!(conn, input.user_id, max_keys_per_user, false);
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO api_key(id,user_id,name,description,is_enabled,expires_at,revision,revoked_at,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,0,NULL,$7,$7)")
                                .bind::<BigInt,_>(key_id).bind::<BigInt,_>(input.user_id)
                                .bind::<Text,_>(&input.name).bind::<Nullable<Text>,_>(&input.description)
                                .bind::<Bool,_>(input.is_enabled).bind::<Nullable<BigInt>,_>(input.expires_at)
                                .bind::<BigInt,_>(input.created_at), &mut *conn,
                        ).await.map_err(map_key_error)?;
                        let (ciphertext,nonce,format_version,fingerprint) = encrypted
                            .map(|(c,n,v,f)| (Some(c),Some(n),Some(v),Some(f)))
                            .unwrap_or((None,None,None,None));
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,created_at,revoked_at) VALUES($1,$1,$2,$3,$4,$5,$6,$7,$8,NULL)")
                                .bind::<BigInt,_>(key_id).bind::<Text,_>(&key_hash)
                                .bind::<Text,_>(&mask)
                                .bind::<Nullable<Binary>,_>(ciphertext).bind::<Nullable<Binary>,_>(nonce)
                                .bind::<Nullable<Integer>,_>(format_version).bind::<Nullable<Text>,_>(fingerprint)
                                .bind::<BigInt,_>(input.created_at), &mut *conn,
                        ).await.map_err(map_key_error)?;
                        let row = diesel_async::RunQueryDsl::get_result::<KeyRow>(
                            diesel::sql_query(format!("{KEY_SELECT} k.id=$1"))
                                .bind::<BigInt,_>(key_id), &mut *conn,
                        ).await?;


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

    pub async fn revoke(
        database: &DatabaseRuntime,
        key_id: i64,
        expected_revision: i64,
        now: i64,
    ) -> Result<(), UserRepositoryError> {
        Self::revoke_internal(database, key_id, expected_revision, now, None).await
    }

    pub async fn revoke_personal(
        database: &DatabaseRuntime,
        key_id: i64,
        expected_revision: i64,
        now: i64,
        session: PersonalKeySession,
    ) -> Result<(), UserRepositoryError> {
        Self::revoke_internal(database, key_id, expected_revision, now, Some(session)).await
    }

    async fn revoke_internal(
        database: &DatabaseRuntime,
        key_id: i64,
        expected_revision: i64,
        now: i64,
        personal: Option<PersonalKeySession>,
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
                            diesel::sql_query("SELECT user_id AS id FROM api_key WHERE id=$1 AND revoked_at IS NULL")
                                .bind::<BigInt,_>(key_id), &mut *conn,
                        ).await.optional()?.ok_or(UserRepositoryError::NotFound(key_id))?.id;
                        validate_personal_key_session!(conn, personal, owner, now);
                        let next_revision = expected_revision.checked_add(1)
                            .ok_or_else(|| UserRepositoryError::InvalidKey("revision overflow".into()))?;
                        let changed = diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("UPDATE api_key SET revoked_at=$1,updated_at=$1,revision=$2 WHERE id=$3 AND revision=$4 AND revoked_at IS NULL AND created_at<=$1")
                                .bind::<BigInt,_>(now).bind::<BigInt,_>(next_revision)
                                .bind::<BigInt,_>(key_id).bind::<BigInt,_>(expected_revision), &mut *conn,
                        ).await?;
                        if changed != 1 { return Err(UserRepositoryError::RevisionConflict); }
                        let revoked = diesel_async::RunQueryDsl::execute(
                            diesel::sql_query("UPDATE api_key_credential SET api_key_hash=NULL,secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,revoked_at=$1 WHERE api_key_id=$2 AND revoked_at IS NULL AND created_at<=$1")
                                .bind::<BigInt,_>(now).bind::<BigInt,_>(key_id), &mut *conn,
                        ).await?;
                        if revoked != 1 { return Err(UserRepositoryError::Inconsistent); }


                        Ok(())
                    }).await
                })
            })
        }).await
    }
}
