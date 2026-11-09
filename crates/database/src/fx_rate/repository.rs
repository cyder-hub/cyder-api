use super::FxRateFactRow;
use crate::{
    error::PersistenceError,
    runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
    system_setting::{SettingRow, SystemSettingRepositoryError},
};
use cyder_domain::{
    fx::{
        FxAutomaticAttempt, FxAutomaticDecision, FxControlState, FxError, FxFactCandidate,
        FxFactChange, FxRateFact, FxStatePair,
    },
    system_setting::SystemSettingKey,
};
use diesel::{
    OptionalExtension,
    sql_types::{BigInt, Nullable, Text},
};
use diesel_async::{AsyncConnection, RunQueryDsl};
use thiserror::Error;

const FACT_COLUMNS: &str = "id,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at";

#[derive(Clone, Copy)]
enum OrderedFactQuery {
    Current,
    AtPricingTime,
    History,
    BeforeCursor,
}
impl OrderedFactQuery {
    fn sql(self) -> String {
        let (condition, limit) = match self {
            Self::Current => ("", "1"),
            Self::AtPricingTime => (" AND effective_at<=$1", "1"),
            Self::History => ("", "$1"),
            Self::BeforeCursor => (" AND (effective_at,id)<($1,$2)", "$3"),
        };
        format!(
            "SELECT {FACT_COLUMNS} FROM fx_rate_fact WHERE quote_currency='CNY'{condition} ORDER BY effective_at DESC,id DESC LIMIT {limit}"
        )
    }
}

// Keep synchronous Diesel traits out of the asynchronous raw-query methods.
macro_rules! fx_connection {
    ($connection:ident as $conn:ident, no_models, write_transaction($error:ty), $body:expr) => {{
        match $connection {
            RuntimeConnection::Postgres($conn) => $conn.transaction::<_, $error, _>($body).await,
            RuntimeConnection::Sqlite($conn) => {
                $conn.immediate_transaction::<_, $error, _>($body).await
            }
        }
    }};
    ($connection:ident as $conn:ident, no_models, $body:block) => {{
        match $connection {
            RuntimeConnection::Postgres($conn) => $body,
            RuntimeConnection::Sqlite($conn) => $body,
        }
    }};
}

