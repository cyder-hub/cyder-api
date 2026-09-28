//! Explicit retained columns, independent of repository projections. Nullable
//! amounts remain distinct from zero and binary evidence uses identical hex on
//! both engines. Generated ledger IDs are checked separately within each DB.

use cyder_database::{TestDatabase, runtime::DatabaseBackendKind};
use diesel::{
    Connection, PgConnection, QueryableByName, RunQueryDsl, SqliteConnection, sql_types::Text,
};
use serde_json::{Value, json};

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type = Text)]
    value: String,
}

pub fn rows(database: &TestDatabase, sql: &str) -> Vec<String> {
    let rows = match database.backend() {
        DatabaseBackendKind::Sqlite => diesel::sql_query(sql)
            .load::<Row>(&mut SqliteConnection::establish(database.database_url()).unwrap())
            .unwrap(),
        DatabaseBackendKind::Postgres => diesel::sql_query(sql)
            .load::<Row>(&mut PgConnection::establish(database.database_url()).unwrap())
            .unwrap(),
    };
    rows.into_iter().map(|row| row.value).collect()
}

pub fn finance(database: &TestDatabase) -> Value {
    let hex = |column: &str| match database.backend() {
        DatabaseBackendKind::Sqlite => format!("lower(hex({column}))"),
        DatabaseBackendKind::Postgres => format!("encode({column},'hex')"),
    };
    let mut value = json!({});
    let queries = [
        ("requests", format!("SELECT record_id || ':' || evidence_schema_version || ':' || status || ':' || received_at || ':' || persisted_at || ':' || {} || ':' || {} AS value FROM request_record ORDER BY record_id",hex("evidence_content_sha256"),hex("canonical_request_sha256"))),
        ("cost_facts", format!("SELECT request_record_id || ':' || schema_version || ':' || status || ':' || pricing_at || ':' || {} || ':' || {} AS value FROM cost_fact ORDER BY request_record_id",hex("input_fingerprint"),hex("canonical_sha256"))),
        ("components", "SELECT request_record_id || ':' || component_ordinal || ':' || status || ':' || billing_mode || ':' || COALESCE(currency_code,'~') || ':' || COALESCE(CAST(known_subtotal_picos AS TEXT),'~') || ':' || COALESCE(CAST(adjusted_subtotal_picos AS TEXT),'~') || ':' || COALESCE(CAST(rate_card_id AS TEXT),'~') || ':' || COALESCE(CAST(rate_card_version_id AS TEXT),'~') || ':' || COALESCE(price_profile,'~') AS value FROM cost_component ORDER BY request_record_id,component_ordinal".into()),
        ("lines", "SELECT request_record_id || ':' || component_ordinal || ':' || line_ordinal || ':' || selector_kind || ':' || quantity || ':' || pricing_quantity || ':' || unit_amount_picos || ':' || amount_picos AS value FROM cost_line ORDER BY request_record_id,component_ordinal,line_ordinal".into()),
        ("settlements", "SELECT request_record_id || ':' || schema_version || ':' || credit_account_id || ':' || status || ':' || account_currency_code || ':' || COALESCE(CAST(converted_amount_picos AS TEXT),'~') || ':' || CASE WHEN unknown_exposure_added THEN '1' ELSE '0' END AS value FROM credit_settlement ORDER BY request_record_id".into()),
        ("settlement_components", "SELECT request_record_id || ':' || component_ordinal || ':' || COALESCE(source_currency_code,'~') || ':' || COALESCE(CAST(source_amount_picos AS TEXT),'~') || ':' || COALESCE(fx_kind,'~') || ':' || COALESCE(CAST(fx_rate_fact_id AS TEXT),'~') || ':' || COALESCE(CAST(fx_numerator AS TEXT),'~') || ':' || COALESCE(CAST(fx_denominator AS TEXT),'~') || ':' || account_currency_code || ':' || COALESCE(CAST(converted_amount_picos AS TEXT),'~') || ':' || COALESCE(issue_code,'~') AS value FROM credit_settlement_component ORDER BY request_record_id,component_ordinal".into()),
        ("ledger", "SELECT COALESCE(CAST(request_record_id AS TEXT),'~') || ':' || credit_account_id || ':' || kind || ':' || amount_picos AS value FROM credit_transaction ORDER BY COALESCE(request_record_id,-1),id".into()),
        ("accounts", "SELECT a.id || ':' || a.currency_code || ':' || a.status || ':' || b.revision || ':' || b.available_amount_picos || ':' || b.consumed_amount_picos || ':' || b.unknown_exposure_count AS value FROM credit_account a JOIN credit_balance_projection b ON b.credit_account_id=a.id ORDER BY a.id".into()),
        ("fx", "SELECT id || ':' || observation_id || ':' || base_currency || ':' || quote_currency || ':' || rate_numerator || ':' || rate_denominator || ':' || effective_at AS value FROM fx_rate_fact ORDER BY id".into()),
        ("rate_versions", format!("SELECT id || ':' || rate_card_id || ':' || version_no || ':' || pricing_schema_version || ':' || {} AS value FROM rate_card_version ORDER BY id",hex("canonical_sha256"))),
        ("schedule_versions", format!("SELECT id || ':' || schedule_id || ':' || version_no || ':' || effective_from || ':' || timezone || ':' || {} AS value FROM pricing_schedule_version ORDER BY id",hex("canonical_sha256"))),
        ("schedule_refs", format!("SELECT request_record_id || ':' || component_ordinal || ':' || rate_card_id || ':' || rate_card_version_id || ':' || schedule_id || ':' || schedule_version_id || ':' || {} || ':' || CASE WHEN matched THEN '1' ELSE '0' END AS value FROM cost_component_schedule_ref ORDER BY request_record_id,component_ordinal",hex("schedule_sha256"))),
        ("retained_profiles", "SELECT id || ':' || profile_id || ':' || billing_mode || ':' || COALESCE(CAST(rate_card_id AS TEXT),'~') AS value FROM model_billing_profile_version WHERE id IN (31,33,41,43) ORDER BY id".into()),
        ("deleted_models", "SELECT id || ':' || current_public_name || ':' || deleted_at AS value FROM model WHERE deleted_at IS NOT NULL ORDER BY id".into()),
        ("totals", "SELECT 'requests:' || COUNT(*) AS value FROM request_record UNION ALL SELECT 'amount:' || currency_code || ':' || SUM(adjusted_subtotal_picos) AS value FROM cost_component WHERE currency_code IS NOT NULL GROUP BY currency_code ORDER BY value".into()),
    ];
    for (name, sql) in queries {
        value[name] = json!(rows(database, &sql));
    }
    value
}

pub fn ledger_ids(database: &TestDatabase) -> Vec<String> {
    rows(
        database,
        "SELECT request_record_id || ':' || id AS value FROM credit_transaction ORDER BY request_record_id",
    )
}
