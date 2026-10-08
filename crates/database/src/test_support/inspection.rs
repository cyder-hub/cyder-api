//! Explicit, connection-owned inspection and fault locks for SQLite fixtures.
//! Compiled only with the enclosing test support module. Production services
//! never obtain a raw connection or execute SQL through this fixture API.

use diesel::{
    Connection, QueryableByName, RunQueryDsl, SqliteConnection, connection::SimpleConnection,
};

pub struct SqliteFixtureConnection {
    connection: SqliteConnection,
}

impl SqliteFixtureConnection {
    pub fn connect(database_url: &str) -> Result<Self, diesel::ConnectionError> {
        SqliteConnection::establish(database_url).map(|connection| Self { connection })
    }

    pub fn load<T: QueryableByName<diesel::sqlite::Sqlite> + 'static>(
        &mut self,
        statement: impl Into<String>,
    ) -> Result<Vec<T>, diesel::result::Error> {
        diesel::sql_query(statement.into()).load::<T>(&mut self.connection)
    }

    pub fn get_result<T: QueryableByName<diesel::sqlite::Sqlite> + 'static>(
        &mut self,
        statement: impl Into<String>,
    ) -> Result<T, diesel::result::Error> {
        diesel::sql_query(statement.into()).get_result::<T>(&mut self.connection)
    }

    pub fn load_with_text<T: QueryableByName<diesel::sqlite::Sqlite> + 'static>(
        &mut self,
        statement: impl Into<String>,
        parameter: &str,
    ) -> Result<Vec<T>, diesel::result::Error> {
        diesel::sql_query(statement.into())
            .bind::<diesel::sql_types::Text, _>(parameter.to_owned())
            .load::<T>(&mut self.connection)
    }

    pub fn batch_execute(&mut self, statement: &str) -> Result<(), diesel::result::Error> {
        self.connection.batch_execute(statement)
    }
}
