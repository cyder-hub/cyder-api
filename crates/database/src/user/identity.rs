use cyder_domain::user::{UserRoot, UserRootState};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Bool, Text},
};
#[derive(QueryableByName)]
pub(crate) struct UserRootRow {
    #[diesel(sql_type=BigInt)]
    pub id: i64,
    #[diesel(sql_type=Text)]
    pub username: String,
    #[diesel(sql_type=Text)]
    pub nickname: String,
    #[diesel(sql_type=Text)]
    pub role: String,
    #[diesel(sql_type=Bool)]
    pub is_enabled: bool,
    #[diesel(sql_type=BigInt)]
    pub revision: i64,
    #[diesel(sql_type=BigInt)]
    pub created_at: i64,
    #[diesel(sql_type=BigInt)]
    pub updated_at: i64,
}
impl UserRootRow {
    pub(crate) fn decode(self) -> Result<UserRoot, cyder_domain::user::UserError> {
        UserRoot::from_state(UserRootState {
            id: self.id,
            username: self.username,
            nickname: self.nickname,
            role: self.role.parse()?,
            is_enabled: self.is_enabled,
            revision: self.revision,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}
