use cyder_database::{TestDatabase, query::*, terminal::*, test_support::terminal as fixture};
use cyder_domain::{cost::accounting::AccountingMode, request_evidence::facts::TerminalRecord};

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
        TerminalStore::persist(
            &db,
            TerminalRequestInput::new(
                TerminalRecord::try_new(graph).unwrap(),
                input.rated().clone(),
                input.pricing().cloned().map(Box::new),
                None,
            ),
        )
        .await
        .unwrap();
        let summary = RequestQueryRepository::get_request(&db, request.clone())
            .await
            .unwrap();
        assert_eq!(summary.totals.usage.primary_output_tokens.unwrap().get(), 7);
        assert!(
            cyder_domain::statistics::request::request_output_speed(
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
            RequestQueryRepository::get_detail(&db, request)
                .await
                .unwrap()
                .summary,
            summary
        );
    }
    assert!(db.runtime().close_and_drain().await.completed);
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
        TerminalStore::persist(&db, input).await.unwrap();
    }
    db.execute_batch("INSERT INTO fx_rate_fact VALUES(501,'CNY',21,1,'MANUAL',NULL,NULL,2)")
        .await
        .unwrap();
    let page = RequestQueryRepository::list_numbered(&db, RequestFilters::default(), 1000, 1, 1)
        .await
        .unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(page.items[0].record.record_id, NEWEST);
    assert_eq!(page.items[0].tool_count, 3);
    assert_eq!(page.items[0].totals.wallet_amount_picos.get(), 13);
    let two = RequestQueryRepository::list_numbered(&db, RequestFilters::default(), 1000, 2, 1)
        .await
        .unwrap();
    assert_eq!(two.items[0].record.record_id, MIDDLE);
    assert_eq!(two.items[0].tool_count, 0);
    let three = RequestQueryRepository::list_numbered(&db, RequestFilters::default(), 1000, 3, 1)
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
    let cursor =
        RequestQueryRepository::list_cursor(&db, RequestFilters::default(), 1000, None, None, 1)
            .await
            .unwrap();
    assert_eq!(
        serde_json::to_value(cursor.next.unwrap()).unwrap()["record_id"],
        NEWEST.to_string()
    );
    let next = RequestQueryRepository::list_cursor(
        &db,
        RequestFilters::default(),
        1000,
        cursor.next,
        None,
        1,
    )
    .await
    .unwrap();
    assert_eq!(next.items[0].record.record_id, MIDDLE);
    for (has_tool, expected) in [(true, 2), (false, 1)] {
        let selected = RequestQueryRepository::list_numbered(
            &db,
            RequestFilters {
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
    let selected = RequestQueryRepository::list_numbered(
        &db,
        RequestFilters {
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
    let selected = RequestQueryRepository::list_numbered(
        &db,
        RequestFilters {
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
    let detail = RequestQueryRepository::get_user_detail(&db, 7, request_id.clone())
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
        RequestQueryRepository::get_user_detail(&db, 8, request_id.clone())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        RequestQueryRepository::get_user_request(&db, 8, request_id.clone())
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        RequestQueryRepository::get_user_request(&db, 7, request_id.clone())
            .await
            .unwrap()
            .unwrap()
            .tool_count,
        513
    );
    if db.database_url().starts_with("postgres") {
        db.execute_batch("ALTER TABLE request_record_data DISABLE TRIGGER USER; UPDATE request_record_data SET detail_json=json_build_object('unrecognized',repeat('x',1048576))::text,billing_json='{}'; ALTER TABLE request_record_data ENABLE TRIGGER USER").await.unwrap();
    } else {
        db.execute_batch("DROP TRIGGER trg_request_record_data_immutable_update; PRAGMA ignore_check_constraints=ON; UPDATE request_record_data SET detail_json='broken JSON',billing_json='broken JSON'; PRAGMA ignore_check_constraints=OFF; CREATE TRIGGER trg_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'request fact is immutable'); END").await.unwrap();
    }
    let ordinary = RequestQueryRepository::get_request(&db, request_id)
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

async fn detail_preflight_counts_assembled_reference_bytes(db: TestDatabase) {
    use cyder_database::{error::PersistenceError, runtime::DatabaseMeasurement};
    use cyder_domain::request_evidence::facts::MAX_TERMINAL_BYTES;
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    let input = fixture::input_with_tool(9010);
    let request_id = input
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    TerminalStore::persist(&db, input).await.unwrap();
    RequestQueryRepository::get_detail(&db, request_id.clone())
        .await
        .unwrap();
    // This one-tool fixture has a 531-byte minimum allowance for ordinary fields.
    let lengths = if db.database_url().starts_with("postgres") {
        "octet_length(d.detail_json)+octet_length(d.billing_json)+octet_length(t.detail_json)+octet_length(t.billing_json)+COALESCE(octet_length(t.upstream_reported_model),0)"
    } else {
        "length(CAST(d.detail_json AS BLOB))+length(CAST(d.billing_json AS BLOB))+length(CAST(t.detail_json AS BLOB))+length(CAST(t.billing_json AS BLOB))+COALESCE(length(CAST(t.upstream_reported_model AS BLOB)),0)"
    };
    let raw_bytes: usize = crate::support::rows(&db, &format!("SELECT CAST({lengths} AS TEXT) AS value FROM request_record_data d JOIN request_record_tool t ON t.request_record_id=d.request_record_id WHERE d.request_record_id=9010"))[0].parse().unwrap();
    let padding = MAX_TERMINAL_BYTES - raw_bytes - 531 - 1;
    let (drop_trigger, restore_trigger, spaces) = if db.database_url().starts_with("postgres") {
        (
            "DROP TRIGGER trg_request_record_data_immutable ON request_record_data",
            "CREATE TRIGGER trg_request_record_data_immutable BEFORE UPDATE OR DELETE ON request_record_data FOR EACH ROW EXECUTE FUNCTION reject_fact_mutation()",
            format!("repeat(' ',{padding})"),
        )
    } else {
        (
            "DROP TRIGGER trg_request_record_data_immutable_update",
            "CREATE TRIGGER trg_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'fact is immutable'); END",
            format!("printf('%{padding}s','')"),
        )
    };
    db.execute_transactional_fixture_batch(format!("{drop_trigger}; UPDATE request_record_data SET billing_json=billing_json||{spaces} WHERE request_record_id=9010; {restore_trigger};")).await.unwrap();
    let runtime = db.runtime();
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let error = RequestQueryRepository::get_detail(&db, request_id)
        .await
        .unwrap_err();
    assert!(
        matches!(&error, PersistenceError::DatabaseFatal(Some(message)) if message.contains("detail exceeds byte bound")),
        "{error:?}"
    );
    assert_eq!(
        measurement.snapshot().reads,
        1,
        "reject at the length-only preflight before loading either billing body"
    );
    assert_eq!(measurement.snapshot().writes, 0);
    assert!(runtime.close_and_drain().await.completed);
}

macro_rules! both {
    ($sqlite:ident, $postgres:ident, $body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let mut fixture = crate::bootstrap::Fixture::new(false);
            $body(fixture.repository().await).await;
        }
        #[tokio::test]
        #[ignore = "requires owned isolated PostgreSQL test resource; run serially"]
        async fn $postgres() {
            let mut fixture = crate::bootstrap::Fixture::new(true);
            $body(fixture.repository().await).await;
        }
    };
}
both!(
    sqlite_interrupted_output_speed,
    postgres_interrupted_output_speed,
    interrupted_speed
);
both!(
    sqlite_parent_pages_tool_batches_exact_ids_and_json_independence,
    postgres_parent_pages_tool_batches_exact_ids_and_json_independence,
    pages
);

#[path = "query/filters.rs"]
mod filters;

both!(
    sqlite_detail_preflight_includes_ordinary_reference_bytes,
    postgres_detail_preflight_includes_ordinary_reference_bytes,
    detail_preflight_counts_assembled_reference_bytes
);

async fn wide_image_totals_preserve_owner_scope_and_read_only_pages(db: TestDatabase) {
    use cyder_database::runtime::DatabaseMeasurement;
    use cyder_domain::{
        model::BillingScene,
        usage::{observation::*, owners::normalize_request_usage},
    };
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    let value = fixture::input_with_tool(9011);
    let mut observation = RequestUsageObservation::default();
    for (ordinal, role, scene, model, profile) in [
        (
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            10,
            UsageProducerProfile::OpenAiConversation,
        ),
        (
            2,
            UsageComponentRole::HostedImageTool,
            BillingScene::HostedImageTool,
            20,
            UsageProducerProfile::HostedImageTool,
        ),
    ] {
        let identity = UsageComponentIdentity::new(
            ordinal,
            role,
            scene,
            1,
            model,
            model + 1,
            "wide-image-owner",
            "upstream",
        )
        .unwrap();
        let mut component = UsageComponentObservation::new(identity, profile).unwrap();
        component
            .observe_quantity(
                UsageQuantityKey {
                    measure: UsageMeasure::Image,
                    direction: UsageDirection::Input,
                    modality: UsageModality::Image,
                    cache: UsageCache::NotApplicable,
                    purpose: UsagePurpose::ReferenceImage,
                    scope: UsageObservationScope::Component,
                },
                1_u64 << 62,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        if role == UsageComponentRole::HostedImageTool {
            component.observe_execution();
        }
        component.observe_terminal();
        observation.add_component(component).unwrap();
    }
    let usage =
        normalize_request_usage(&observation.freeze(UsageFactFinality::Final).unwrap()).unwrap();
    let input = fixture::rated_input(
        value.terminal().input().clone(),
        usage,
        value.pricing().cloned(),
    );
    let id = input
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    TerminalStore::persist(&db, input).await.unwrap();
    let before = crate::support::snapshot(&db);
    let runtime = db.runtime();
    let measurement = DatabaseMeasurement::default();
    runtime.set_test_measurement(Some(measurement.clone()));
    let summary = RequestQueryRepository::get_user_request(&db, 7, id.clone())
        .await
        .unwrap()
        .unwrap();
    let expected = "9223372036854775808";
    assert_eq!(
        summary.totals.usage.known_input_images.as_deref(),
        Some(expected)
    );
    assert_eq!(
        serde_json::to_value(&summary).unwrap()["totals"]["usage"]["known_input_images"],
        expected
    );
    let numbered = RequestQueryRepository::list_numbered(
        &db,
        RequestFilters {
            request_id: Some(id.clone()),
            ..Default::default()
        },
        1000,
        1,
        1,
    )
    .await
    .unwrap();
    assert_eq!(numbered.total, 1);
    assert_eq!(numbered.items, [summary.clone()]);
    let cursor =
        RequestQueryRepository::list_cursor(&db, RequestFilters::default(), 1000, None, None, 1)
            .await
            .unwrap();
    assert_eq!(cursor.items, [summary.clone()]);
    assert!(
        RequestQueryRepository::get_user_request(&db, 8, id.clone())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        RequestQueryRepository::get_user_detail(&db, 8, id.clone())
            .await
            .unwrap()
            .is_none()
    );
    let detail = RequestQueryRepository::get_user_detail(&db, 7, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(detail.summary, summary);
    assert_eq!(detail.tools.len(), 1);
    let inputs: u128 = std::iter::once(&detail.billing.usage)
        .chain(detail.tools.iter().map(|tool| &tool.billing.usage))
        .flat_map(|usage| usage.iter())
        .filter(|quantity| {
            quantity.measure == UsageMeasure::Image && quantity.direction == UsageDirection::Input
        })
        .map(|quantity| u128::from(quantity.quantity.unwrap().get() as u64))
        .sum();
    assert_eq!(inputs, 1_u128 << 63);
    assert_eq!(measurement.snapshot().writes, 0);
    assert_eq!(crate::support::snapshot(&db), before);
    assert!(runtime.close_and_drain().await.completed);
}

both!(
    sqlite_wide_image_totals_owned_pages_and_read_only,
    postgres_wide_image_totals_owned_pages_and_read_only,
    wide_image_totals_preserve_owner_scope_and_read_only_pages
);

#[path = "query/pricing_identity.rs"]
mod pricing_identity;

#[path = "query/personal.rs"]
mod personal;
