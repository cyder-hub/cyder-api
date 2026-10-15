use super::*;

use cyder_database::credit_account::CreditAccountRepository;

fn registered_versions(database: &TestDatabase) -> Vec<String> {
    use diesel::{Connection, PgConnection, QueryableByName, RunQueryDsl, sql_types::Text};
    #[derive(QueryableByName)]
    struct Version {
        #[diesel(sql_type = Text)]
        version: String,
    }
    diesel::sql_query(
        "SELECT version::text AS version FROM __diesel_schema_migrations ORDER BY version",
    )
    .load::<Version>(&mut PgConnection::establish(database.database_url()).unwrap())
    .unwrap()
    .into_iter()
    .map(|row| row.version)
    .collect()
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test; run sequentially"]
async fn postgres17_phase1_metered_image_dispatch_persists_one_v21_graph_and_one_debit() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL").expect(
        "CYDER_TEST_POSTGRES_URL must point to the dedicated loopback PostgreSQL 17 database",
    );
    TestDatabase::validate_phase1_postgres_url(&database_url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_database_refactor_phase1_test",
        "postgres",
    );
    let upstream = MockUpstream::spawn(
        json!({"created":1,"data":[{"b64_json":"UEctSU1BR0U="}],"usage":{"images":1}}),
    )
    .await;
    let database = TestDatabase::new_postgres(&database_url).await;
    let fixture = ImageRouterFixture::new_with_database(
        database,
        ChannelType::Openai,
        &upstream.base_url,
        image_capabilities(),
    )
    .await;
    fixture.make_image_generation_metered(7).await;
    let cached_model = fixture
        .app_state
        .catalog()
        .get_model_by_id(fixture.physical_model_id)
        .await
        .expect("PostgreSQL cached model lookup")
        .expect("PostgreSQL cached model");
    let cached_profile = cached_model
        .billing_profile(cyder_domain::model::BillingScene::ImageGeneration)
        .expect("PostgreSQL cached image-generation billing profile");
    assert_eq!(
        cached_profile.accounting_mode,
        cyder_domain::cost::accounting::AccountingMode::WalletAndCost
    );
    let before =
        super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
            .await
            .expect("credit account before dispatch")
            .expect("transferred key owns a credit account");

    let (response, request_id) = fixture
        .post_json(
            "/openai/v1/images/generations",
            json!({"model":fixture.requested_model,"prompt":"postgres billed image"}),
        )
        .await;
    let (status, body) = consume(response).await;
    if status != StatusCode::OK {
        fixture.app_state.flush_request_records().await;
        let request =
            QueryV2Repository::get_request(fixture.app_state.database(), request_id.clone())
                .await
                .expect("failed PostgreSQL request evidence");
        let diagnostics =
            QueryV2Repository::load_diagnostics(fixture.app_state.database(), request.record_id)
                .await
                .expect("failed PostgreSQL diagnostics");
        panic!(
            "unexpected PostgreSQL response {status}: {body}; request={request:?}; diagnostics={diagnostics:?}"
        );
    }
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v21(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;

    let request = QueryV2Repository::get_request(fixture.app_state.database(), request_id.clone())
        .await
        .expect("persisted PostgreSQL request");
    assert_eq!(request.settlement_status.as_deref(), Some("SETTLED"));
    let costs =
        QueryV2Repository::load_cost_components(fixture.app_state.database(), request.record_id)
            .await
            .expect("PostgreSQL cost components");
    assert_eq!(costs.len(), 1);
    assert_eq!(costs[0].rating_status, "RATED");
    assert_eq!(costs[0].source_currency_code.as_deref(), Some("USD"));
    assert_eq!(costs[0].source_amount_picos, Some(7));

    let after = super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
        .await
        .expect("credit account after dispatch")
        .expect("key still owns a credit account");
    assert_eq!(
        after.projection.available_amount_picos,
        before.projection.available_amount_picos - 7
    );
    assert_eq!(
        after.projection.consumed_amount_picos,
        before.projection.consumed_amount_picos + 7
    );
    assert_eq!(after.projection.unknown_exposure_count, 0);

    let versions = registered_versions(&fixture.database);
    let tokens = fixture
        .app_state
        .admin()
        .auth
        .bootstrap("PostgreSQL statistics adjunct password")
        .await
        .unwrap();
    let end_ms = chrono::Utc::now().timestamp_millis();
    for metric in ["VALUATION", "COST", "WALLET_DEBIT"] {
        let page = super::accounting::manager_usage(
            &fixture,
            &tokens.access_token,
            end_ms - 60_000,
            end_ms + 1,
            metric,
            json!({}),
        )
        .await;
        assert_eq!(page["current"]["totals"]["requests"]["total"], 1);
        assert_eq!(
            super::accounting::statistics_money(&page)["known_usd_picos"],
            "7"
        );
    }
    assert_eq!(registered_versions(&fixture.database), versions);
    let after_statistics =
        super::user_wallet_for_key(fixture.database(), fixture.downstream_key_id)
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        after_statistics.projection.available_amount_picos,
        after.projection.available_amount_picos
    );
    assert_eq!(
        after_statistics.projection.consumed_amount_picos,
        after.projection.consumed_amount_picos
    );

    upstream.stop().await;
    fixture.close().await;
}
