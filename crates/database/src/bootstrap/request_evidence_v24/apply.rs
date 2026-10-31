use super::*;
use cyder_domain::request_evidence::v24::TerminalRecordV24;
use diesel::{
    OptionalExtension, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection,
    connection::SimpleConnection,
    sql_types::{BigInt, Text},
};

#[derive(QueryableByName)]
struct Number {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
pub(super) enum Connection<'a> {
    Sqlite(&'a mut SqliteConnection),
    Postgres(&'a mut PgConnection),
}
impl Connection<'_> {
    pub fn postgres(&self) -> bool {
        matches!(self, Self::Postgres(_))
    }
    pub fn execute(&mut self, sql: &str) -> Result {
        match self {
            Self::Sqlite(c) => c.batch_execute(sql),
            Self::Postgres(c) => c.batch_execute(sql),
        }
        .map_err(|_| db("migration SQL"))
    }
    pub fn number(&mut self, sql: &str) -> Result<i64> {
        let query = diesel::sql_query(sql);
        let row = match self {
            Self::Sqlite(c) => query.get_result::<Number>(*c),
            Self::Postgres(c) => query.get_result::<Number>(*c),
        }
        .map_err(|_| db("validation query"))?;
        Ok(row.value)
    }
    fn reference(&mut self, sql: &str, id: i64, record_id: i64, field: &'static str) -> Result {
        let query = diesel::sql_query(sql).bind::<BigInt, _>(id);
        let count = match self {
            Self::Sqlite(c) => query.get_result::<Number>(*c),
            Self::Postgres(c) => query.get_result::<Number>(*c),
        }
        .map_err(|_| db("historical reference query"))?
        .value;
        if count != 1 {
            return Err(error(MigrationCode::InvalidSource, Some(record_id), field));
        }
        Ok(())
    }
    pub fn validate_source(&mut self) -> Result {
        match self {
            Self::Sqlite(c) => super::super::database_refactor_phase3::sqlite::validate_target(c),
            Self::Postgres(c) => {
                super::super::database_refactor_phase3::postgres::validate_target(c)
            }
        }
        .map_err(|_| {
            error(
                MigrationCode::Catalog,
                None,
                "frozen Source30 catalog and values",
            )
        })
    }
    pub fn validate_target(&mut self) -> Result {
        match self {
            Self::Sqlite(c) => sqlite::validate_target(c),
            Self::Postgres(c) => postgres::validate_target(c),
        }
    }
    pub fn versions(&mut self) -> Result<Vec<String>> {
        match self {
            Self::Sqlite(c) => super::super::sqlite_registered_versions(c),
            Self::Postgres(c) => super::super::postgres_registered_versions(c),
        }
        .map_err(|_| db("registration"))
    }
    fn next(&mut self, sql: &str, after: i64) -> Result<Option<source::SourceRow>> {
        let query = diesel::sql_query(sql).bind::<BigInt, _>(after);
        match self {
            Self::Sqlite(c) => query.get_result::<source::SourceRow>(*c),
            Self::Postgres(c) => query.get_result::<source::SourceRow>(*c),
        }
        .optional()
        .map_err(|_| db("bounded source read"))
    }
    fn insert(&mut self, sql: &str, json: String) -> Result {
        let query = diesel::sql_query(sql).bind::<Text, _>(json);
        match self {
            Self::Sqlite(c) => query.execute(*c),
            Self::Postgres(c) => query.execute(*c),
        }
        .map_err(|_| db("converted data insert"))?;
        Ok(())
    }
    fn references(&mut self, terminal: &TerminalRecordV24) -> Result {
        let input = terminal.input();
        let id = input.record.record_id.get();
        let b = &input.data.billing_json;
        let w = input.data.primary_wallet_amount_picos.get();
        let expected = i64::from(w > 0);
        if self.number(&format!("SELECT count(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT' AND request_record_id={id}"))?!=expected
            || w>0 && self.number(&format!("SELECT count(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT' AND request_record_id={id} AND user_id={} AND amount_picos={}",input.record.user_id.get(),-w))?!=1 {
            return Err(error(MigrationCode::InvalidSource,Some(id),"posted wallet debit/ledger ownership"));
        }
        if let Some(profile) = b.billing_profile_version_id {
            let model = input.record.model_id.map(|i| i.get()).ok_or_else(|| {
                error(
                    MigrationCode::InvalidSource,
                    Some(id),
                    "profile without model",
                )
            })?;
            let cost =
                u32::from(input.data.accounting_flags.contains(
                    cyder_domain::request_evidence::v24::AccountingFlagsV24::COST_INCLUDED,
                ));
            let wallet = u32::from(input.data.accounting_flags.contains(
                cyder_domain::request_evidence::v24::AccountingFlagsV24::WALLET_REQUIRED,
            ));
            self.reference(&format!("SELECT count(*) AS value FROM model_billing_profile_version WHERE id=$1 AND model_id={model} AND CASE WHEN accounting_mode IN ('COST_ONLY','WALLET_AND_COST') THEN 1 ELSE 0 END={cost} AND CASE WHEN accounting_mode IN ('WALLET_ONLY','WALLET_AND_COST') THEN 1 ELSE 0 END={wallet}"),profile.get(),id,"billing profile frozen owner/mode")?;
        }
        if let Some(card) = b.rate_card_version_id {
            self.reference(
                "SELECT count(*) AS value FROM rate_card_version WHERE id=$1",
                card.get(),
                id,
                "rate card version",
            )?;
            if let Some(profile) = b.billing_profile_version_id {
                self.reference(&format!("SELECT count(*) AS value FROM rate_card_version c JOIN model_billing_profile_version p ON p.id={} AND p.rate_card_id=c.rate_card_id WHERE c.id=$1",profile.get()),card.get(),id,"frozen rate card binding")?;
            }
        }
        if let Some(schedule) = &b.schedule {
            self.reference(
                "SELECT count(*) AS value FROM pricing_schedule_version WHERE id=$1",
                schedule.schedule_version_id.get(),
                id,
                "schedule version",
            )?;
            if let Some(card) = b.rate_card_version_id {
                self.reference(&format!("SELECT count(*) AS value FROM pricing_schedule_version s JOIN rate_card_version c ON c.id={} AND c.schedule_id=s.schedule_id WHERE s.id=$1",card.get()),schedule.schedule_version_id.get(),id,"frozen schedule binding")?;
            }
        }
        if let Some(adjustment) = b.pricing_adjustment_id {
            let model = input.record.model_id.map(|i| i.get()).ok_or_else(|| {
                error(
                    MigrationCode::InvalidSource,
                    Some(id),
                    "adjustment without model",
                )
            })?;
            let factor = b.adjustment_factor_ppm.ok_or_else(|| {
                error(MigrationCode::InvalidSource, Some(id), "adjustment factor")
            })?;
            self.reference(&format!("SELECT count(*) AS value FROM pricing_adjustment WHERE id=$1 AND model_id={model} AND factor_ppm={factor}"),adjustment.get(),id,"pricing adjustment owner/factor")?;
        }
        for reference in &b.fx {
            self.reference(
                "SELECT count(*) AS value FROM fx_rate_fact WHERE id=$1",
                reference.fx_rate_fact_id.get(),
                id,
                "FX fact",
            )?;
        }
        if let Some(patch) = &input.data.detail_json.patch {
            for version in &patch.version_ids {
                self.reference(
                    "SELECT count(*) AS value FROM request_patch_variant_version WHERE id=$1",
                    version.get(),
                    id,
                    "patch version",
                )?;
            }
        }
        Ok(())
    }
}

pub(super) fn apply(conn: &mut Connection<'_>, fault: FailurePoint) -> Result<MigrationReport> {
    if !source_or_target(&conn.versions()?)? {
        conn.validate_target()?;
        return Ok(MigrationReport {
            applied: false,
            converted_requests: 0,
        });
    }
    conn.validate_source()?;
    if conn.number(
        "SELECT count(*) AS value FROM (SELECT 1 FROM request_record_tool LIMIT 1) AS source_tools",
    )? != 0
    {
        return Err(error(
            MigrationCode::SourceBoundary,
            None,
            "requires empty Source30 request_record_tool",
        ));
    }
    let manifest = manifest()?;
    for (table, columns) in &manifest {
        if matches!(
            table.as_str(),
            "request_record_data" | "request_record_tool"
        ) {
            continue;
        }
        let on_commit = if conn.postgres() {
            " ON COMMIT DROP"
        } else {
            ""
        };
        conn.execute(&format!(
            "CREATE TEMP TABLE v24_keep_{table}{on_commit} AS SELECT {} FROM \"{table}\"",
            fields(columns)
        ))?;
    }
    fault.check(FailurePoint::AfterSnapshot)?;
    let sql = if conn.postgres() {
        include_str!(
            "../../../migrations/postgres_r102/2026-10-30-120000_request_evidence_v24/up.sql"
        )
    } else {
        include_str!(
            "../../../migrations/sqlite_r102/2026-10-30-120000_request_evidence_v24/up.sql"
        )
    };
    let (create, remaining) = sql
        .split_once("-- V24_COPY_CONVERTED")
        .ok_or_else(|| db("SQL sections"))?;
    let (_, remaining) = remaining
        .split_once("-- V24_REPLACE_TABLES")
        .ok_or_else(|| db("SQL sections"))?;
    let (replace, restore) = remaining
        .split_once("-- V24_RESTORE_CONSTRAINTS")
        .ok_or_else(|| db("SQL sections"))?;
    conn.execute(create)?;
    let select = source::select_sql(conn.postgres())?;
    let columns = &manifest["request_record_data"];
    let insert = if conn.postgres() {
        "INSERT INTO v24_new_request_record_data SELECT * FROM json_populate_record(NULL::v24_new_request_record_data,$1::json)".into()
    } else {
        format!(
            "INSERT INTO v24_new_request_record_data({}) SELECT {}",
            fields(columns),
            columns
                .iter()
                .map(|c| format!("json_extract($1,'$.{c}')"))
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    let mut after = 0;
    let mut count = 0u64;
    while let Some(row) = conn.next(&select, after)? {
        after = row.source_record_id;
        let terminal = convert::convert(row)?;
        conn.references(&terminal)?;
        let json = serde_json::to_string(&terminal.input().data).map_err(|_| {
            error(
                MigrationCode::InvalidSource,
                Some(after),
                "converted encoding",
            )
        })?;
        conn.insert(&insert, json)?;
        count = count
            .checked_add(1)
            .ok_or_else(|| db("converted count overflow"))?;
    }
    if conn.number("SELECT count(*) AS value FROM v24_new_request_record_data")?
        != conn.number("SELECT count(*) AS value FROM request_record")?
    {
        return Err(error(
            MigrationCode::Preservation,
            None,
            "every root requires exactly one converted data row",
        ));
    }
    fault.check(FailurePoint::AfterCopy)?;
    conn.execute(replace)?;
    fault.check(FailurePoint::AfterReplace)?;
    conn.execute(restore)?;
    for (table, columns) in &manifest {
        if matches!(
            table.as_str(),
            "request_record_data" | "request_record_tool"
        ) {
            continue;
        }
        let fields = fields(columns);
        let expected = format!("v24_keep_{table}");
        let same_count = conn.number(&format!("SELECT count(*) AS value FROM \"{table}\""))?
            == conn.number(&format!("SELECT count(*) AS value FROM {expected}"))?;
        for (from, to) in [(&expected, table), (table, &expected)] {
            if !same_count || conn.number(&format!("SELECT count(*) AS value FROM (SELECT {fields} FROM \"{from}\" EXCEPT SELECT {fields} FROM \"{to}\") AS v24_difference"))?!=0 {
                return Err(error(MigrationCode::Preservation,None,"unchanged table facts and body bytes"));
            }
        }
        conn.execute(&format!("DROP TABLE {expected}"))?;
    }
    conn.validate_target()?;
    fault.check(FailurePoint::BeforeRegistration)?;
    conn.execute(&format!(
        "INSERT INTO __diesel_schema_migrations(version) VALUES('{VERSION}')"
    ))?;
    Ok(MigrationReport {
        applied: true,
        converted_requests: count,
    })
}
