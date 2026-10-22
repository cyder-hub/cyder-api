use super::FxRateFactRowV2;
use crate::{
    error::PersistenceError,
    operation_audit::{
        DatabaseMutationAudit,
        mutation::{MutationAudit, append_mutation_audit},
    },
    runtime::{DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, RuntimeConnection},
    system_setting::{SettingRow, SystemSettingRepositoryError},
};
use cyder_domain::{
    cost::rate_card::CurrencyCode,
    fx::v2::{
        FxAutomaticAttemptV2, FxAutomaticDecisionV2, FxControlStateV2, FxErrorV2,
        FxFactCandidateV2, FxFactChangeV2, FxRateFactV2, FxStatePairV2,
    },
    operation_audit::{AuditSummary, OperationKind, OperationTarget},
    system_setting::SystemSettingKey,
};
use diesel::{
    OptionalExtension,
    sql_types::{BigInt, Nullable, Text},
};
use diesel_async::{AsyncConnection, RunQueryDsl};
use thiserror::Error;

const FACT_COLUMNS: &str = "id,base_currency,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at";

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
            "SELECT {FACT_COLUMNS} FROM fx_rate_fact WHERE base_currency='USD' AND quote_currency='CNY'{condition} ORDER BY effective_at DESC,id DESC LIMIT {limit}"
        )
    }
}

// Raw Current29 SQL never imports the temporary Source28 DSL or synchronous
// Diesel query traits used by repositories awaiting their own cutover.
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
pub enum FxRateRepositoryErrorV2 {
    #[error(transparent)]
    Domain(#[from] FxErrorV2),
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
pub struct FxMutationResultV2 {
    pub state: FxControlStateV2,
    pub created: bool,
    pub changed: bool,
    pub refresh_immediately: bool,
    pub discarded: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxFactCursorV2 {
    pub effective_at: i64,
    pub id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxFactPageV2 {
    pub items: Vec<FxRateFactV2>,
    pub next_cursor: Option<FxFactCursorV2>,
}

pub struct FxRateRepositoryV2;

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
        let setting = diesel::sql_query(format!("SELECT value_json,schema_version,revision,updated_at FROM system_setting WHERE setting_key=$1{suffix}"))
            .bind::<Text,_>(SystemSettingKey::FxAutomaticEnabled.as_str())
            .get_result::<SettingRow>(&mut *$conn).await.optional()?
            .ok_or(SystemSettingRepositoryError::Inconsistent("fx.automatic_enabled"))?
            .decode(SystemSettingKey::FxAutomaticEnabled)?;
        let current = diesel::sql_query(OrderedFactQuery::Current.sql())
            .get_result::<FxRateFactRowV2>(&mut *$conn).await.optional()?
            .map(FxRateFactV2::try_from).transpose()?;
        FxControlStateV2::try_new(setting,current)?
    }};
}

enum Mutation {
    Manual {
        expected: FxStatePairV2,
        target: FxFactCandidateV2,
        audit: MutationAudit,
    },
    Toggle {
        expected: FxStatePairV2,
        enabled: bool,
        audit: MutationAudit,
    },
    Automatic {
        attempt: FxAutomaticAttemptV2,
        target: FxFactCandidateV2,
    },
}

impl FxRateRepositoryV2 {
    pub async fn control(
        database: &DatabaseRuntime,
    ) -> Result<FxControlStateV2, FxRateRepositoryErrorV2> {
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    fx_connection!(connection as conn, no_models, {
                        conn.transaction::<_, FxRateRepositoryErrorV2, _>(async move |conn| {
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
    ) -> Result<Option<FxRateFactV2>, FxRateRepositoryErrorV2> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = fx_connection!(connection as conn, no_models, {
                        diesel::sql_query(format!(
                            "SELECT {FACT_COLUMNS} FROM fx_rate_fact WHERE id=$1"
                        ))
                        .bind::<BigInt, _>(id)
                        .get_result::<FxRateFactRowV2>(&mut **conn)
                        .await
                        .optional()
                    })?;
                    Ok(row.map(FxRateFactV2::try_from).transpose()?)
                })
            })
            .await
    }

