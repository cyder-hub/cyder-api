//! User search over persisted readonly credential masks without secret access.

use super::{UserRepository, UserRepositoryError};
use crate::runtime::DatabaseRuntime;
#[derive(Clone, Debug)]
pub struct UserSearch {
    pub name: Option<String>,
    pub key_mask: Option<String>,
    pub limit: i64,
    pub offset: i64,
}

impl Default for UserSearch {
    fn default() -> Self {
        Self {
            name: None,
            key_mask: None,
            limit: 50,
            offset: 0,
        }
    }
}

pub type UserSearchPage = super::v2::UserPageV2;

pub(super) fn pattern(value: Option<String>, before: bool, after: bool) -> Option<String> {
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
    ) -> Result<super::v2::UserPageV2, UserRepositoryError> {
        super::v2::UserRepositoryV2::search(database, filter).await
    }
}
