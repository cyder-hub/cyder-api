#[path = "fixtures/periodic_pricing/mod.rs"]
mod fixture;

use cyder_database::{
    DatabaseIoConfig, TestDatabase, catalog_v2::CatalogV2Repository,
    startup::StartupDatabaseConnection,
};
use cyder_domain::cost::rate_card::v2::{
    PriceSelectorV2, SelectedPriceProfileV2, ValidatedPricingPayloadV2,
};
use cyder_domain::usage::v2::{
    IMAGE_OUTPUT_FINAL, ImageSpec, ImageSpecSource, ImageSpecValue, NamespacedImageSpecValue,
};
use diesel::{
    Connection, QueryableByName, RunQueryDsl, SqliteConnection,
    sql_types::{BigInt, Text},
};

#[derive(QueryableByName)]
struct RetainedFinancialRow {
    #[diesel(sql_type = Text)]
    payload_digest: String,
    #[diesel(sql_type = BigInt)]
    latest_version_id: i64,
    #[diesel(sql_type = BigInt)]
    cost_version_id: i64,
    #[diesel(sql_type = BigInt)]
    pricing_at: i64,
    #[diesel(sql_type = BigInt)]
    cost_schema_version: i64,
    #[diesel(sql_type = Text)]
    input_fingerprint: String,
    #[diesel(sql_type = Text)]
    cost_digest: String,
    #[diesel(sql_type = Text)]
    selected_profile: String,
    #[diesel(sql_type = BigInt)]
    quantity: i64,
    #[diesel(sql_type = BigInt)]
    unit_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    line_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    cost_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    settlement_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    debit_count: i64,
    #[diesel(sql_type = BigInt)]
    debit_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    available_amount_picos: i64,
    #[diesel(sql_type = BigInt)]
    consumed_amount_picos: i64,
}

#[derive(QueryableByName)]
struct SnapshotRow {
    #[diesel(sql_type = Text)]
    value: String,
}

fn retained_snapshot(connection: &mut SqliteConnection) -> String {
    diesel::sql_query("SELECT (SELECT hex(canonical_sha256) FROM rate_card_version WHERE id=102) || ':' || (SELECT COUNT(*) FROM rate_card_version WHERE rate_card_id=100) || ':' || (SELECT COUNT(*) FROM rate_schedule_window w JOIN rate_price_profile p ON p.id=w.price_profile_id WHERE p.rate_card_version_id=102) || ':' || (SELECT hex(canonical_sha256) FROM cost_fact WHERE request_record_id=1001) || ':' || (SELECT unit_amount_picos || '/' || quantity || '/' || amount_picos FROM cost_line WHERE request_record_id=1001) || ':' || (SELECT converted_amount_picos FROM credit_settlement WHERE request_record_id=1001) || ':' || (SELECT COUNT(*) || '/' || amount_picos FROM credit_transaction WHERE request_record_id=1001 AND kind='COST_DEBIT') || ':' || (SELECT available_amount_picos || '/' || consumed_amount_picos FROM credit_balance_projection WHERE credit_account_id=70) AS value")
        .get_result::<SnapshotRow>(connection).unwrap().value
}