#[derive(Debug, Error)]
pub enum FxRateRepositoryError {
    #[error(transparent)]
    Domain(#[from] FxError),
    #[error(transparent)]
    Setting(#[from] SystemSettingRepositoryError),
    #[error(transparent)]
    Database(#[from] diesel::result::Error),
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("FX cursor does not identify a persisted fact")]
    CursorNotFound,
    #[error("invalid FX query limit or timestamp")]
    InvalidQuery,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxMutationResult {
    pub state: FxControlState,
    pub created: bool,
    pub changed: bool,
    pub refresh_immediately: bool,
    pub discarded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxFactCursor {
    pub effective_at: i64,
    pub id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxFactPage {
    pub items: Vec<FxRateFact>,
    pub next_cursor: Option<FxFactCursor>,
}

pub struct FxRateRepository;

// Every writer takes the setting lock BEFORE looking at the current immutable
// fact. SQLite's immediate transaction reserves the writer before any read;
// PostgreSQL locks only this setting row. Readers use SHARE for a consistent
// setting/fact pair, without writing unchanged settings.
macro_rules! control {
    ($conn:expr, $backend:expr, $write:expr) => {{
        let suffix = match ($backend, $write) {
            (DatabaseBackendKind::Postgres, true) => " FOR UPDATE",
            (DatabaseBackendKind::Postgres, false) => " FOR SHARE",
            (DatabaseBackendKind::Sqlite, _) => "",
        };
        let setting = diesel::sql_query(format!(
            "SELECT value_json,revision,updated_at FROM system_setting WHERE setting_key=$1{suffix}"
        ))
        .bind::<Text, _>(SystemSettingKey::FxAutomaticEnabled.as_str())
        .get_result::<SettingRow>(&mut *$conn)
        .await
        .optional()?
        .ok_or(SystemSettingRepositoryError::Inconsistent(
            "fx.automatic_enabled",
        ))?
        .decode(SystemSettingKey::FxAutomaticEnabled)?;
        let current = diesel::sql_query(OrderedFactQuery::Current.sql())
            .get_result::<FxRateFactRow>(&mut *$conn)
            .await
            .optional()?
            .map(FxRateFact::try_from)
            .transpose()?;
        FxControlState::try_new(setting, current)?
    }};
}

enum Mutation {
    Manual {
        expected: FxStatePair,
        target: FxFactCandidate,
    },
    Toggle {
        expected: FxStatePair,
        enabled: bool,
    },
    Automatic {
        attempt: FxAutomaticAttempt,
        target: FxFactCandidate,
    },
}

impl FxRateRepository {
    pub async fn control(
        database: &DatabaseRuntime,
    ) -> Result<FxControlState, FxRateRepositoryError> {
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    fx_connection!(connection as conn, no_models, {
                        conn.transaction::<_, FxRateRepositoryError, _>(async move |conn| {
                            Ok(control!(conn, backend, false))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn fact(
        database: &DatabaseRuntime,
        id: i64,
    ) -> Result<Option<FxRateFact>, FxRateRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = fx_connection!(connection as conn, no_models, {
                        diesel::sql_query(format!(
                            "SELECT {FACT_COLUMNS} FROM fx_rate_fact WHERE id=$1"
                        ))
                        .bind::<BigInt, _>(id)
                        .get_result::<FxRateFactRow>(&mut **conn)
                        .await
                        .optional()
                    })?;
                    Ok(row.map(FxRateFact::try_from).transpose()?)
                })
            })
            .await
    }

    /// One committed immutable version, selected once before dispatch. No
    /// same-currency exemption or default rate is synthesized here.
    pub async fn effective_at(
        database: &DatabaseRuntime,
        pricing_at: i64,
    ) -> Result<Option<FxRateFact>, FxRateRepositoryError> {
        if pricing_at < 0 {
            return Err(FxRateRepositoryError::InvalidQuery);
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = fx_connection!(connection as conn, no_models, {
                        diesel::sql_query(OrderedFactQuery::AtPricingTime.sql())
                            .bind::<BigInt, _>(pricing_at)
                            .get_result::<FxRateFactRow>(&mut **conn)
                            .await
                            .optional()
                    })?;
                    Ok(row.map(FxRateFact::try_from).transpose()?)
                })
            })
            .await
    }

    pub async fn list(
        database: &DatabaseRuntime,
        cursor: Option<FxFactCursor>,
        limit: i64,
    ) -> Result<FxFactPage, FxRateRepositoryError> {
        if !(1..=200).contains(&limit) {
            return Err(FxRateRepositoryError::InvalidQuery);
        }
        database.run_domain_error(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            fx_connection!(connection as conn,no_models,{
                if let Some(cursor)=cursor {
                    let existing=diesel::sql_query(format!("SELECT {FACT_COLUMNS} FROM fx_rate_fact WHERE id=$1 AND effective_at=$2"))
                        .bind::<BigInt,_>(cursor.id).bind::<BigInt,_>(cursor.effective_at)
                        .get_result::<FxRateFactRow>(&mut **conn).await.optional()?;
                    if existing.is_none() {return Err(FxRateRepositoryError::CursorNotFound)}
                }
                let rows=if let Some(cursor)=cursor {
                    diesel::sql_query(OrderedFactQuery::BeforeCursor.sql())
                        .bind::<BigInt,_>(cursor.effective_at).bind::<BigInt,_>(cursor.id).bind::<BigInt,_>(limit+1)
                        .load::<FxRateFactRow>(&mut **conn).await?
                }else{
                    diesel::sql_query(OrderedFactQuery::History.sql())
                        .bind::<BigInt,_>(limit+1).load::<FxRateFactRow>(&mut **conn).await?
                };
                let mut items=rows.into_iter().map(FxRateFact::try_from).collect::<Result<Vec<_>,_>>()?;
                let more=items.len()>limit as usize;items.truncate(limit as usize);
                let next_cursor=if more {items.last().map(|f|FxFactCursor{effective_at:f.effective_at(),id:f.id()})}else{None};
                Ok(FxFactPage{items,next_cursor})
            })
        })).await
    }

    pub async fn publish_automatic(
        database: &DatabaseRuntime,
        attempt: FxAutomaticAttempt,
        target: FxFactCandidate,
        adopted_at: i64,
    ) -> Result<FxMutationResult, FxRateRepositoryError> {
        Self::mutate(
            database,
            Mutation::Automatic { attempt, target },
            adopted_at,
        )
        .await
    }
    pub async fn manual(
        database: &DatabaseRuntime,
        expected: FxStatePair,
        target: FxFactCandidate,
        adopted_at: i64,
    ) -> Result<FxMutationResult, FxRateRepositoryError> {
        Self::mutate(database, Mutation::Manual { expected, target }, adopted_at).await
    }
    pub async fn toggle(
        database: &DatabaseRuntime,
        expected: FxStatePair,
        enabled: bool,
        adopted_at: i64,
    ) -> Result<FxMutationResult, FxRateRepositoryError> {
        Self::mutate(database, Mutation::Toggle { expected, enabled }, adopted_at).await
    }

