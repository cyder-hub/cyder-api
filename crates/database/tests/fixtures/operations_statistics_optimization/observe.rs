//! Counts actual key UPDATE triggers separately from client SQL. Probe cost
//! is included in the key_probe profile, separately from plain timing.
use super::{rows, scalar};
use cyder_database::{TestDatabase, runtime::DatabaseBackendKind};
use sha2::{Digest, Sha256};

pub async fn install_probe(database: &TestDatabase) {
    let sql = match database.backend() {
        DatabaseBackendKind::Sqlite => {
            let columns = rows(database, "SELECT name AS value FROM pragma_table_info('statistics_operations_key') ORDER BY cid");
            let changed = columns.iter().map(|column| format!("NEW.\"{column}\" IS NOT OLD.\"{column}\"")).collect::<Vec<_>>().join(" OR ");
            format!("CREATE TABLE optimization_write_probe(row_key TEXT PRIMARY KEY,total_updates BIGINT NOT NULL,no_op_updates BIGINT NOT NULL);CREATE TRIGGER optimization_key_update AFTER UPDATE ON statistics_operations_key BEGIN INSERT INTO optimization_write_probe(row_key,total_updates,no_op_updates) VALUES(NEW.row_key,1,CASE WHEN {changed} THEN 0 ELSE 1 END) ON CONFLICT(row_key) DO UPDATE SET total_updates=total_updates+1,no_op_updates=no_op_updates+excluded.no_op_updates; END;")
        }
        DatabaseBackendKind::Postgres => "CREATE TABLE optimization_write_probe(row_key TEXT PRIMARY KEY,total_updates BIGINT NOT NULL,no_op_updates BIGINT NOT NULL);CREATE FUNCTION optimization_key_update() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN INSERT INTO optimization_write_probe(row_key,total_updates,no_op_updates) VALUES(NEW.row_key,1,CASE WHEN OLD IS DISTINCT FROM NEW THEN 0 ELSE 1 END) ON CONFLICT(row_key) DO UPDATE SET total_updates=optimization_write_probe.total_updates+1,no_op_updates=optimization_write_probe.no_op_updates+excluded.no_op_updates; RETURN NEW; END $$;CREATE TRIGGER optimization_key_update AFTER UPDATE ON statistics_operations_key FOR EACH ROW EXECUTE FUNCTION optimization_key_update();".into(),
    };
    database.execute_batch(sql).await.unwrap();
}

pub fn key_updates(database: &TestDatabase) -> (i64, i64) {
    (
        scalar(
            database,
            "SELECT COALESCE(SUM(total_updates),0) AS value FROM optimization_write_probe",
        ),
        scalar(
            database,
            "SELECT COALESCE(SUM(no_op_updates),0) AS value FROM optimization_write_probe",
        ),
    )
}

pub fn summary_revisions(database: &TestDatabase) -> Option<(i64, i64)> {
    let present = scalar(
        database,
        if database.backend() == DatabaseBackendKind::Sqlite {
            "SELECT COUNT(*) AS value FROM sqlite_master WHERE type='table' AND name='statistics_projection_summary_control'"
        } else {
            "SELECT COUNT(*) AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_name='statistics_projection_summary_control'"
        },
    );
    (present == 1).then(|| (
        scalar(database, "SELECT COALESCE(SUM(mutation_revision),0) AS value FROM statistics_projection_summary_shard"),
        scalar(database, "SELECT rebuild_revision AS value FROM statistics_projection_summary_control"),
    ))
}

pub fn context(database: &TestDatabase) -> serde_json::Value {
    let migrations = scalar(
        database,
        "SELECT COUNT(*) AS value FROM __diesel_schema_migrations",
    );
    let backend = if database.backend() == DatabaseBackendKind::Sqlite {
        serde_json::json!({"version":rows(database,"SELECT sqlite_version() AS value")[0], "journal_mode": rows(database,"SELECT journal_mode AS value FROM pragma_journal_mode")[0]})
    } else {
        serde_json::json!({"version": rows(database,"SELECT version() AS value")[0],"synchronous_commit":rows(database,"SELECT setting AS value FROM pg_settings WHERE name='synchronous_commit'")[0], "fsync":rows(database,"SELECT setting AS value FROM pg_settings WHERE name='fsync'")[0], "full_page_writes":rows(database,"SELECT setting AS value FROM pg_settings WHERE name='full_page_writes'")[0]})
    };
    serde_json::json!({"migrations":migrations,"operation_deadline_ms":database.runtime().operation_deadline().as_millis(),"backend":backend})
}