#[tokio::test]
async fn retained_v2_timeline_and_settled_finance_survive_full_current_schema() {
    let database =
        TestDatabase::new_sqlite_source16_default("retained-periodic-pricing.sqlite").await;
    fixture::seed(&database).await;
    let now = fixture::at("2026-09-23T00:00:00Z");
    let card = CatalogV2Repository::get_rate_card(&database, fixture::RATE_CARD_ID, now)
        .await
        .expect("old relationship graph should rebuild its canonical V2 payloads");
    assert_eq!(card, fixture::retained_card());
    assert_eq!(card.versions.len(), 4);
    assert_eq!(
        card.effective_version(fixture::at("2026-09-10T00:00:00Z"))
            .unwrap()
            .id,
        fixture::HISTORICAL_VERSION_ID
    );
    assert_eq!(
        card.effective_version(now).unwrap().id,
        fixture::CURRENT_VERSION_ID
    );
    assert_eq!(
        card.effective_version(fixture::at("2026-10-01T00:00:00Z"))
            .unwrap()
            .id,
        fixture::FUTURE_VERSION_ID
    );
    assert_eq!(
        card.versions.last().unwrap().id,
        fixture::CANCELLED_VERSION_ID
    );
    assert_eq!(
        card.effective_version(fixture::at("2026-10-03T00:00:00Z"))
            .unwrap()
            .id,
        fixture::FUTURE_VERSION_ID
    );

    let current = &card.versions[1];
    let pricing = ValidatedPricingPayloadV2::decode(
        card.root.scene,
        &current.pricing_payload,
        current.payload_hash,
    )
    .unwrap();
    for (time, expected_profile, expected_price) in [
        (
            "2026-09-23T00:59:00Z",
            SelectedPriceProfileV2::Standard,
            100,
        ),
        (
            "2026-09-23T01:00:00Z",
            SelectedPriceProfileV2::PeriodicAlternate,
            60,
        ),
        (
            "2026-09-23T03:59:00Z",
            SelectedPriceProfileV2::PeriodicAlternate,
            60,
        ),
        (
            "2026-09-23T04:00:00Z",
            SelectedPriceProfileV2::Standard,
            100,
        ),
        (
            "2026-09-23T06:00:00Z",
            SelectedPriceProfileV2::PeriodicAlternate,
            60,
        ),
        (
            "2026-09-23T10:00:00Z",
            SelectedPriceProfileV2::Standard,
            100,
        ),
        (
            "2026-09-26T02:00:00Z",
            SelectedPriceProfileV2::Standard,
            100,
        ),
    ] {
        let at = fixture::at(time);
        assert_eq!(
            pricing.profile_at(at).unwrap().0,
            expected_profile,
            "{time}"
        );
        assert_eq!(
            pricing
                .select_price(at, PriceSelectorV2::RequestCount, None, None)
                .unwrap()
                .amount_picos,
            expected_price,
            "{time}"
        );
    }

    let tier_card = CatalogV2Repository::get_rate_card(&database, fixture::TIER_RATE_CARD_ID, now)
        .await
        .unwrap();
    assert_eq!(tier_card, fixture::retained_tier_card());
    let tier = ValidatedPricingPayloadV2::decode(
        tier_card.root.scene,
        &tier_card.versions[0].pricing_payload,
        tier_card.versions[0].payload_hash,
    )
    .unwrap();
    assert_eq!(
        tier.select_price(now, PriceSelectorV2::RequestCount, Some(99), None)
            .unwrap()
            .amount_picos,
        10
    );
    assert_eq!(
        tier.select_price(now, PriceSelectorV2::RequestCount, Some(100), None)
            .unwrap()
            .amount_picos,
        8
    );

    let image_card =
        CatalogV2Repository::get_rate_card(&database, fixture::IMAGE_RATE_CARD_ID, now)
            .await
            .unwrap();
    assert_eq!(image_card, fixture::retained_image_card());
    let image_pricing = ValidatedPricingPayloadV2::decode(
        image_card.root.scene,
        &image_card.versions[0].pricing_payload,
        image_card.versions[0].payload_hash,
    )
    .unwrap();
    let image_spec = ImageSpec {
        width: Some(ImageSpecValue {
            value: 1024,
            source: ImageSpecSource::ProviderReported,
        }),
        height: Some(ImageSpecValue {
            value: 1024,
            source: ImageSpecSource::ProviderReported,
        }),
        resolution_tier: Some(
            NamespacedImageSpecValue::new("openai.images", "1K", ImageSpecSource::ProviderReported)
                .unwrap(),
        ),
        quality: Some(
            NamespacedImageSpecValue::new(
                "openai.images",
                "high",
                ImageSpecSource::ProviderReported,
            )
            .unwrap(),
        ),
    };
    assert_eq!(
        image_pricing
            .select_price(
                now,
                PriceSelectorV2::Usage {
                    key: IMAGE_OUTPUT_FINAL
                },
                None,
                Some(&image_spec)
            )
            .unwrap()
            .amount_picos,
        25
    );

    let mut connection = SqliteConnection::establish(database.database_url()).unwrap();
    let row = diesel::sql_query("SELECT hex(v.canonical_sha256) AS payload_digest, c.current_version_id AS latest_version_id, cc.rate_card_version_id AS cost_version_id, f.pricing_at, f.schema_version AS cost_schema_version, hex(f.input_fingerprint) AS input_fingerprint, hex(f.canonical_sha256) AS cost_digest, cc.price_profile AS selected_profile, l.quantity, l.unit_amount_picos, l.amount_picos AS line_amount_picos, cc.adjusted_subtotal_picos AS cost_amount_picos, s.converted_amount_picos AS settlement_amount_picos, (SELECT COUNT(*) FROM credit_transaction WHERE request_record_id=1001 AND kind='COST_DEBIT') AS debit_count, t.amount_picos AS debit_amount_picos, b.available_amount_picos, b.consumed_amount_picos FROM rate_card c JOIN rate_card_version v ON v.id=102 JOIN cost_component cc ON cc.rate_card_id=c.id AND cc.request_record_id=1001 JOIN cost_fact f ON f.request_record_id=cc.request_record_id JOIN cost_line l ON l.request_record_id=cc.request_record_id AND l.component_ordinal=cc.component_ordinal JOIN credit_settlement s ON s.request_record_id=cc.request_record_id JOIN credit_transaction t ON t.request_record_id=cc.request_record_id AND t.kind='COST_DEBIT' JOIN credit_balance_projection b ON b.credit_account_id=t.credit_account_id WHERE c.id=100")
        .get_result::<RetainedFinancialRow>(&mut connection)
        .unwrap();
    assert_eq!(
        row.payload_digest,
        "6DD2976361BBC54E758075D32FF525C7D656C61B214C3138D1B1BBA6B768609B"
    );
    assert_eq!(row.latest_version_id, fixture::CANCELLED_VERSION_ID);
    assert_eq!(row.cost_version_id, fixture::CURRENT_VERSION_ID);
    assert_eq!(row.pricing_at, fixture::at("2026-09-23T02:00:00Z"));
    assert_eq!(row.cost_schema_version, 4);
    assert_eq!(row.input_fingerprint, "11".repeat(32));
    assert_eq!(row.cost_digest, "22".repeat(32));
    assert_eq!(row.selected_profile, "PERIODIC_ALTERNATE");
    assert_eq!(
        (row.quantity, row.unit_amount_picos, row.line_amount_picos),
        (1, 60, 60)
    );
    assert_eq!(row.cost_amount_picos, 60);
    assert_eq!(row.settlement_amount_picos, 60);
    assert_eq!((row.debit_count, row.debit_amount_picos), (1, -60));
    assert_eq!(
        (row.available_amount_picos, row.consumed_amount_picos),
        (940, 60)
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn complete_pre_transition_prefix_reopens_with_retained_evidence() {
    let temp_dir = tempfile::tempdir().unwrap();
    let db_url = temp_dir
        .path()
        .join("complete-pre-transition-prefix.sqlite")
        .to_string_lossy()
        .into_owned();
    fixture::install_current_sqlite_prefix(&db_url);
    let database = TestDatabase::from_existing_sqlite(
        temp_dir,
        db_url.clone(),
        5,
        DatabaseIoConfig::default(),
    )
    .await;
    fixture::seed(&database).await;
    let mut connection = SqliteConnection::establish(&db_url).unwrap();
    let before = retained_snapshot(&mut connection);
    #[derive(QueryableByName)]
    struct CountRow {
        #[diesel(sql_type = BigInt)]
        count: i64,
    }
    let count = diesel::sql_query("SELECT COUNT(*) AS count FROM __diesel_schema_migrations")
        .get_result::<CountRow>(&mut connection)
        .unwrap()
        .count;
    assert_eq!(count, 12);
    drop(connection);
    database.runtime().close_and_drain().await;

    drop(
        StartupDatabaseConnection::establish_source_for_test(
            &db_url,
            DatabaseIoConfig::default().sqlite_busy_timeout(),
        )
        .unwrap(),
    );
    let mut connection = SqliteConnection::establish(&db_url).unwrap();
    let count = diesel::sql_query("SELECT COUNT(*) AS count FROM __diesel_schema_migrations")
        .get_result::<CountRow>(&mut connection)
        .unwrap()
        .count;
    assert_eq!(count, 16);
    assert_eq!(retained_snapshot(&mut connection), before);
    let count =
        diesel::sql_query("SELECT COUNT(*) AS count FROM rate_card_version WHERE rate_card_id=100")
            .get_result::<CountRow>(&mut connection)
            .unwrap()
            .count;
    assert_eq!(count, 4);
    let count = diesel::sql_query("SELECT COUNT(*) AS count FROM credit_transaction WHERE request_record_id=1001 AND kind='COST_DEBIT'")
        .get_result::<CountRow>(&mut connection).unwrap().count;
    assert_eq!(count, 1);
}

#[tokio::test]
async fn invalid_retained_digest_rolls_back_the_entire_periodic_increment() {
    let temp_dir = tempfile::tempdir().unwrap();
    let db_url = temp_dir
        .path()
        .join("periodic-pricing-rollback.sqlite")
        .to_string_lossy()
        .into_owned();
    fixture::install_current_sqlite_prefix(&db_url);
    let database = TestDatabase::from_existing_sqlite(
        temp_dir,
        db_url.clone(),
        5,
        DatabaseIoConfig::default(),
    )
    .await;
    fixture::seed(&database).await;
    database
        .execute_batch("UPDATE rate_card_version SET canonical_sha256=X'01' WHERE id=101")
        .await
        .unwrap();
    let mut connection = SqliteConnection::establish(&db_url).unwrap();
    let before = retained_snapshot(&mut connection);
    drop(connection);
    database.runtime().close_and_drain().await;

    assert!(
        StartupDatabaseConnection::establish_source_for_test(
            &db_url,
            DatabaseIoConfig::default().sqlite_busy_timeout()
        )
        .is_err()
    );
    let mut connection = SqliteConnection::establish(&db_url).unwrap();
    #[derive(QueryableByName)]
    struct CountRow {
        #[diesel(sql_type = BigInt)]
        count: i64,
    }
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS count FROM __diesel_schema_migrations")
            .get_result::<CountRow>(&mut connection)
            .unwrap()
            .count,
        12
    );
    assert_eq!(
        diesel::sql_query("SELECT COUNT(*) AS count FROM sqlite_master WHERE type='table' AND name='pricing_schedule'")
            .get_result::<CountRow>(&mut connection)
            .unwrap()
            .count,
        0
    );
    assert_eq!(retained_snapshot(&mut connection), before);
    #[derive(QueryableByName)]
    struct DigestRow {
        #[diesel(sql_type = Text)]
        digest: String,
    }
    assert_eq!(
        diesel::sql_query(
            "SELECT hex(canonical_sha256) AS digest FROM rate_card_version WHERE id=101"
        )
        .get_result::<DigestRow>(&mut connection)
        .unwrap()
        .digest,
        "01"
    );
}
