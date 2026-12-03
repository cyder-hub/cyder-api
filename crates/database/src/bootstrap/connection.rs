//! Bounded catalog queries shared by the two synchronous startup connections.
use cyder_domain::fx::FxRateFact;
use diesel::{
    PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

use super::{BootstrapError, Result};

pub(super) enum Connection<'a> {
    Sqlite(&'a mut SqliteConnection),
    Postgres(&'a mut PgConnection),
}

#[derive(QueryableByName)]
struct TextRow {
    #[diesel(sql_type = Text)]
    value: String,
}

#[derive(QueryableByName)]
struct NumberRow {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

#[derive(QueryableByName)]
pub(super) struct SettingRow {
    #[diesel(sql_type = Text)]
    pub setting_key: String,
    #[diesel(sql_type = Text)]
    pub value_json: String,
    #[diesel(sql_type = BigInt)]
    pub revision: i64,
    #[diesel(sql_type = BigInt)]
    pub updated_at: i64,
}

impl Connection<'_> {
    pub fn is_postgres(&self) -> bool {
        matches!(self, Self::Postgres(_))
    }

    pub fn number(&mut self, sql: &str) -> Result<i64> {
        Ok(match self {
            Self::Sqlite(conn) => diesel::sql_query(sql).get_result::<NumberRow>(*conn),
            Self::Postgres(conn) => diesel::sql_query(sql).get_result::<NumberRow>(*conn),
        }?
        .value)
    }

    pub fn text(&mut self, sql: &str) -> Result<String> {
        Ok(match self {
            Self::Sqlite(conn) => diesel::sql_query(sql).get_result::<TextRow>(*conn),
            Self::Postgres(conn) => diesel::sql_query(sql).get_result::<TextRow>(*conn),
        }?
        .value)
    }

    pub fn texts(&mut self, sql: &str) -> Result<Vec<String>> {
        let rows = match self {
            Self::Sqlite(conn) => diesel::sql_query(sql).load::<TextRow>(*conn),
            Self::Postgres(conn) => diesel::sql_query(sql).load::<TextRow>(*conn),
        }?;
        Ok(rows.into_iter().map(|row| row.value).collect())
    }

    pub fn execute(&mut self, sql: &str) -> Result<()> {
        match self {
            Self::Sqlite(conn) => conn.batch_execute(sql),
            Self::Postgres(conn) => conn.batch_execute(sql),
        }?;
        Ok(())
    }

    pub fn settings(&mut self) -> Result<Vec<SettingRow>> {
        // Four keys are a closed domain, not a general configuration store.
        let query = "SELECT setting_key,value_json,revision,updated_at FROM system_setting ORDER BY setting_key LIMIT 5";
        Ok(match self {
            Self::Sqlite(conn) => diesel::sql_query(query).load::<SettingRow>(*conn),
            Self::Postgres(conn) => diesel::sql_query(query).load::<SettingRow>(*conn),
        }?)
    }

    pub fn seed(&mut self, key: &str, value: &str, initialized_at: i64) -> Result<()> {
        let query = diesel::sql_query(
            "INSERT INTO system_setting(setting_key,value_json,revision,updated_at) VALUES($1,$2,$3,$4)",
        )
        .bind::<Text, _>(key)
        .bind::<Text, _>(value)
        .bind::<BigInt, _>(0_i64)
        .bind::<BigInt, _>(initialized_at);
        let inserted = match self {
            Self::Sqlite(conn) => query.execute(*conn),
            Self::Postgres(conn) => query.execute(*conn),
        }?;
        if inserted != 1 {
            return Err(BootstrapError::Settings);
        }
        Ok(())
    }

    pub fn seed_preset_fx(&mut self, fact: &FxRateFact) -> Result<()> {
        let row = crate::fx_rate::FxRateFactRow::from(fact);
        let query = diesel::sql_query(
            "INSERT INTO fx_rate_fact(id,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at) VALUES($1,$2,$3,$4,$5,NULL,NULL,$6)",
        )
        .bind::<BigInt, _>(row.id)
        .bind::<Text, _>(row.quote_currency)
        .bind::<BigInt, _>(row.rate_numerator)
        .bind::<BigInt, _>(row.rate_denominator)
        .bind::<Text, _>(row.source)
        .bind::<BigInt, _>(row.effective_at);
        match self {
            Self::Sqlite(conn) => query.execute(*conn),
            Self::Postgres(conn) => query.execute(*conn),
        }?;
        Ok(())
    }
}
