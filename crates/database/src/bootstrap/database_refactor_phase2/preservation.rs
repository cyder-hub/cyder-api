use super::{schema_contract::*, *};

pub(crate) fn snapshot_unchanged(source: &mut SourceConnection<'_>) -> Result {
    for &(table, columns) in TARGET_COLUMNS {
        if RESET_TABLES.contains(&table)
            || ADDED_TABLES.contains(&table)
            || TRANSFORMED_TABLES.contains(&table)
        {
            continue;
        }
        source.execute(
            table,
            &format!(
                "CREATE TEMP TABLE phase2_keep_{table} AS SELECT {} FROM \"{table}\"",
                fields(columns)
            ),
        )?;
    }
    Ok(())
}
pub(crate) fn stage_sessions_and_settings(
    source: &mut SourceConnection<'_>,
    now: i64,
    summary: &mut PreparationSummary,
) -> Result {
    source.execute("system_setting","CREATE TEMP TABLE phase2_keep_system_setting AS SELECT setting_key,value_json,schema_version,revision,updated_at FROM system_setting")?;
    summary.sessions_to_revoke = source.count(
        "user_auth_session",
        "SELECT COUNT(*) AS value FROM user_auth_session WHERE revoked_at IS NULL",
    )?;
    source.execute("user_auth_session",&format!("CREATE TEMP TABLE phase2_keep_user_auth_session AS SELECT id,user_id,current_refresh_jti,refresh_generation,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,CASE WHEN revoked_at IS NULL THEN CASE WHEN created_at>{now} THEN created_at ELSE {now} END ELSE revoked_at END AS revoked_at,CASE WHEN revoked_at IS NULL THEN '{SESSION_REVOCATION_REASON}' ELSE revoked_reason END AS revoked_reason FROM user_auth_session"))
}
pub(crate) fn verify_projection(
    source: &mut SourceConnection<'_>,
    table: &'static str,
    columns: &[&str],
) -> Result {
    let fields = fields(columns);
    let expected = format!("phase2_keep_{table}");
    let count = source.count(table, &format!("SELECT COUNT(*) AS value FROM \"{table}\""))?;
    let expected_count =
        source.count(table, &format!("SELECT COUNT(*) AS value FROM {expected}"))?;
    let missing=source.count(table,&format!("SELECT COUNT(*) AS value FROM (SELECT {fields} FROM {expected} EXCEPT SELECT {fields} FROM \"{table}\") phase2_missing"))?;
    let extra=source.count(table,&format!("SELECT COUNT(*) AS value FROM (SELECT {fields} FROM \"{table}\" EXCEPT SELECT {fields} FROM {expected}) phase2_extra"))?;
    if count != expected_count || missing != 0 || extra != 0 {
        return Err(PreparationError::new(
            PreparationCode::Preservation,
            table,
            None,
            "exact retained projection",
        ));
    }
    Ok(())
}
pub(crate) fn verify_unchanged(source: &mut SourceConnection<'_>) -> Result {
    for &(table, columns) in TARGET_COLUMNS {
        if RESET_TABLES.contains(&table)
            || ADDED_TABLES.contains(&table)
            || TRANSFORMED_TABLES.contains(&table)
        {
            continue;
        }
        verify_projection(source, table, columns)?;
    }
    Ok(())
}
pub(crate) fn verify_target(source: &mut SourceConnection<'_>) -> Result {
    for &(table, columns) in TARGET_COLUMNS {
        if RESET_TABLES.contains(&table) || ADDED_TABLES.contains(&table) {
            if source.count(table, &format!("SELECT COUNT(*) AS value FROM \"{table}\""))? != 0 {
                return Err(PreparationError::new(
                    PreparationCode::Preservation,
                    table,
                    None,
                    "cleared table not empty",
                ));
            }
        } else {
            verify_projection(source, table, columns)?;
        }
    }
    Ok(())
}
pub(crate) fn discard(source: &mut SourceConnection<'_>) -> Result {
    for &(table, _) in TARGET_COLUMNS {
        if !RESET_TABLES.contains(&table) && !ADDED_TABLES.contains(&table) {
            source.execute(table, &format!("DROP TABLE phase2_keep_{table}"))?;
        }
    }
    source.execute("credit_account", "DROP TABLE phase2_closed_wallet")
}