/// Preserve every source/financial column while keeping at most 500 encoded
/// rows in memory. The probe and all derived statistics tables are excluded.
pub fn source_digest(database: &TestDatabase) -> String {
    digest(database, false, false).0
}
pub fn projection_digest(database: &TestDatabase) -> (String, usize) {
    digest(database, true, false)
}
pub fn existing_projection_digest(database: &TestDatabase) -> (String, usize) {
    digest(database, true, true)
}
fn digest(database: &TestDatabase, statistics: bool, exclude_summary: bool) -> (String, usize) {
    let sqlite = database.backend() == DatabaseBackendKind::Sqlite;
    let tables = rows(
        database,
        if sqlite {
            "SELECT name AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name<>'__diesel_schema_migrations' ORDER BY name"
        } else {
            "SELECT table_name AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_type='BASE TABLE' AND table_name<>'__diesel_schema_migrations' ORDER BY table_name"
        },
    );
    let mut digest = Sha256::new();
    let mut count = 0;
    for table in tables.into_iter().filter(|table| {
        table.starts_with("statistics_") == statistics
            && !table.starts_with("optimization_")
            && !(exclude_summary && table.starts_with("statistics_projection_summary_"))
    }) {
        assert!(
            table
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        );
        let columns = rows(
            database,
            &if sqlite {
                format!("SELECT name AS value FROM pragma_table_info('{table}') ORDER BY cid")
            } else {
                format!(
                    "SELECT column_name AS value FROM information_schema.columns WHERE table_schema=current_schema() AND table_name='{table}' ORDER BY ordinal_position"
                )
            },
        );
        digest.update(table.as_bytes());
        for column in &columns {
            digest.update(column.as_bytes());
            digest.update([0]);
        }
        let primary = rows(
            database,
            &if sqlite {
                format!(
                    "SELECT name AS value FROM pragma_table_info('{table}') WHERE pk>0 ORDER BY pk"
                )
            } else {
                format!(
                    "SELECT a.attname::text AS value FROM pg_index i CROSS JOIN LATERAL unnest(i.indkey) WITH ORDINALITY k(attnum,position) JOIN pg_attribute a ON a.attrelid=i.indrelid AND a.attnum=k.attnum WHERE i.indrelid='{table}'::regclass AND i.indisprimary ORDER BY k.position"
                )
            },
        );
        let ordered = if primary.is_empty() {
            &columns
        } else {
            &primary
        };
        let order = ordered
            .iter()
            .map(|c| format!("\"{c}\""))
            .collect::<Vec<_>>()
            .join(",");
        let expression = columns
            .iter()
            .map(|column| {
                let quoted = if sqlite {
                    format!("quote(\"{column}\")")
                } else {
                    format!("quote_nullable(\"{column}\"::text)")
                };
                format!("length({quoted}) || ':' || {quoted}")
            })
            .collect::<Vec<_>>()
            .join(" || ");
        for page in 0..1000 {
            let page_rows = rows(
                database,
                &format!(
                    "SELECT {expression} AS value FROM (SELECT * FROM {table} ORDER BY {order} LIMIT 500 OFFSET {}) checksum_page ORDER BY {order}",
                    page * 500
                ),
            );
            count += page_rows.len();
            for row in &page_rows {
                digest.update(row.as_bytes());
                digest.update([0]);
            }
            if page_rows.len() < 500 {
                break;
            }
            assert!(page < 999, "finite digest page bound exceeded");
        }
    }
    (format!("{:x}", digest.finalize()), count)
}
