use super::*;

use cyder_database::query_v2::v22::RequestQueryRepositoryV22;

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
#[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase2_test; run sequentially"]
async fn postgres17_current30_metered_image_dispatch_persists_one_v23_graph_and_one_debit() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL").expect(
        "CYDER_TEST_POSTGRES_URL must point to the dedicated loopback PostgreSQL 17 database",
    );
    cyder_database::test_support::phase2_source28_postgres::validate_url(&database_url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        "cyder_database_refactor_phase2_test",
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
            RequestQueryRepositoryV22::get_detail(fixture.app_state.database(), request_id.clone())
                .await
                .expect("failed PostgreSQL request evidence");
        panic!("unexpected PostgreSQL response {status}: {body}; request={request:?}");
    }
    assert_eq!(upstream.requests().await.len(), 1);
    fixture
        .assert_v23(&request_id, "IMAGE_GENERATION", "SUCCESS", true)
        .await;

    let request =
        RequestQueryRepositoryV22::get_detail(fixture.app_state.database(), request_id.clone())
            .await
            .expect("persisted PostgreSQL request");
    let data = &request.summary.data;
    assert_eq!(data.record_format_version, 23);
    assert_eq!(data.wallet_settlement_status, "SETTLED");
    assert_eq!(data.pricing_status, "RATED");
    assert_eq!(data.cost_status, "RATED");
    assert_eq!(data.pricing_currency_code.as_deref(), Some("USD"));
    assert_eq!(data.pricing_amount_picos, Some(7));
    assert_eq!(data.cost_amount_picos, Some(7));
    assert_eq!(data.wallet_amount_picos, 7);
    assert!(request.billing.tool.is_none());
    assert_eq!(request.billing.images.len(), 1);
    assert_eq!(request.billing.usage.len(), 1);
    assert_eq!(request.billing.usage[0].measure, UsageMeasure::Image);
    assert_eq!(request.billing.usage[0].quantity.unwrap().get(), 1);
    assert_eq!(
        request.billing.usage[0]
            .price
            .as_ref()
            .unwrap()
            .amount_picos
            .get(),
        7
    );

    let after = super::user_wallet_for_key(fixture.app_state.database(), fixture.downstream_key_id)
        .await
        .expect("credit account after dispatch")
        .expect("key still owns a credit account");
    assert_eq!(
        after.amounts().available(),
        before.amounts().available() - 7
    );
    assert_eq!(after.amounts().consumed(), before.amounts().consumed() + 7);
    assert_eq!(after.amounts().unknown_exposure_count(), 0);

    let versions = registered_versions(&fixture.database);
    let tokens = fixture
        .app_state
        .auth()
        .bootstrap_admin("PostgreSQL statistics adjunct password")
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
        assert_eq!(page["current"]["totals"]["requests"]["total"], "1");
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
        after_statistics.amounts().available(),
        after.amounts().available()
    );
    assert_eq!(
        after_statistics.amounts().consumed(),
        after.amounts().consumed()
    );

    upstream.stop().await;
    fixture.close().await;
}
