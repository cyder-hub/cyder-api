use cyder_database::{
    TestDatabase, query_v2::v24::*, terminal_v24::*, test_support::v24_terminal as fixture,
};
use cyder_domain::{cost::accounting::AccountingMode, request_evidence::v24::*};

async fn interrupted_speed(db: TestDatabase) {
    use cyder_domain::enums::{ActualResponseMode, RequestRecordStatus};
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    for (id, status) in [
        (9100, RequestRecordStatus::Error),
        (9101, RequestRecordStatus::Cancelled),
    ] {
        let input = fixture::input_with_output(id, AccountingMode::WalletAndCost, None, 7);
        let mut graph = input.terminal().input().clone();
        graph.record.status = status;
        graph.record.actual_response_mode = ActualResponseMode::Streaming;
        graph.data.first_token_after_ms = Some(2);
        let request = graph.record.request_id.as_str().to_owned();
        TerminalStoreV24::persist(
            &db,
            TerminalRequestInputV24::new(
                TerminalRecordV24::try_new(graph).unwrap(),
                input.rated().clone(),
                input.pricing().cloned().map(Box::new),
                None,
            ),
        )
        .await
        .unwrap();
        let summary = RequestQueryRepositoryV24::get_request(&db, request.clone())
            .await
            .unwrap();
        assert_eq!(summary.totals.usage.primary_output_tokens.unwrap().get(), 7);
        assert!(
            cyder_domain::statistics::v24::request_output_speed_v24(
                ActualResponseMode::Streaming,
                summary.data.usage().unwrap(),
                10,
                Some(0),
                Some(2)
            )
            .is_some(),
            "failure/cancellation cannot erase observed output speed"
        );
        assert_eq!(
            RequestQueryRepositoryV24::get_detail(&db, request)
                .await
                .unwrap()
                .summary,
            summary
        );
    }
    assert!(db.runtime().close_and_drain().await.completed);
}
#[tokio::test]
async fn sqlite_interrupted_requests_keep_qualified_primary_output_speed() {
    interrupted_speed(TestDatabase::new_sqlite_default("v24-record-interrupted.sqlite").await)
        .await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL17 V24 records database"]
async fn postgres17_interrupted_requests_keep_qualified_primary_output_speed() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_request_evidence_v24_records_test",
        "postgres",
    );
    interrupted_speed(TestDatabase::new_postgres(&url).await).await;
}

