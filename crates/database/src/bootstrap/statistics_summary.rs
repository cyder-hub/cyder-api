//! Candidate DDL and bounded initialization run inside the caller's startup
//! transaction. Registration is the final write, after the 16-shard audit.
use super::MigrationBootstrapResult;
use super::statistics_summary_state::{StatisticsSummaryInitialization, SummaryAccumulator};
use diesel::{
    PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Bool, Text},
};
use std::time::{Duration, Instant};

pub(crate) const VERSION: &str = "20261008100000";
const PAGE: usize = 500;
const BUDGET: Duration = Duration::from_secs(30);
const SQLITE_SQL: &str = include_str!(
    "../../migrations/sqlite_r102/2026-10-08-100000_operations_statistics_summary/up.sql"
);
const POSTGRES_SQL: &str = include_str!(
    "../../migrations/postgres_r102/2026-10-08-100000_operations_statistics_summary/up.sql"
);
// Keep the epoch equality before the cursor range in the matching index.
// Separate first pages avoid nullable-cursor OR predicates that inhibit seeks.
const MARKER_FIRST_PAGE: &str = "SELECT request_record_id,family,amount_kind,status FROM statistics_ingest_state WHERE schema_epoch=$1 ORDER BY request_record_id,family,amount_kind LIMIT 500";
const MARKER_NEXT_PAGE: &str = "SELECT request_record_id,family,amount_kind,status FROM statistics_ingest_state WHERE schema_epoch=$1 AND (request_record_id,family,amount_kind)>($2,$3,$4) ORDER BY request_record_id,family,amount_kind LIMIT 500";
const MONEY_FIRST_PAGE: &str = "SELECT request_record_id,usd_mask FROM statistics_operations_money_state ORDER BY request_record_id LIMIT 500";
const MONEY_NEXT_PAGE: &str = "SELECT request_record_id,usd_mask FROM statistics_operations_money_state WHERE request_record_id>$1 ORDER BY request_record_id LIMIT 500";
#[derive(Default)]
pub(crate) struct InitializeOptions {
    #[cfg(any(test, feature = "test-support"))]
    pub test: crate::statistics::StatisticsSummaryTestOptions,
}
impl InitializeOptions {
    fn budget(&self) -> Duration {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(budget) = self.test.budget {
            return budget;
        }
        BUDGET
    }
    fn check(&self, start: Instant, pages: usize) -> MigrationBootstrapResult {
        if start.elapsed() >= self.budget() {
            return Err(
                "statistics summary initialization exceeded 30-second page-work budget".into(),
            );
        }
        #[cfg(any(test, feature = "test-support"))]
        if self.test.fail_after_page == Some(pages) {
            return Err("injected statistics summary page failure".into());
        }
        #[cfg(not(any(test, feature = "test-support")))]
        let _ = pages;
        Ok(())
    }
}
#[derive(QueryableByName)]
struct MarkerRow {
    #[diesel(sql_type=BigInt)]
    request_record_id: i64,
    #[diesel(sql_type=Text)]
    family: String,
    #[diesel(sql_type=Text)]
    amount_kind: String,
    #[diesel(sql_type=Text)]
    status: String,
}
#[derive(QueryableByName)]
struct MoneyRow {
    #[diesel(sql_type=BigInt)]
    request_record_id: i64,
    #[diesel(sql_type=BigInt)]
    usd_mask: i64,
}
#[derive(QueryableByName)]
struct Value {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
#[derive(QueryableByName)]
struct TextValue {
    #[diesel(sql_type=Text)]
    value: String,
}
fn micros(start: Instant) -> u64 {
    start.elapsed().as_micros().try_into().unwrap_or(u64::MAX)
}

macro_rules! initialize {
    ($name:ident,$connection:ty) => {
        pub(crate) fn $name(connection:&mut $connection, options:&InitializeOptions) -> MigrationBootstrapResult<StatisticsSummaryInitialization> {
            let started=Instant::now();
            let mut report=StatisticsSummaryInitialization::default();
            let mut sums=SummaryAccumulator::default();
            let epoch=diesel::sql_query("SELECT schema_epoch AS value FROM statistics_projection_summary_control WHERE id=1").get_result::<Value>(connection)?.value;
            if epoch!=3 {return Err("statistics summary initialization requires epoch3".into());}
            let mut cursor=None::<(i64,String,String)>;
            loop {
                options.check(started,report.marker_pages+report.money_pages)?;
                let rows=match &cursor {
                    None=>diesel::sql_query(MARKER_FIRST_PAGE).bind::<BigInt,_>(epoch).load::<MarkerRow>(connection)?,
                    Some((id,family,amount_kind))=>diesel::sql_query(MARKER_NEXT_PAGE)
                        .bind::<BigInt,_>(epoch).bind::<BigInt,_>(*id).bind::<Text,_>(family).bind::<Text,_>(amount_kind).load::<MarkerRow>(connection)?,
                };
                if rows.is_empty() {break;}
                report.max_page_rows=report.max_page_rows.max(rows.len());
                report.marker_rows+=rows.len();report.marker_pages+=1;
                for row in &rows { sums.marker(row.request_record_id,&row.status)?; }
                let last=rows.last().expect("nonempty page");
                cursor=Some((last.request_record_id,last.family.clone(),last.amount_kind.clone()));
                options.check(started,report.marker_pages+report.money_pages)?;
                if rows.len()<PAGE {break;}
            }
            let mut cursor=None::<i64>;
            loop {
                options.check(started,report.marker_pages+report.money_pages)?;
                let rows=match cursor {
                    None=>diesel::sql_query(MONEY_FIRST_PAGE).load::<MoneyRow>(connection)?,
                    Some(id)=>diesel::sql_query(MONEY_NEXT_PAGE).bind::<BigInt,_>(id).load::<MoneyRow>(connection)?,
                };
                if rows.is_empty() {break;}
                report.max_page_rows=report.max_page_rows.max(rows.len());
                report.money_rows+=rows.len();report.money_pages+=1;
                for row in &rows { sums.money(row.request_record_id,row.usd_mask)?; }
                cursor=Some(rows.last().expect("nonempty page").request_record_id);
                options.check(started,report.marker_pages+report.money_pages)?;
                if rows.len()<PAGE {break;}
            }
            for (id,counts) in sums.0.into_iter().enumerate() {
                let updated=diesel::sql_query("UPDATE statistics_projection_summary_shard SET pending_count=$1,awaiting_usd_count=$2,ingested_count=$3,usd_mask_sum=$4 WHERE shard_id=$5")
                    .bind::<BigInt,_>(counts.pending).bind::<BigInt,_>(counts.awaiting_usd).bind::<BigInt,_>(counts.ingested).bind::<BigInt,_>(counts.usd_mask).bind::<BigInt,_>(id as i64).execute(connection)?;
                if updated!=1 {return Err("statistics summary initialization missing shard".into());}
            }
            let count=diesel::sql_query("SELECT COUNT(*) AS value FROM statistics_projection_summary_shard").get_result::<Value>(connection)?.value;
            if count!=16 {return Err("statistics summary initialization invalid shard count".into());}
            options.check(started,report.marker_pages+report.money_pages)?;
            if diesel::sql_query("UPDATE statistics_projection_summary_control SET initialized=$1 WHERE id=1 AND initialized=$2")
                .bind::<Bool,_>(true).bind::<Bool,_>(false).execute(connection)?!=1 {return Err("statistics summary initialization invalid control".into());}
            report.initialization_elapsed_us=micros(started);
            Ok(report)
        }
    }
}
initialize!(initialize_sqlite, SqliteConnection);
initialize!(initialize_postgres, PgConnection);

macro_rules! apply {
    ($name:ident,$connection:ty,$sql:ident,$initialize:ident,$pg:literal) => {
        pub(crate) fn $name(connection:&mut $connection,options:&InitializeOptions)->MigrationBootstrapResult<StatisticsSummaryInitialization> {
            let versions=diesel::sql_query("SELECT COUNT(*) AS value FROM __diesel_schema_migrations").get_result::<Value>(connection)?.value;
            let last=diesel::sql_query("SELECT version AS value FROM __diesel_schema_migrations ORDER BY version DESC LIMIT 1").get_result::<TextValue>(connection)?.value;
            if versions!=25 || last!=super::OPERATIONS_NOTIFICATIONS_VERSION {return Err("statistics summary candidate requires exact25-step registration".into());}
            let old_timeout=if $pg {Some(diesel::sql_query("SELECT current_setting('statement_timeout') AS value").get_result::<TextValue>(connection)?.value)} else {None};
            if $pg {connection.batch_execute("SET LOCAL statement_timeout='30s';")?;}
            let ddl=Instant::now();
            connection.batch_execute($sql)?;
            let ddl_elapsed_us=micros(ddl);
            let mut report=$initialize(connection,options)?;
            report.ddl_elapsed_us=ddl_elapsed_us;
            if let Some(timeout)=old_timeout {diesel::sql_query("SELECT set_config('statement_timeout',$1,true) AS value").bind::<Text,_>(timeout).get_result::<TextValue>(connection)?;}
            diesel::sql_query("INSERT INTO __diesel_schema_migrations(version) VALUES($1)").bind::<Text,_>(VERSION).execute(connection)?;
            Ok(report)
        }
    }
}
apply!(
    apply_sqlite,
    SqliteConnection,
    SQLITE_SQL,
    initialize_sqlite,
    false
);
apply!(
    apply_postgres,
    PgConnection,
    POSTGRES_SQL,
    initialize_postgres,
    true
);

#[derive(QueryableByName)]
struct ControlRow {
    #[diesel(sql_type=BigInt)]
    schema_epoch: i64,
    #[diesel(sql_type=Bool)]
    initialized: bool,
    #[diesel(sql_type=BigInt)]
    generation: i64,
    #[diesel(sql_type=BigInt)]
    rebuild_revision: i64,
}
#[derive(QueryableByName)]
struct ShardRow {
    #[diesel(sql_type=BigInt)]
    shard_id: i64,
    #[diesel(sql_type=BigInt)]
    pending_count: i64,
    #[diesel(sql_type=BigInt)]
    awaiting_usd_count: i64,
    #[diesel(sql_type=BigInt)]
    ingested_count: i64,
    #[diesel(sql_type=BigInt)]
    usd_mask_sum: i64,
    #[diesel(sql_type=BigInt)]
    mutation_revision: i64,
}
fn validate_rows(control: ControlRow, shards: Vec<ShardRow>) -> MigrationBootstrapResult {
    if control.schema_epoch != 3
        || !control.initialized
        || control.generation < 1
        || control.rebuild_revision < 0
        || shards.len() != 16
    {
        return Err(
            "statistics summary has invalid control or shard layout; startup refused".into(),
        );
    }
    let mut totals = [0i64; 4];
    for (id, row) in shards.into_iter().enumerate() {
        if row.shard_id != id as i64 || row.mutation_revision < 0 {
            return Err("statistics summary has invalid shard identity or revision".into());
        }
        for (total, value) in totals.iter_mut().zip([
            row.pending_count,
            row.awaiting_usd_count,
            row.ingested_count,
            row.usd_mask_sum,
        ]) {
            if value < 0 {
                return Err("statistics summary has negative counter".into());
            }
            *total = total
                .checked_add(value)
                .ok_or("statistics summary aggregate overflow")?;
        }
    }
    Ok(())
}
macro_rules! validate {
    ($name:ident,$connection:ty) => {
        pub(crate) fn $name(connection:&mut $connection)->MigrationBootstrapResult {
            let control=diesel::sql_query("SELECT schema_epoch,initialized,generation,rebuild_revision FROM statistics_projection_summary_control WHERE id=1").get_result::<ControlRow>(connection)?;
            let rebuild=diesel::sql_query("SELECT schema_epoch AS value FROM statistics_rebuild_state WHERE id=1").get_result::<Value>(connection)?.value;
            if rebuild!=control.schema_epoch {return Err("statistics summary and rebuild epoch differ; startup refused".into());}
            let shards=diesel::sql_query("SELECT shard_id,pending_count,awaiting_usd_count,ingested_count,usd_mask_sum,mutation_revision FROM statistics_projection_summary_shard ORDER BY shard_id").load::<ShardRow>(connection)?;
            validate_rows(control,shards)
        }
    }
}
validate!(validate_sqlite, SqliteConnection);
validate!(validate_postgres, PgConnection);

/// Explicit repair only. The caller owns a startup transaction, before
/// runtime writers are created. Normal startup never invokes this rescan.
macro_rules! repair {
    ($name:ident,$connection:ty,$state:ident,$validate:ident,$initialize:ident,$pg:literal) => {
        pub(crate) fn $name(connection:&mut $connection,options:&InitializeOptions)->MigrationBootstrapResult<StatisticsSummaryInitialization> {
            if !matches!(super::$state(connection)?,super::MigrationState::FactsOnly27 | super::MigrationState::Source29 | super::MigrationState::Current) {
                return Err("statistics summary repair requires exact26-step registration".into());
            }
            let old_timeout=if $pg {Some(diesel::sql_query("SELECT current_setting('statement_timeout') AS value").get_result::<TextValue>(connection)?.value)} else {None};
            if $pg {connection.batch_execute("SET LOCAL statement_timeout='30s';")?;}
            let lock=if $pg {"SELECT schema_epoch AS value FROM statistics_rebuild_state WHERE id=1 FOR UPDATE"} else {"SELECT schema_epoch AS value FROM statistics_rebuild_state WHERE id=1"};
            if diesel::sql_query(lock).get_result::<Value>(connection)?.value!=3 {
                return Err("statistics summary repair requires rebuild epoch3".into());
            }
            if $pg {
                for shard in 0..16i64 {
                    diesel::sql_query("SELECT mutation_revision AS value FROM statistics_projection_summary_shard WHERE shard_id=$1 FOR UPDATE").bind::<BigInt,_>(shard).get_result::<Value>(connection)?;
                }
            }
            // Unknown layouts, half initialization and impossible revisions
            // are rejected, not silently converted to an apparently READY state.
            $validate(connection)?;
            let control=diesel::sql_query("SELECT schema_epoch,initialized,generation,rebuild_revision FROM statistics_projection_summary_control WHERE id=1").get_result::<ControlRow>(connection)?;
            let next=control.generation.checked_add(1).ok_or("statistics summary repair generation overflow")?;
            if diesel::sql_query("UPDATE statistics_projection_summary_control SET initialized=$1,generation=$2 WHERE id=1 AND initialized=$3 AND generation=$4")
                .bind::<Bool,_>(false).bind::<BigInt,_>(next).bind::<Bool,_>(true).bind::<BigInt,_>(control.generation).execute(connection)?!=1 {
                return Err("statistics summary repair control changed".into());
            }
            // Exactly the migration's two-source, 500-row, checked algorithm.
            // Shard mutation and rebuild revisions are never reset.
            let report=$initialize(connection,options)?;
            $validate(connection)?;
            if let Some(timeout)=old_timeout {diesel::sql_query("SELECT set_config('statement_timeout',$1,true) AS value").bind::<Text,_>(timeout).get_result::<TextValue>(connection)?;}
            Ok(report)
        }
    }
}
repair!(
    repair_sqlite,
    SqliteConnection,
    sqlite_migration_state,
    validate_sqlite,
    initialize_sqlite,
    false
);
repair!(
    repair_postgres,
    PgConnection,
    postgres_migration_state,
    validate_postgres,
    initialize_postgres,
    true
);

#[cfg(test)]
mod tests;
