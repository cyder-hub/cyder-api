use cyder_database::test_support::{phase2_preparation as prep, source28};
use diesel::{
    Connection, QueryableByName, RunQueryDsl, SqliteConnection, connection::SimpleConnection,
    sql_types::Text,
};
use serde_json::Value;
const AT: i64 = 1_900_000_000_000;
#[derive(QueryableByName)]
struct JsonRow {
    #[diesel(sql_type=Text)]
    value: String,
}
pub(super) fn rows(c: &mut SqliteConnection, sql: &str) -> Vec<Value> {
    diesel::sql_query(sql)
        .load::<JsonRow>(c)
        .unwrap()
        .into_iter()
        .map(|r| serde_json::from_str(&r.value).unwrap())
        .collect()
}
fn prepare(
    c: &mut SqliteConnection,
    at: i64,
) -> Result<prep::PreparationSummary, prep::PreparationError> {
    c.immediate_transaction(|c| prep::prepare_sqlite(c, at))
}

#[tokio::test]
async fn preparation_nonempty_source28_preserves_opaque_rows_and_stages_exact_resets() {
    let db = valid_source28("phase2-preparation-nonempty.sqlite").await;
    let before = source28::fingerprints(&db);
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    c.batch_execute("PRAGMA foreign_keys=ON").unwrap();
    let report = prepare(&mut c, AT).unwrap();
    assert_eq!(report.reset_wallets, 4);
    assert_eq!(report.closed_wallets, 1);
    assert_eq!(report.reset_plans, 3);
    assert_eq!(report.removed_plan_versions, 2);
    assert_eq!(report.retained_cards, 2);
    assert_eq!(report.retained_price_versions, 2);
    assert_eq!(report.retained_calendar_versions, 1);
    assert_eq!(report.retained_fx_fact_id, None);
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(p.current_version_id,v.accounting_mode,v.rate_card_id) AS value FROM phase2_keep_model_billing_profile p JOIN phase2_keep_model_billing_profile_version v ON v.id=p.current_version_id WHERE p.id=42"
        ),
        vec![serde_json::json!([22601, "WALLET_AND_COST", 22100])]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(current_version_id,revision,enabled,last_processed_cycle_key,next_scheduled_at) AS value FROM phase2_keep_credit_replenishment_plan ORDER BY current_version_id"
        ),
        vec![
            serde_json::json!([703, 2, 0, null, null]),
            serde_json::json!([713, 3, 0, null, null]),
            serde_json::json!([721, 1, 0, null, null])
        ]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(available_amount_picos,consumed_amount_picos,unknown_exposure_count,revision,updated_at) AS value FROM phase2_keep_credit_account ORDER BY user_id"
        )[0],
        serde_json::json!([0, 0, 0, 9, AT])
    );
    prep::verify_unchanged_sqlite(&mut c).unwrap();
    assert_eq!(source28::fingerprints(&db), before);
    source28::assert_boundary(&db);
    prep::discard_sqlite(&mut c).unwrap();
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(COUNT(*)) AS value FROM sqlite_temp_master WHERE name LIKE 'phase2_%'"
        ),
        vec![serde_json::json!([0])]
    );
    db.runtime().close_and_drain().await;
}