async fn pages(db: TestDatabase) {
    const MIDDLE: i64 = 9_007_199_254_740_993;
    const NEWEST: i64 = MIDDLE + 1;
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tools(&db, 3).await;
    for input in [
        fixture::input_with_repeated_tool_units(9001, 513),
        fixture::input_with_output(MIDDLE, AccountingMode::WalletAndCost, None, 1),
        fixture::input_with_tools(NEWEST, AccountingMode::WalletAndCost, 3),
    ] {
        TerminalStoreV24::persist(&db, input).await.unwrap();
    }
    db.execute_batch("INSERT INTO fx_rate_fact VALUES(501,'USD','CNY',21,1,'MANUAL',NULL,NULL,2)")
        .await
        .unwrap();
    let page =
        RequestQueryRepositoryV24::list_numbered(&db, RequestFiltersV24::default(), 1000, 1, 1)
            .await
            .unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(page.items[0].record.record_id, NEWEST);
    assert_eq!(page.items[0].tool_count, 3);
    assert_eq!(page.items[0].totals.wallet_amount_picos.get(), 13);
    let two =
        RequestQueryRepositoryV24::list_numbered(&db, RequestFiltersV24::default(), 1000, 2, 1)
            .await
            .unwrap();
    assert_eq!(two.items[0].record.record_id, MIDDLE);
    assert_eq!(two.items[0].tool_count, 0);
    let three =
        RequestQueryRepositoryV24::list_numbered(&db, RequestFiltersV24::default(), 1000, 3, 1)
            .await
            .unwrap();
    let summary = &three.items[0];
    assert_eq!(summary.record.record_id, 9001);
    assert_eq!(summary.tool_count, 513);
    assert_eq!(summary.totals.wallet_amount_picos.get(), 523);
    assert_eq!(summary.totals.money.wallet[0].amount_picos, "523");
    assert_eq!(summary.totals.money.wallet[0].usd_amount_picos, "523");
    assert_eq!(
        summary.totals.usage.known_input_tokens.as_deref(),
        Some("0")
    );
    let cursor = RequestQueryRepositoryV24::list_cursor(
        &db,
        RequestFiltersV24::default(),
        1000,
        None,
        None,
        1,
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(cursor.next.unwrap()).unwrap()["record_id"],
        NEWEST.to_string()
    );
    let next = RequestQueryRepositoryV24::list_cursor(
        &db,
        RequestFiltersV24::default(),
        1000,
        cursor.next,
        None,
        1,
    )
    .await
    .unwrap();
    assert_eq!(next.items[0].record.record_id, MIDDLE);
    for (has_tool, expected) in [(true, 2), (false, 1)] {
        let selected = RequestQueryRepositoryV24::list_numbered(
            &db,
            RequestFiltersV24 {
                has_tool: Some(has_tool),
                ..Default::default()
            },
            1000,
            1,
            100,
        )
        .await
        .unwrap();
        assert_eq!(selected.total, expected);
    }
    let selected = RequestQueryRepositoryV24::list_numbered(
        &db,
        RequestFiltersV24 {
            tool_model_id: Some(20),
            ..Default::default()
        },
        1000,
        1,
        100,
    )
    .await
    .unwrap();
    assert_eq!(selected.total, 2);
    let selected = RequestQueryRepositoryV24::list_numbered(
        &db,
        RequestFiltersV24 {
            has_pricing_adjustment: Some(true),
            ..Default::default()
        },
        1000,
        1,
        100,
    )
    .await
    .unwrap();
    assert_eq!(
        selected.total, 0,
        "ordinary pricing issues are not adjustments"
    );
    let request_id = uuid::Uuid::from_u128(9001).to_string();
    let detail = RequestQueryRepositoryV24::get_user_detail(&db, 7, request_id.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.summary, *summary);
    assert_eq!(detail.tools.len(), 513);
    assert_eq!(detail.tools[512].summary.tool_ordinal, 512);
    assert_eq!(detail.history.tools.len(), 513);
    assert!(detail.history.tools.iter().all(|t| {
        t.owner
            .as_ref()
            .unwrap()
            .rate_card_version_id
            .unwrap()
            .get()
            == 201
    }));
    assert_eq!(detail.history.fx[0].id(), 500, "only saved FX is explained");
    assert!(
        RequestQueryRepositoryV24::get_user_detail(&db, 8, request_id.clone())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        RequestQueryRepositoryV24::get_user_request(&db, 8, request_id.clone())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        RequestQueryRepositoryV24::get_user_request(&db, 7, request_id.clone())
            .await
            .unwrap()
            .unwrap()
            .tool_count,
        513
    );
    if db.database_url().starts_with("postgres") {
        db.execute_batch("ALTER TABLE request_record_data DISABLE TRIGGER USER; UPDATE request_record_data SET detail_json=json_build_object('unrecognized',repeat('x',1048576))::text,billing_json='{}'; ALTER TABLE request_record_data ENABLE TRIGGER USER").await.unwrap();
    } else {
        db.execute_batch("DROP TRIGGER trg_v24_request_record_data_immutable_update; PRAGMA ignore_check_constraints=ON; UPDATE request_record_data SET detail_json='broken JSON',billing_json='broken JSON'; PRAGMA ignore_check_constraints=OFF; CREATE TRIGGER trg_v24_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'V24 fact is immutable'); END").await.unwrap();
    }
    let ordinary = RequestQueryRepositoryV24::get_request(&db, request_id)
        .await
        .unwrap();
    assert_eq!(ordinary.tool_count, 513);
    assert_eq!(
        ordinary.totals.wallet_amount_picos.get(),
        523,
        "saved money is independent of JSON contents and current FX"
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_parent_pages_many_tool_batches_exact_ids_and_json_independence() {
    pages(TestDatabase::new_sqlite_default("v24-record-pages.sqlite").await).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL17 V24 records database"]
async fn postgres17_parent_pages_many_tool_batches_exact_ids_and_json_independence() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated V24 records database URL");
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_request_evidence_v24_records_test",
        "postgres",
    );
    pages(TestDatabase::new_postgres(&url).await).await;
}
