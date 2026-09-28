//! Candidate-Schema Manager search. Credential prefix and last-four metadata
//! are searched without reading, decrypting, or comparing full secrets.

use diesel::{
    QueryableByName,
    sql_types::{BigInt, Nullable, Text},
};

use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};

use super::{UserAccountRow, UserAccountSnapshot, UserRepository, UserRepositoryError};

#[derive(Clone, Debug)]
pub struct UserSearch {
    pub name: Option<String>,
    pub key_prefix: Option<String>,
    pub key_last4: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

impl Default for UserSearch {
    fn default() -> Self {
        Self {
            name: None,
            key_prefix: None,
            key_last4: None,
            limit: 50,
            offset: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSearchPage {
    pub users: Vec<UserAccountSnapshot>,
    pub total: i64,
}

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

const SEARCH_FILTER: &str = "($1 IS NULL OR lower(u.username) LIKE $1 ESCAPE '!' OR lower(u.nickname) LIKE $1 ESCAPE '!') AND ($2 IS NULL OR EXISTS(SELECT 1 FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id WHERE k.user_id=u.id AND lower(c.key_prefix) LIKE $2 ESCAPE '!')) AND ($3 IS NULL OR EXISTS(SELECT 1 FROM api_key k JOIN api_key_credential c ON c.api_key_id=k.id WHERE k.user_id=u.id AND lower(c.key_last4) LIKE $3 ESCAPE '!'))";

fn pattern(value: Option<String>, before: bool, after: bool) -> Option<String> {
    value.and_then(|value| {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return None;
        }
        let mut result = String::new();
        if before {
            result.push('%');
        }
        for character in trimmed.to_lowercase().chars() {
            if matches!(character, '%' | '_' | '!') {
                result.push('!');
            }
            result.push(character);
        }
        if after {
            result.push('%');
        }
        Some(result)
    })
}

impl UserRepository {
    pub async fn search(
        database: &DatabaseRuntime,
        filter: UserSearch,
    ) -> Result<UserSearchPage, UserRepositoryError> {
        if !(1..=100).contains(&filter.limit) || filter.offset < 0 {
            return Err(UserRepositoryError::InvalidSearch(
                "invalid page bounds".into(),
            ));
        }
        let name = pattern(filter.name, true, true);
        let prefix = pattern(filter.key_prefix, false, true);
        let suffix = pattern(filter.key_last4, true, false);
        database.run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                let (total, rows) = async_db_execute!(connection as conn, no_models, {
                    let total = diesel_async::RunQueryDsl::get_result::<CountRow>(
                        diesel::sql_query(format!("SELECT COUNT(*) AS value FROM users u WHERE {SEARCH_FILTER}"))
                            .bind::<Nullable<Text>,_>(name.clone())
                            .bind::<Nullable<Text>,_>(prefix.clone())
                            .bind::<Nullable<Text>,_>(suffix.clone()), &mut **conn,
                    ).await?.value;
                    let rows = diesel_async::RunQueryDsl::load::<UserAccountRow>(
                        diesel::sql_query(format!("{} WHERE {SEARCH_FILTER} ORDER BY u.username,u.id LIMIT $4 OFFSET $5", super::USER_ACCOUNT_SELECT))
                            .bind::<Nullable<Text>,_>(name)
                            .bind::<Nullable<Text>,_>(prefix)
                            .bind::<Nullable<Text>,_>(suffix)
                            .bind::<BigInt,_>(filter.limit)
                            .bind::<BigInt,_>(filter.offset), &mut **conn,
                    ).await?;
                    Ok::<_, UserRepositoryError>((total, rows))
                })?;
                Ok(UserSearchPage {
                    users: rows.into_iter().map(UserAccountRow::decode).collect::<Result<_,_>>()?,
                    total,
                })
            })
        }).await
    }
}
