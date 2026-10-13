//! Final facts-only startup catalog validation; never reads source facts or summaries.
use super::{MigrationBootstrapResult, PgConnection, SqliteConnection};
use diesel::{
    QueryableByName, RunQueryDsl,
    sql_types::{BigInt, Bool, Text},
};
pub(crate) const VERSION: &str = "20261012090000";
const TABLES: &[(&str, i64)] = &[
    ("api_key", 9),
    ("api_key_credential", 11),
    ("api_key_version", 13),
    ("api_key_version_acl_rule", 9),
    ("cost_component", 13),
    ("cost_component_schedule_ref", 8),
    ("cost_fact", 7),
    ("cost_issue", 5),
    ("cost_line", 16),
    ("cost_usd_component", 10),
    ("cost_usd_fact", 9),
    ("credit_account", 8),
    ("credit_adjustment_receipt", 9),
    ("credit_balance_projection", 6),
    ("credit_replenishment_cycle", 11),
    ("credit_replenishment_plan", 7),
    ("credit_replenishment_plan_version", 11),
    ("credit_settlement", 10),
    ("credit_settlement_component", 11),
    ("credit_transaction", 8),
    ("diagnostic_settings", 4),
    ("fx_rate_fact", 11),
    ("fx_rate_observation", 10),
    ("fx_rate_source_state", 7),
    ("logical_model", 8),
    ("logical_model_version", 8),
    ("logical_model_version_capability", 2),
    ("model", 8),
    ("model_billing_profile", 7),
    ("model_billing_profile_version", 7),
    ("model_version", 10),
    ("model_version_capability", 2),
    ("operation_audit", 17),
    ("operation_audit_stage", 7),
    ("operations_event", 11),
    ("operations_event_stage", 4),
    ("operations_notification_admission", 9),
    ("operations_notification_attempt", 7),
    ("operations_notification_gate", 5),
    ("operations_notification_outbox", 11),
    ("operations_notification_settings", 5),
    ("pricing_adjustment", 9),
    ("pricing_schedule", 9),
    ("pricing_schedule_exclude_date", 2),
    ("pricing_schedule_include_date", 3),
    ("pricing_schedule_interval", 4),
    ("pricing_schedule_rule", 4),
    ("pricing_schedule_version", 9),
    ("provider", 9),
    ("provider_credential", 15),
    ("provider_version", 10),
    ("rate_card", 11),
    ("rate_card_schedule_ref", 3),
    ("rate_card_version", 9),
    ("rate_image_spec_price", 10),
    ("rate_price_band", 4),
    ("rate_price_item", 16),
    ("rate_price_profile", 9),
    ("rate_schedule_window", 6),
    ("request_artifact", 10),
    ("request_channel_api_snapshot", 19),
    ("request_diagnostic", 5),
    ("request_diagnostic_context", 21),
    ("request_execution_component", 14),
    ("request_image_result", 10),
    ("request_image_spec", 13),
    ("request_patch_variant", 10),
    ("request_patch_variant_version", 10),
    ("request_record", 28),
    ("request_record_detail", 19),
    ("request_sensitive_content_summary", 4),
    ("request_transform_issue_projection", 8),
    ("request_transform_segment_projection", 3),
    ("request_usage_fact", 9),
    ("request_usage_quantity", 14),
    ("user_auth_session", 13),
    ("user_group", 9),
    ("user_group_member", 3),
    ("user_group_model_rule", 7),
    ("user_key_policy", 4),
    ("user_model_access_policy", 4),
    ("user_sensitive_content_policy", 9),
    ("user_totp", 8),
    ("user_totp_recovery_code", 4),
    ("users", 15),
];

const REMOVED: &[&str] = &[
    "metric_ingested_request_record",
    "metric_request_rollup_minute",
    "metric_usage_rollup_minute",
    "metric_http_status_rollup_minute",
    "cost_analysis_request_projection",
    "cost_analysis_component_projection",
    "cost_analysis_projection_state",
    "statistics_request_minute",
    "statistics_request_day",
    "statistics_usage_minute",
    "statistics_usage_day",
    "statistics_money_minute",
    "statistics_money_day",
    "statistics_self_minute",
    "statistics_self_day",
    "statistics_lifetime",
    "statistics_ingest_state",
    "statistics_rebuild_state",
    "statistics_operations_key",
    "statistics_operations_request",
    "statistics_operations_usage",
    "statistics_operations_quantity",
    "statistics_operations_quality",
    "statistics_operations_histogram",
    "statistics_operations_money",
    "statistics_operations_money_state",
    "statistics_projection_summary_control",
    "statistics_projection_summary_shard",
    "cost_usd_backfill_run",
];

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn is_retired_table(name: &str) -> bool {
    REMOVED.contains(&name)
}