    async fn mutate(
        database: &DatabaseRuntime,
        mutation: Mutation,
        adopted_at: i64,
    ) -> Result<FxMutationResult, FxRateRepositoryError> {
        let backend = database.backend();
        let ids = std::sync::Arc::clone(database.id_generator());
        let workload = if matches!(&mutation, Mutation::Automatic { .. }) {
            DatabaseWorkload::Background
        } else {
            DatabaseWorkload::Foreground
        };
        database.run_write_domain_error(workload,move |connection|Box::pin(async move {
            fx_connection!(connection as conn,no_models,write_transaction(FxRateRepositoryError),async move |conn|{
                let current=control!(conn,backend,true);
                let plan=match mutation {
                    Mutation::Manual{expected,target}=>current.plan_manual(expected,target,adopted_at)?,
                    Mutation::Toggle{expected,enabled}=>current.plan_toggle(expected,enabled,adopted_at)?,
                    Mutation::Automatic{attempt,target}=>match current.plan_automatic(attempt,target,adopted_at)? {
                        FxAutomaticDecision::Discard=>return Ok(FxMutationResult{state:current,created:false,changed:false,refresh_immediately:false,discarded:true}),
                        FxAutomaticDecision::Publish(plan)=>plan,
                    },
                };
                let appended=match plan.fact_change() {
                    FxFactChange::Keep=>None,
                    FxFactChange::Append(draft)=>Some(draft.materialize(ids.generate_id())?),
                };
                let changed=plan.setting()!=current.setting()||appended.is_some();
                if changed {

                    if let Some(fact)=&appended {
                        let row=FxRateFactRow::from(fact);
                        diesel::sql_query("INSERT INTO fx_rate_fact(id,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                            .bind::<BigInt,_>(row.id).bind::<Text,_>(row.quote_currency)
                            .bind::<BigInt,_>(row.rate_numerator).bind::<BigInt,_>(row.rate_denominator).bind::<Text,_>(row.source)
                            .bind::<Nullable<Text>,_>(row.provider_date).bind::<Nullable<Text>,_>(row.manual_reason).bind::<BigInt,_>(row.effective_at)
                            .execute(&mut *conn).await?;
                    }
                    if plan.setting()!=current.setting() {
                        let next=plan.setting();
                        let affected=diesel::sql_query("UPDATE system_setting SET value_json=$1,revision=$2,updated_at=$3 WHERE setting_key=$4 AND revision=$5")
                            .bind::<Text,_>(next.value().canonical_json()).bind::<BigInt,_>(next.revision()).bind::<BigInt,_>(next.updated_at())
                            .bind::<Text,_>(next.key().as_str()).bind::<BigInt,_>(current.setting().revision()).execute(&mut *conn).await?;
                        if affected!=1 {return Err(FxError::StateConflict.into())}
                    }
                }
                Ok(FxMutationResult{
                    state:FxControlState::try_new(plan.setting(),appended.clone().or_else(||current.current().cloned()))?,
                    created:appended.is_some(),changed,refresh_immediately:plan.refresh_immediately(),discarded:false,
                })
            })
        })).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::QueryableByName;

    #[derive(QueryableByName)]
    struct Plan {
        #[diesel(sql_type=Text)]
        detail: String,
    }

    #[tokio::test]
    async fn sqlite_all_ordered_fx_reads_use_the_quote_time_identity_index() {
        let (_directory, mut connection) = crate::test_support::fresh::open_sqlite_file();
        crate::test_support::fresh::initialize_sqlite(
            &mut connection,
            crate::bootstrap::BootstrapFailure::None,
        )
        .unwrap();
        for query in [
            OrderedFactQuery::Current,
            OrderedFactQuery::AtPricingTime,
            OrderedFactQuery::History,
            OrderedFactQuery::BeforeCursor,
        ] {
            let sql = format!("EXPLAIN QUERY PLAN {}", query.sql());
            let plan = match query {
                OrderedFactQuery::Current => {
                    diesel::RunQueryDsl::load::<Plan>(diesel::sql_query(sql), &mut connection)
                }
                OrderedFactQuery::AtPricingTime => diesel::RunQueryDsl::load::<Plan>(
                    diesel::sql_query(sql).bind::<BigInt, _>(1_900_000_000_000_i64),
                    &mut connection,
                ),
                OrderedFactQuery::History => diesel::RunQueryDsl::load::<Plan>(
                    diesel::sql_query(sql).bind::<BigInt, _>(5_i64),
                    &mut connection,
                ),
                OrderedFactQuery::BeforeCursor => diesel::RunQueryDsl::load::<Plan>(
                    diesel::sql_query(sql)
                        .bind::<BigInt, _>(1_900_000_000_000_i64)
                        .bind::<BigInt, _>(100_i64)
                        .bind::<BigInt, _>(5_i64),
                    &mut connection,
                ),
            }
            .unwrap()
            .into_iter()
            .map(|row| row.detail)
            .collect::<Vec<_>>();
            assert!(
                plan.iter()
                    .any(|p| p.contains("USING INDEX idx_fx_rate_fact_quote_effective")),
                "{plan:?}"
            );
            assert!(
                !plan
                    .iter()
                    .any(|p| p.contains("TEMP B-TREE") || p.contains("SCAN fx_rate_fact")),
                "{plan:?}"
            );
        }
        drop(connection);
    }
}