    /// One committed immutable version, selected once before dispatch. No
    /// same-currency exemption or default rate is synthesized here.
    pub async fn effective_at(
        database: &DatabaseRuntime,
        pricing_at: i64,
    ) -> Result<Option<FxRateFactV2>, FxRateRepositoryErrorV2> {
        if pricing_at < 0 {
            return Err(FxRateRepositoryErrorV2::InvalidQuery);
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    let row = fx_connection!(connection as conn, no_models, {
                        diesel::sql_query(OrderedFactQuery::AtPricingTime.sql())
                            .bind::<BigInt, _>(pricing_at)
                            .get_result::<FxRateFactRowV2>(&mut **conn)
                            .await
                            .optional()
                    })?;
                    Ok(row.map(FxRateFactV2::try_from).transpose()?)
                })
            })
            .await
    }

    pub async fn list(
        database: &DatabaseRuntime,
        cursor: Option<FxFactCursorV2>,
        limit: i64,
    ) -> Result<FxFactPageV2, FxRateRepositoryErrorV2> {
        if !(1..=200).contains(&limit) {
            return Err(FxRateRepositoryErrorV2::InvalidQuery);
        }
        database.run_domain_error(DatabaseWorkload::Foreground,move |connection|Box::pin(async move {
            fx_connection!(connection as conn,no_models,{
                if let Some(cursor)=cursor {
                    let existing=diesel::sql_query(format!("SELECT {FACT_COLUMNS} FROM fx_rate_fact WHERE id=$1 AND effective_at=$2"))
                        .bind::<BigInt,_>(cursor.id).bind::<BigInt,_>(cursor.effective_at)
                        .get_result::<FxRateFactRowV2>(&mut **conn).await.optional()?;
                    if existing.is_none() {return Err(FxRateRepositoryErrorV2::CursorNotFound)}
                }
                let rows=if let Some(cursor)=cursor {
                    diesel::sql_query(OrderedFactQuery::BeforeCursor.sql())
                        .bind::<BigInt,_>(cursor.effective_at).bind::<BigInt,_>(cursor.id).bind::<BigInt,_>(limit+1)
                        .load::<FxRateFactRowV2>(&mut **conn).await?
                }else{
                    diesel::sql_query(OrderedFactQuery::History.sql())
                        .bind::<BigInt,_>(limit+1).load::<FxRateFactRowV2>(&mut **conn).await?
                };
                let mut items=rows.into_iter().map(FxRateFactV2::try_from).collect::<Result<Vec<_>,_>>()?;
                let more=items.len()>limit as usize;items.truncate(limit as usize);
                let next_cursor=if more {items.last().map(|f|FxFactCursorV2{effective_at:f.effective_at(),id:f.id()})}else{None};
                Ok(FxFactPageV2{items,next_cursor})
            })
        })).await
    }

    pub async fn manual_audited(
        database: &DatabaseRuntime,
        expected: FxStatePairV2,
        target: FxFactCandidateV2,
        adopted_at: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<FxMutationResultV2, FxRateRepositoryErrorV2> {
        Self::mutate(
            database,
            Mutation::Manual {
                expected,
                target,
                audit: MutationAudit::Required(audit),
            },
            adopted_at,
        )
        .await
    }
    pub async fn toggle_audited(
        database: &DatabaseRuntime,
        expected: FxStatePairV2,
        enabled: bool,
        adopted_at: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<FxMutationResultV2, FxRateRepositoryErrorV2> {
        Self::mutate(
            database,
            Mutation::Toggle {
                expected,
                enabled,
                audit: MutationAudit::Required(audit),
            },
            adopted_at,
        )
        .await
    }
    pub async fn publish_automatic(
        database: &DatabaseRuntime,
        attempt: FxAutomaticAttemptV2,
        target: FxFactCandidateV2,
        adopted_at: i64,
    ) -> Result<FxMutationResultV2, FxRateRepositoryErrorV2> {
        Self::mutate(
            database,
            Mutation::Automatic { attempt, target },
            adopted_at,
        )
        .await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn manual(
        database: &DatabaseRuntime,
        expected: FxStatePairV2,
        target: FxFactCandidateV2,
        adopted_at: i64,
    ) -> Result<FxMutationResultV2, FxRateRepositoryErrorV2> {
        Self::mutate(
            database,
            Mutation::Manual {
                expected,
                target,
                audit: MutationAudit::HistoricalFixture,
            },
            adopted_at,
        )
        .await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn toggle(
        database: &DatabaseRuntime,
        expected: FxStatePairV2,
        enabled: bool,
        adopted_at: i64,
    ) -> Result<FxMutationResultV2, FxRateRepositoryErrorV2> {
        Self::mutate(
            database,
            Mutation::Toggle {
                expected,
                enabled,
                audit: MutationAudit::HistoricalFixture,
            },
            adopted_at,
        )
        .await
    }

    async fn mutate(
        database: &DatabaseRuntime,
        mutation: Mutation,
        adopted_at: i64,
    ) -> Result<FxMutationResultV2, FxRateRepositoryErrorV2> {
        let backend = database.backend();
        let ids = std::sync::Arc::clone(database.id_generator());
        let workload = if matches!(&mutation, Mutation::Automatic { .. }) {
            DatabaseWorkload::Background
        } else {
            DatabaseWorkload::Foreground
        };
        database.run_domain_error(workload,move |connection|Box::pin(async move {
            fx_connection!(connection as conn,no_models,write_transaction(FxRateRepositoryErrorV2),async move |conn|{
                let current=control!(conn,backend,true);
                let (plan,audit)=match mutation {
                    Mutation::Manual{expected,target,audit}=>{
                        let plan=current.plan_manual(expected,target.clone(),adopted_at)?;
                        let summary=AuditSummary::Fx {
                            base_currency:Some(CurrencyCode::parse("USD").expect("fixed currency")),
                            quote_currency:Some(CurrencyCode::parse("CNY").expect("fixed currency")),
                            rate_numerator:Some(target.ratio().numerator()),rate_denominator:Some(target.ratio().denominator()),
                            automatic_enabled:None,
                        };
                        (plan,Some((audit,OperationKind::FxManualRecord,None,summary)))
                    },
                    Mutation::Toggle{expected,enabled,audit}=>{
                        let plan=current.plan_toggle(expected,enabled,adopted_at)?;
                        let revision=plan.setting().revision();
                        (plan,Some((audit,OperationKind::FxSourceConfigure,Some(revision),AuditSummary::Fx{
                            base_currency:None,quote_currency:None,rate_numerator:None,rate_denominator:None,automatic_enabled:Some(enabled),
                        })))
                    },
                    Mutation::Automatic{attempt,target}=>match current.plan_automatic(attempt,target,adopted_at)? {
                        FxAutomaticDecisionV2::Discard=>return Ok(FxMutationResultV2{state:current,created:false,changed:false,refresh_immediately:false,discarded:true}),
                        FxAutomaticDecisionV2::Publish(plan)=>(plan,None),
                    },
                };
                let appended=match plan.fact_change() {
                    FxFactChangeV2::Keep=>None,
                    FxFactChangeV2::Append(draft)=>Some(draft.materialize(ids.generate_id())?),
                };
                let changed=plan.setting()!=current.setting()||appended.is_some();
                if changed {
                    if let Some((audit,kind,revision,summary))=&audit {
                        audit.require(*kind,OperationTarget::Fx{},*revision)?;
                        audit.require_summary(summary)?;
                    }
                    if let Some(fact)=&appended {
                        let row=FxRateFactRowV2::from(fact);
                        diesel::sql_query("INSERT INTO fx_rate_fact(id,base_currency,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
                            .bind::<BigInt,_>(row.id).bind::<Text,_>(row.base_currency).bind::<Text,_>(row.quote_currency)
                            .bind::<BigInt,_>(row.rate_numerator).bind::<BigInt,_>(row.rate_denominator).bind::<Text,_>(row.source)
                            .bind::<Nullable<Text>,_>(row.provider_date).bind::<Nullable<Text>,_>(row.manual_reason).bind::<BigInt,_>(row.effective_at)
                            .execute(&mut *conn).await?;
                    }
                    if plan.setting()!=current.setting() {
                        let next=plan.setting();
                        let affected=diesel::sql_query("UPDATE system_setting SET value_json=$1,revision=$2,updated_at=$3 WHERE setting_key=$4 AND revision=$5 AND schema_version=1")
                            .bind::<Text,_>(next.value().canonical_json()).bind::<BigInt,_>(next.revision()).bind::<BigInt,_>(next.updated_at())
                            .bind::<Text,_>(next.key().as_str()).bind::<BigInt,_>(current.setting().revision()).execute(&mut *conn).await?;
                        if affected!=1 {return Err(FxErrorV2::StateConflict.into())}
                    }
                    if let Some((audit,..))=&audit {append_mutation_audit!(conn,audit);}
                }
                Ok(FxMutationResultV2{
                    state:FxControlStateV2::try_new(plan.setting(),appended.clone().or_else(||current.current().cloned()))?,
                    created:appended.is_some(),changed,refresh_immediately:plan.refresh_immediately(),discarded:false,
                })
            })
        })).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::{Connection, QueryableByName, SqliteConnection};

    #[derive(QueryableByName)]
    struct Plan {
        #[diesel(sql_type=Text)]
        detail: String,
    }

    #[tokio::test]
    async fn sqlite_all_ordered_fx_reads_use_the_pair_time_identity_index() {
        let db = crate::TestDatabase::new_sqlite_default("phase2-fx-read-plan.sqlite").await;
        let mut connection = SqliteConnection::establish(db.database_url()).unwrap();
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
                    .any(|p| p.contains("USING INDEX idx_phase2_fx_rate_fact_0")),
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
        db.runtime().close_and_drain().await;
    }
}