#[derive(QueryableByName)]
struct TableRow {
    #[diesel(sql_type = Text)]
    name: String,
    #[diesel(sql_type = BigInt)]
    columns: i64,
}
#[derive(Debug, PartialEq, Eq, QueryableByName)]
struct IndexRow {
    #[diesel(sql_type = Text)]
    column_name: String,
    #[diesel(sql_type = BigInt)]
    position: i64,
    #[diesel(sql_type = Bool)]
    is_desc: bool,
    #[diesel(sql_type = Bool)]
    is_unique: bool,
    #[diesel(sql_type = Bool)]
    is_partial: bool,
}
const INDEXES: &[(&str, &str, &[(&str, bool)])] = &[
    (
        "idx_credit_transaction_account_time",
        "credit_transaction",
        &[
            ("credit_account_id", false),
            ("created_at", false),
            ("id", false),
        ],
    ),
    (
        "idx_fx_fact_pair_time",
        "fx_rate_fact",
        &[
            ("base_currency", false),
            ("quote_currency", false),
            ("effective_at", true),
            ("id", true),
        ],
    ),
    (
        "idx_fx_fact_effective_time",
        "fx_rate_fact",
        &[("effective_at", true), ("id", true)],
    ),
];
fn validate_tables(rows: Vec<TableRow>) -> MigrationBootstrapResult {
    let actual = rows
        .into_iter()
        .map(|r| (r.name, r.columns))
        .collect::<std::collections::BTreeMap<_, _>>();
    let expected = TABLES
        .iter()
        .map(|(n, c)| ((*n).to_owned(), *c))
        .collect::<std::collections::BTreeMap<_, _>>();
    if expected
        .iter()
        .any(|(name, columns)| actual.get(name) != Some(columns))
        || REMOVED.iter().any(|name| actual.contains_key(*name))
    {
        return Err(std::io::Error::other("Facts-only catalog must retain all 85 approved tables with their original column counts (maximum 28) and contain no retired table").into());
    }
    Ok(())
}
fn validate_index(
    name: &str,
    rows: Vec<IndexRow>,
    expected: &[(&str, bool)],
) -> MigrationBootstrapResult {
    let wanted = expected
        .iter()
        .enumerate()
        .map(|(i, (column, desc))| IndexRow {
            column_name: (*column).to_owned(),
            position: i as i64 + 1,
            is_desc: *desc,
            is_unique: false,
            is_partial: false,
        })
        .collect::<Vec<_>>();
    if rows != wanted {
        return Err(std::io::Error::other(format!(
            "Facts-only index {name} has a missing or different definition"
        ))
        .into());
    }
    Ok(())
}
pub(crate) fn validate_sqlite(connection: &mut SqliteConnection) -> MigrationBootstrapResult {
    validate_tables(diesel::sql_query("SELECT m.name,COUNT(p.name) AS columns FROM sqlite_master m JOIN pragma_table_info(m.name) p WHERE m.type='table' AND m.name NOT LIKE 'sqlite_%' AND m.name!='__diesel_schema_migrations' GROUP BY m.name ORDER BY m.name").load::<TableRow>(connection)?)?;
    for &(name, table, expected) in INDEXES {
        let rows=diesel::sql_query(r#"SELECT x.name AS column_name,x.seqno+1 AS position,x.desc AS is_desc,i."unique" AS is_unique,i.partial AS is_partial FROM pragma_index_list($1) i JOIN pragma_index_xinfo(i.name) x WHERE i.name=$2 AND x.key=1 ORDER BY x.seqno"#)
   .bind::<Text,_>(table).bind::<Text,_>(name).load::<IndexRow>(connection)?;
        validate_index(name, rows, expected)?;
    }
    Ok(())
}
pub(crate) fn validate_postgres(connection: &mut PgConnection) -> MigrationBootstrapResult {
    validate_tables(diesel::sql_query("SELECT c.relname AS name,COUNT(a.attname)::bigint AS columns FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace JOIN pg_attribute a ON a.attrelid=c.oid AND a.attnum>0 AND NOT a.attisdropped WHERE n.nspname=current_schema() AND c.relkind IN ('r','p') AND c.relname!='__diesel_schema_migrations' GROUP BY c.relname ORDER BY c.relname").load::<TableRow>(connection)?)?;
    for &(name, table, expected) in INDEXES {
        let rows=diesel::sql_query("SELECT a.attname AS column_name,k.ordinality::bigint AS position,(i.indoption[k.ordinality::int-1]&1)!=0 AS is_desc,i.indisunique AS is_unique,i.indpred IS NOT NULL AS is_partial FROM pg_index i JOIN pg_class idx ON idx.oid=i.indexrelid JOIN pg_class t ON t.oid=i.indrelid JOIN pg_namespace n ON n.oid=t.relnamespace CROSS JOIN LATERAL unnest(i.indkey) WITH ORDINALITY k(attnum,ordinality) JOIN pg_attribute a ON a.attrelid=t.oid AND a.attnum=k.attnum WHERE n.nspname=current_schema() AND t.relname=$1 AND idx.relname=$2 ORDER BY k.ordinality")
   .bind::<Text,_>(table).bind::<Text,_>(name).load::<IndexRow>(connection)?;
        validate_index(name, rows, expected)?;
    }
    #[derive(QueryableByName)]
    struct Count {
        #[diesel(sql_type=BigInt)]
        value: i64,
    }
    let retired=diesel::sql_query("SELECT COUNT(*)::bigint AS value FROM pg_proc p JOIN pg_namespace n ON n.oid=p.pronamespace WHERE n.nspname=current_schema() AND p.proname IN ('trg_statistics_summary_marker_insert_fn','trg_statistics_summary_marker_update_fn','trg_statistics_summary_marker_delete_fn','trg_statistics_summary_money_insert_fn','trg_statistics_summary_money_update_fn','trg_statistics_summary_money_delete_fn','trg_statistics_summary_rebuild_insert_fn','trg_statistics_summary_rebuild_update_fn','trg_statistics_summary_rebuild_delete_fn')").get_result::<Count>(connection)?.value;
    if retired != 0 {
        return Err(std::io::Error::other(
            "Retired statistics-summary functions remain in current schema",
        )
        .into());
    }
    Ok(())
}
