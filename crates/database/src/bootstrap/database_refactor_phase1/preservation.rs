//! Exact retained projections are compared in SQL, including opaque Secret bytes.
use super::{
    super::MigrationBootstrapResult, prepare::RESET_TABLES, schema_contract::TARGET_COLUMNS,
    source::SourceConnection,
};

pub(crate) fn verify_target(source: &mut SourceConnection<'_>) -> MigrationBootstrapResult {
    for &(table, columns) in TARGET_COLUMNS {
        if RESET_TABLES.contains(&table) {
            if source.count(&format!("SELECT COUNT(*) AS value FROM {table}"))? != 0 {
                return Err(std::io::Error::other(format!(
                    "phase1 reset table {table} is not empty"
                ))
                .into());
            }
            continue;
        }
        let fields = columns
            .iter()
            .map(|c| format!("\"{c}\""))
            .collect::<Vec<_>>()
            .join(",");
        let expected = format!("phase1_keep_{table}");
        let actual_count = source.count(&format!("SELECT COUNT(*) AS value FROM {table}"))?;
        let expected_count = source.count(&format!("SELECT COUNT(*) AS value FROM {expected}"))?;
        let missing=source.count(&format!("SELECT COUNT(*) AS value FROM (SELECT {fields} FROM {expected} EXCEPT SELECT {fields} FROM {table}) phase1_missing"))?;
        let extra=source.count(&format!("SELECT COUNT(*) AS value FROM (SELECT {fields} FROM {table} EXCEPT SELECT {fields} FROM {expected}) phase1_extra"))?;
        if actual_count != expected_count || missing != 0 || extra != 0 {
            return Err(std::io::Error::other(format!(
                "phase1 retained projection mismatch in {table}"
            ))
            .into());
        }
    }
    Ok(())
}

pub(crate) fn temporary_tables() -> Vec<String> {
    let mut tables = TARGET_COLUMNS
        .iter()
        .filter(|(t, _)| !RESET_TABLES.contains(t))
        .map(|(t, _)| format!("phase1_keep_{t}"))
        .collect::<Vec<_>>();
    tables.extend(
        [
            "phase1_mask",
            "phase1_session_time",
            "phase1_totp_time",
            "phase1_schedule_name",
            "phase1_schedule_version",
            "phase1_rate_version",
            "phase1_rate_version_report",
            "phase1_rate_card_report",
            "phase1_generated_profile_id",
        ]
        .into_iter()
        .map(str::to_owned),
    );
    tables
}
pub(crate) fn discard_staging(source: &mut SourceConnection<'_>) -> MigrationBootstrapResult {
    for table in temporary_tables() {
        source.execute(&format!("DROP TABLE {table};"))?;
    }
    Ok(())
}