#[derive(QueryableByName)]
struct Trigger {
    #[diesel(sql_type=Text)]
    name: String,
    #[diesel(sql_type=Text)]
    sql: String,
}
/// Corrupt only an owned synthetic fixture, restoring its exact trigger catalog.
pub(super) fn mutate(c: &mut SqliteConnection, change: &str) {
    let triggers =
        diesel::sql_query("SELECT name,sql FROM sqlite_master WHERE type='trigger' ORDER BY name")
            .load::<Trigger>(c)
            .unwrap();
    c.batch_execute("PRAGMA foreign_keys=OFF; PRAGMA ignore_check_constraints=ON")
        .unwrap();
    c.immediate_transaction::<_, diesel::result::Error, _>(|tx| {
        for t in &triggers {
            tx.batch_execute(&format!("DROP TRIGGER \"{}\"", t.name))?;
        }
        tx.batch_execute(change)?;
        for t in &triggers {
            tx.batch_execute(&t.sql)?;
        }
        Ok(())
    })
    .unwrap();
    c.batch_execute("PRAGMA ignore_check_constraints=OFF; PRAGMA foreign_keys=ON")
        .unwrap();
}
pub(super) async fn valid_source28(file: &str) -> cyder_database::TestDatabase {
    let db = source28::nonempty_sqlite(file).await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    // The frozen v1 corpus includes {} as a provider placeholder. Successful
    // upgrade cases use a test-local valid historical config, never a product fixup.
    mutate(
        &mut c,
        r#"UPDATE provider_version SET config_json='{"base_url_override":null,"use_proxy":false}' WHERE id=2"#,
    );
    use cyder_domain::{
        channel::ApiRequestContractId,
        enums::{RequestPatchOperation, RequestPatchPlacement},
        request_patch::{RequestPatchRuleInput, RequestPatchRulesPayload},
    };
    let patch = RequestPatchRulesPayload::from_inputs(&[RequestPatchRuleInput {
        placement: RequestPatchPlacement::Body,
        target: "/temperature".into(),
        operation: RequestPatchOperation::Remove,
        value_json: None,
        description: None,
    }])
    .unwrap();
    let contract = serde_json::to_value(ApiRequestContractId::ChatCompletions).unwrap();
    mutate(
        &mut c,
        &format!(
            "INSERT INTO request_patch_variant VALUES(60000,1,'{}',NULL,60001,NULL,0,NULL,1800000000000,1800000000000); INSERT INTO request_patch_variant_version VALUES(60001,60000,NULL,TRUE,FALSE,1,CAST(X'{}' AS TEXT),X'{}',1800000000000)",
            contract.as_str().unwrap(),
            hex(patch.canonical().as_bytes()),
            hex(patch.digest().as_bytes())
        ),
    );
    db
}
fn failure(
    db: &cyder_database::TestDatabase,
    c: &mut SqliteConnection,
    code: prep::PreparationCode,
) -> prep::PreparationError {
    let before = source28::fingerprints(db);
    let markers = rows(
        c,
        "SELECT json_array(version) AS value FROM __diesel_schema_migrations ORDER BY version",
    );
    let error = prepare(c, AT).unwrap_err();
    assert_eq!(error.code, code, "{error}");
    assert_eq!(source28::fingerprints(db), before);
    assert_eq!(
        rows(
            c,
            "SELECT json_array(version) AS value FROM __diesel_schema_migrations ORDER BY version"
        ),
        markers
    );
    assert_eq!(
        rows(
            c,
            "SELECT json_array(COUNT(*)) AS value FROM sqlite_temp_master WHERE name LIKE 'phase2_%'"
        ),
        vec![serde_json::json!([0])]
    );
    error
}
#[tokio::test]
async fn preparation_empty_source28_has_no_invented_wallet_plan_or_fx() {
    let db = source28::empty_sqlite("phase2-preparation-empty.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    let r = prepare(&mut c, AT).unwrap();
    assert_eq!(r.reset_wallets, 0);
    assert_eq!(r.reset_plans, 0);
    assert_eq!(r.retained_fx_fact_id, None);
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(value_json,revision,updated_at) AS value FROM phase2_keep_system_setting WHERE setting_key='fx.automatic_enabled'"
        ),
        vec![serde_json::json!(["true", 0, AT])]
    );
    prep::verify_unchanged_sqlite(&mut c).unwrap();
    prep::discard_sqlite(&mut c).unwrap();
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn preparation_frozen_provider_placeholder_is_rejected_without_migration_fixup() {
    let db = source28::nonempty_sqlite("phase2-preparation-frozen-provider.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    let e = failure(&db, &mut c, prep::PreparationCode::InvalidValue);
    assert_eq!(e.table, "provider_version");
    assert_eq!(e.row_id, Some(2));
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn preparation_nonpositive_retained_identity_cannot_be_skipped_by_the_page_cursor() {
    for (i, sql) in [
        (
            0,
            "INSERT INTO rate_card SELECT -30000,'invalid-id','Invalid ID',description,billing_scene,currency_code,revision,archived_at,created_at,updated_at FROM rate_card WHERE id=400",
        ),
        (1, "UPDATE rate_card_version SET id=-401 WHERE id=401"),
    ] {
        let db = valid_source28(&format!("phase2-preparation-negative-id-{i}.sqlite")).await;
        let mut c = SqliteConnection::establish(db.database_url()).unwrap();
        mutate(&mut c, sql);
        let e = failure(&db, &mut c, prep::PreparationCode::InvalidValue);
        assert_eq!(e.field, "id");
        assert!(e.row_id.unwrap() < 0);
        db.runtime().close_and_drain().await;
    }
}
#[tokio::test]
async fn preparation_valid_v4_with_nonstandard_token_basis_is_located_and_rolled_back() {
    use cyder_domain::{
        cost::rate_card::{
            v2::{PriceBandV2, PriceItemV2, PriceSelectorV2, UnitPriceV2},
            v4::{PriceProfileV4, PricingPayloadV4, TierModeV4, ValidatedPricingPayloadV4},
        },
        model::BillingScene,
        usage::v2::TOKEN_INPUT_STANDARD,
    };
    let old = ValidatedPricingPayloadV4::try_new(
        BillingScene::Conversation,
        None,
        PricingPayloadV4 {
            standard: Some(PriceProfileV4 {
                tier_mode: TierModeV4::None,
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items: vec![PriceItemV2 {
                        selector: PriceSelectorV2::Usage {
                            key: TOKEN_INPUT_STANDARD,
                        },
                        unit_price: UnitPriceV2::Flat {
                            amount_picos: 123_456,
                            pricing_quantity: 1000,
                        },
                        charge_trigger: None,
                    }],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    let db = valid_source28("phase2-preparation-basis.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    mutate(
        &mut c,
        &format!(
            "UPDATE rate_card_version SET schedule_id=NULL,pricing_payload=CAST(X'{}' AS TEXT),canonical_sha256=X'{}' WHERE id=401",
            hex(old.canonical().as_bytes()),
            hex(old.digest().as_bytes())
        ),
    );
    let e = failure(&db, &mut c, prep::PreparationCode::NonstandardBasis);
    assert_eq!(e.row_id, Some(401));
    assert_eq!(e.related_id, Some(400));
    assert_eq!(
        e.field,
        "standard.base.items[0].unit_price.pricing_quantity"
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn preparation_hash_schema_and_bounded_json_failures_do_not_echo_payloads_or_write_business_rows()
 {
    for (i, sql, code, table) in [
        (
            0,
            "UPDATE rate_card_version SET canonical_sha256=zeroblob(32) WHERE id=401",
            prep::PreparationCode::InvalidDigest,
            "rate_card_version",
        ),
        (
            1,
            "UPDATE pricing_schedule_version SET canonical_sha256=zeroblob(32) WHERE id=501",
            prep::PreparationCode::InvalidDigest,
            "pricing_schedule_version",
        ),
        (
            2,
            "UPDATE request_patch_variant_version SET payload_hash=zeroblob(32)",
            prep::PreparationCode::InvalidDigest,
            "request_patch_variant_version",
        ),
        (
            3,
            "UPDATE provider_version SET config_json='{\"secret\":\"DO_NOT_PRINT\"}'",
            prep::PreparationCode::InvalidValue,
            "provider_version",
        ),
        (
            4,
            "UPDATE rate_card_version SET pricing_schema_version=99 WHERE id=401",
            prep::PreparationCode::InvalidDigest,
            "rate_card_version",
        ),
        (
            5,
            "UPDATE rate_card_version SET pricing_payload=replace(hex(zeroblob(1600000)),'0','x') WHERE id=401",
            prep::PreparationCode::InvalidValue,
            "rate_card_version",
        ),
    ] {
        let db = valid_source28(&format!("phase2-preparation-hash-{i}.sqlite")).await;
        let mut c = SqliteConnection::establish(db.database_url()).unwrap();
        mutate(&mut c, sql);
        let e = failure(&db, &mut c, code);
        assert_eq!(e.table, table);
        assert!(!e.to_string().contains("DO_NOT_PRINT"));
        db.runtime().close_and_drain().await;
    }
}
#[tokio::test]
async fn preparation_revision_overflow_real_integer_affinity_and_plan_owner_fail_without_defaults()
{
    for (i, sql, code, table) in [
        (
            0,
            "UPDATE credit_balance_projection SET revision=9223372036854775807 WHERE credit_account_id=70",
            prep::PreparationCode::Overflow,
            "credit_balance_projection",
        ),
        (
            1,
            "UPDATE credit_replenishment_plan SET revision=9223372036854775807 WHERE id=700",
            prep::PreparationCode::Overflow,
            "credit_replenishment_plan",
        ),
        (
            2,
            "UPDATE credit_balance_projection SET revision=1.5 WHERE credit_account_id=70",
            prep::PreparationCode::InvalidInteger,
            "credit_balance_projection",
        ),
        (
            3,
            "UPDATE credit_account SET currency_code='EUR' WHERE id=70",
            prep::PreparationCode::InvalidValue,
            "credit_account",
        ),
        (
            4,
            "INSERT INTO credit_replenishment_plan SELECT 9999,credit_account_id,revision,enabled,next_scheduled_at,created_at,updated_at FROM credit_replenishment_plan WHERE id=700",
            prep::PreparationCode::Ownership,
            "credit_replenishment_plan",
        ),
        (
            5,
            "UPDATE credit_replenishment_plan_version SET timezone='Invalid/Zone' WHERE id=703",
            prep::PreparationCode::InvalidValue,
            "credit_replenishment_plan_version",
        ),
    ] {
        let db = valid_source28(&format!("phase2-preparation-finance-error-{i}.sqlite")).await;
        let mut c = SqliteConnection::establish(db.database_url()).unwrap();
        mutate(&mut c, sql);
        let error = failure(&db, &mut c, code);
        assert_eq!(error.table, table);
        if i == 0 || i == 2 {
            assert_eq!(error.row_id, Some(70));
            assert_eq!(error.field, "revision");
        }
        db.runtime().close_and_drain().await;
    }
}
#[tokio::test]
async fn preparation_unsupported_card_with_any_retained_binding_is_blocked_but_unbound_card_alone_is_removed()
 {
    let db = valid_source28("phase2-preparation-currency-bound.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    mutate(
        &mut c,
        "UPDATE model_billing_profile SET current_version_id=156124233633795 WHERE id=42; UPDATE rate_card SET currency_code='EUR' WHERE id=22100",
    );
    let e = failure(
        &db,
        &mut c,
        prep::PreparationCode::UnsupportedCurrencyReference,
    );
    assert_eq!(e.related_id, Some(22100));
    assert_eq!(e.row_id, Some(22501));
    assert_eq!(e.table, "model_billing_profile_version");
    db.runtime().close_and_drain().await;
    let db = valid_source28("phase2-preparation-currency-unbound.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    mutate(
        &mut c,
        "INSERT INTO rate_card SELECT 30000,'prep-eur','Prep EUR',description,billing_scene,'EUR',revision,archived_at,created_at,updated_at FROM rate_card WHERE id=400; INSERT INTO rate_card_version SELECT 30100,30000,effective_from,pricing_schema_version,pricing_payload,schedule_id,canonical_sha256,cancelled_at,cancellation_reason,created_at FROM rate_card_version WHERE id=401",
    );
    let before = source28::fingerprints(&db);
    let r = prepare(&mut c, AT).unwrap();
    assert_eq!(r.removed_unsupported_cards, 1);
    assert_eq!(r.retained_cards, 2);
    assert!(
        rows(
            &mut c,
            "SELECT json_array(id) AS value FROM phase2_keep_rate_card WHERE id=30000"
        )
        .is_empty()
    );
    assert!(
        rows(
            &mut c,
            "SELECT json_array(id) AS value FROM phase2_keep_rate_card_version WHERE id=30100"
        )
        .is_empty()
    );
    assert_eq!(source28::fingerprints(&db), before);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn preparation_current_binding_scene_conflict_and_catalog_drift_are_precise_and_atomic() {
    let db = valid_source28("phase2-preparation-scene.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    mutate(
        &mut c,
        "UPDATE rate_card SET billing_scene='IMAGE_GENERATION' WHERE id=22100",
    );
    let e = failure(&db, &mut c, prep::PreparationCode::Ownership);
    assert_eq!(e.table, "model_billing_profile_version");
    db.runtime().close_and_drain().await;
    let db = valid_source28("phase2-preparation-catalog.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    c.batch_execute("DROP INDEX idx_fx_fact_pair_time").unwrap();
    let e = failure(&db, &mut c, prep::PreparationCode::Catalog);
    assert!(e.field.contains("idx_fx_fact_pair_time"));
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn preparation_future_saved_version_and_future_source_times_are_kept_without_ms_reconversion()
{
    let db = valid_source28("phase2-preparation-future.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    let at = 1_790_000_000_000;
    let r = prepare(&mut c, at).unwrap();
    assert_eq!(r.removed_plan_versions, 2);
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(id,created_at,amount_picos) AS value FROM phase2_keep_credit_replenishment_plan_version ORDER BY id"
        )[0],
        serde_json::json!([703, 1800000002000_i64, 9000000])
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(revision,updated_at) AS value FROM phase2_keep_credit_account ORDER BY user_id"
        )[0],
        serde_json::json!([9, 1800000002000_i64])
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(updated_at) AS value FROM phase2_keep_credit_replenishment_plan WHERE current_version_id=713"
        ),
        vec![serde_json::json!([1800000002000_i64])]
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn preparation_revokes_all_three_roles_once_preserves_existing_revocation_and_future_created_time()
 {
    let db = valid_source28("phase2-preparation-sessions.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    mutate(
        &mut c,
        &format!(
            "UPDATE users SET role='manager',password_verifier=(SELECT password_verifier FROM users WHERE role='admin'),credential_revision=1 WHERE id=156124233170944; INSERT INTO user_auth_session SELECT 9504,156124233267200,'prep-admin',refresh_generation,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,NULL,NULL FROM user_auth_session WHERE id=9502; INSERT INTO user_auth_session SELECT 9505,156124233170944,'prep-manager',refresh_generation,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,NULL,NULL FROM user_auth_session WHERE id=9502; INSERT INTO user_auth_session SELECT 9506,156124233170946,'prep-user',refresh_generation,signing_key_id,credential_epoch,{},{},{},{},NULL,NULL FROM user_auth_session WHERE id=9502",
            AT + 1,
            AT + 1,
            AT + 2,
            AT + 3
        ),
    );
    let r = prepare(&mut c, AT).unwrap();
    assert_eq!(r.sessions_to_revoke, 4);
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(revoked_at,revoked_reason) AS value FROM phase2_keep_user_auth_session WHERE id=9503"
        ),
        vec![serde_json::json!([1750000000000_i64, "operator-revoked"])]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(id,revoked_at,revoked_reason) AS value FROM phase2_keep_user_auth_session WHERE id>=9504 ORDER BY id"
        ),
        vec![
            serde_json::json!([9504, AT, "DATABASE_REFACTOR_PHASE2"]),
            serde_json::json!([9505, AT, "DATABASE_REFACTOR_PHASE2"]),
            serde_json::json!([9506, AT + 1, "DATABASE_REFACTOR_PHASE2"])
        ]
    );
    prep::verify_unchanged_sqlite(&mut c).unwrap();
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn preparation_opaque_audit_notification_and_secret_projections_detect_even_a_payload_only_difference()
 {
    let db = valid_source28("phase2-preparation-preservation.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    prepare(&mut c, AT).unwrap();
    prep::verify_unchanged_sqlite(&mut c).unwrap();
    c.batch_execute("UPDATE phase2_keep_operations_notification_outbox SET job_payload='changed'")
        .unwrap();
    let e = prep::verify_unchanged_sqlite(&mut c).unwrap_err();
    assert_eq!(e.code, prep::PreparationCode::Preservation);
    assert_eq!(e.table, "operations_notification_outbox");
    db.runtime().close_and_drain().await;
}

pub(super) fn manual_fx(c: &mut SqliteConnection, base: i64, effective: i64, numerator: i64) {
    mutate(
        c,
        &format!(
            "INSERT INTO fx_rate_observation VALUES({base},'MANUAL',NULL,NULL,NULL,{effective},'2030-03-17',X'{hash}',NULL,'rate-note'); INSERT INTO fx_rate_fact VALUES({a},{base},0,'USD','CNY',{numerator},1,'DIRECT',NULL,NULL,{effective}); INSERT INTO fx_rate_fact VALUES({b},{base},1,'CNY','USD',1,{numerator},'INVERSE',{a},NULL,{effective})",
            a = base + 1,
            b = base + 2,
            hash = format!("{:02x}", base % 256).repeat(32)
        ),
    );
}
#[tokio::test]
async fn preparation_retains_only_latest_effective_usd_cny_fact_and_independent_automatic_boolean()
{
    let db = valid_source28("phase2-preparation-fx-manual.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    manual_fx(&mut c, 1000, AT - 100, 7);
    manual_fx(&mut c, 1010, AT + 100, 8);
    mutate(
        &mut c,
        &format!(
            "UPDATE fx_rate_source_state SET automatic_enabled=FALSE,revision=42,updated_at={} WHERE id=1",
            AT - 300
        ),
    );
    let r = prepare(&mut c, AT).unwrap();
    assert_eq!(r.retained_fx_fact_id, Some(1001));
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(id,base_currency,quote_currency,rate_numerator,rate_denominator,source,provider_date,manual_reason,effective_at) AS value FROM phase2_keep_fx_rate_fact"
        ),
        vec![serde_json::json!([
            1001,
            "USD",
            "CNY",
            7,
            1,
            "MANUAL",
            null,
            "rate-note",
            AT - 100
        ])]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(value_json,revision,updated_at) AS value FROM phase2_keep_system_setting WHERE setting_key='fx.automatic_enabled'"
        ),
        vec![serde_json::json!(["false", 0, AT])]
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn preparation_future_only_fx_creates_no_fact_and_corrupt_selected_graph_is_rejected() {
    let db = valid_source28("phase2-preparation-fx-future.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    manual_fx(&mut c, 1000, AT + 1, 7);
    assert_eq!(prepare(&mut c, AT).unwrap().retained_fx_fact_id, None);
    db.runtime().close_and_drain().await;
    let db = valid_source28("phase2-preparation-fx-corrupt.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    manual_fx(&mut c, 1000, AT - 1, 7);
    mutate(&mut c, "DELETE FROM fx_rate_fact WHERE id=1002");
    assert_eq!(
        failure(&db, &mut c, prep::PreparationCode::InvalidValue).table,
        "fx_rate_fact"
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn preparation_max_version_number_wins_over_id_and_effective_time_and_closed_user_stays_enabled()
 {
    let db = valid_source28("phase2-preparation-max-version.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    mutate(
        &mut c,
        "INSERT INTO credit_replenishment_plan_version SELECT 702,plan_id,3,schema_version,mode,17000000,cap_amount_picos,interval_kind,timezone,2100000000000,1800000004000 FROM credit_replenishment_plan_version WHERE id=703; UPDATE users SET is_enabled=TRUE WHERE id=156124233170945",
    );
    let r = prepare(&mut c, AT).unwrap();
    assert_eq!(r.removed_plan_versions, 3);
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(current_version_id) AS value FROM phase2_keep_credit_replenishment_plan WHERE user_id=156124233170946"
        ),
        vec![serde_json::json!([702])]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(id,created_at,amount_picos) AS value FROM phase2_keep_credit_replenishment_plan_version WHERE id=702"
        ),
        vec![serde_json::json!([702, 1800000004000_i64, 17000000])]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(a.id,s.revision) AS value FROM phase2_keep_credit_account s JOIN credit_account a ON a.user_id=s.user_id ORDER BY a.id"
        ),
        vec![
            serde_json::json!([70, 9]),
            serde_json::json!([80, 1]),
            serde_json::json!([91, 3]),
            serde_json::json!([156124233267201_i64, 1])
        ]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(is_enabled) AS value FROM phase2_keep_users WHERE id=156124233170945"
        ),
        vec![serde_json::json!([1])]
    );
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(user_id) AS value FROM phase2_closed_wallet"
        ),
        vec![serde_json::json!([156124233170945_i64])]
    );
    assert_eq!(
        prep::closed_users_sqlite(&mut c, 0).unwrap(),
        vec![156124233170945_i64]
    );
    assert!(
        prep::closed_users_sqlite(&mut c, 156124233170945_i64)
            .unwrap()
            .is_empty()
    );
    db.runtime().close_and_drain().await;
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
pub(super) fn automatic_fx(c: &mut SqliteConnection) -> i64 {
    use cyder_domain::{
        cost::rate_card::CurrencyCode,
        fx::{FxObservationCandidate, FxRatio},
    };
    use std::collections::BTreeMap;
    let legs = [
        ("USD", 5, 4),
        ("CNY", 35, 4),
        ("JPY", 175, 1),
        ("GBP", 4, 5),
    ]
    .into_iter()
    .map(|(c, n, d)| {
        (
            CurrencyCode::parse(c).unwrap(),
            FxRatio::try_new(n, d).unwrap(),
        )
    })
    .collect::<BTreeMap<_, _>>();
    let date = chrono::NaiveDate::from_ymd_opt(2030, 3, 17).unwrap();
    let obs = FxObservationCandidate::ecb(date, date, AT - 50, &legs).unwrap();
    let mut sql = format!(
        "INSERT INTO fx_rate_observation VALUES(2000,'AUTOMATIC','ECB','2030-03-17',{},{} ,'2030-03-17',X'{}',X'{}',NULL);",
        AT - 100,
        AT - 50,
        hex(obs.business_sha256()),
        "ab".repeat(32)
    );
    let mut selected = 0;
    for (i, f) in obs.facts().iter().enumerate() {
        let id = 2001 + i as i64;
        if f.pair().base().as_str() == "USD" && f.pair().quote().as_str() == "CNY" {
            selected = id;
        }
        let parents = f
            .parent_ordinals()
            .iter()
            .map(|o| (2001 + i64::from(*o)).to_string())
            .collect::<Vec<_>>();
        let a = parents.first().map(String::as_str).unwrap_or("NULL");
        let b = parents.get(1).map(String::as_str).unwrap_or("NULL");
        let derivation = serde_json::to_value(f.derivation()).unwrap();
        sql.push_str(&format!(
            "INSERT INTO fx_rate_fact VALUES({id},2000,{i},'{}','{}',{},{} ,'{}',{a},{b},{});",
            f.pair().base(),
            f.pair().quote(),
            f.ratio().numerator(),
            f.ratio().denominator(),
            derivation.as_str().unwrap(),
            AT - 50
        ));
    }
    assert!(selected > 0);
    mutate(c, &sql);
    selected
}
#[tokio::test]
async fn preparation_ecb_selected_graph_digest_and_source_date_are_checked_before_projection() {
    let db = valid_source28("phase2-preparation-ecb.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    let selected = automatic_fx(&mut c);
    let r = prepare(&mut c, AT).unwrap();
    assert_eq!(r.retained_fx_fact_id, Some(selected));
    assert_eq!(
        rows(
            &mut c,
            "SELECT json_array(rate_numerator,rate_denominator,source,provider_date,effective_at) AS value FROM phase2_keep_fx_rate_fact"
        ),
        vec![serde_json::json!([7, 1, "ECB", "2030-03-17", AT - 50])]
    );
    prep::discard_sqlite(&mut c).unwrap();
    mutate(
        &mut c,
        "UPDATE fx_rate_observation SET idempotency_sha256=zeroblob(32) WHERE id=2000",
    );
    let e = failure(&db, &mut c, prep::PreparationCode::InvalidDigest);
    assert_eq!(e.table, "fx_rate_observation");
    assert_eq!(e.row_id, Some(2000));
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn preparation_registration_prefix_must_be_exact_and_database_failures_stay_redacted() {
    let db = valid_source28("phase2-preparation-registration.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    c.batch_execute("DELETE FROM __diesel_schema_migrations WHERE version='20260918090000'")
        .unwrap();
    failure(&db, &mut c, prep::PreparationCode::SourceBoundary);
    db.runtime().close_and_drain().await;
    let db = valid_source28("phase2-preparation-query-only.sqlite").await;
    let mut c = SqliteConnection::establish(db.database_url()).unwrap();
    c.batch_execute("PRAGMA query_only=ON").unwrap();
    let e = prepare(&mut c, AT).unwrap_err();
    assert_eq!(e.code, prep::PreparationCode::Database);
    assert_eq!(e.field, "database operation");
    c.batch_execute("PRAGMA query_only=OFF").unwrap();
    db.runtime().close_and_drain().await;
}
