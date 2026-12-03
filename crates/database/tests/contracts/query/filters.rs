use super::*;
use cyder_database::error::PersistenceError;
use cyder_domain::request_evidence::facts::*;
use fixture::{input, seed};

fn request(record: i64) -> cyder_domain::request_evidence::RequestRecordId {
    cyder_domain::request_evidence::RequestRecordId::parse(
        uuid::Uuid::from_u128(record as u128).to_string(),
    )
    .unwrap()
}
use cyder_database::catalog::CatalogRepository;
use cyder_domain::{cost::pricing_adjustment::PricingAdjustment, statistics::operations::*};

async fn write(
    db: &TestDatabase,
    value: TerminalRequestInput,
    owner: bool,
    direct: bool,
    diagnostic: bool,
) {
    let mut graph = value.terminal().input().clone();
    if owner {
        graph.record.user_id = FactId::try_new(8).unwrap();
        graph.record.api_key_id = Some(FactId::try_new(60).unwrap());
        graph.record.api_key_credential_id = Some(FactId::try_new(62).unwrap());
    }
    if direct {
        graph.record.requested_model_name = Some("openai/gpt-4o-mini-fast".into());
        graph.record.resolved_patch_suffix = Some("fast".into());
        graph.record.client_request_id = Some("quoted' OR 1=1 --".into());
    }
    graph.record.request_source = if diagnostic {
        RequestSource::AdminDiagnostic
    } else {
        RequestSource::Standard
    };
    TerminalStore::persist(
        db,
        TerminalRequestInput::new(
            TerminalRecord::try_new(graph).unwrap(),
            value.rated().clone(),
            value.pricing().cloned().map(Box::new),
            None,
        ),
    )
    .await
    .unwrap();
}
async fn model_variants(db: TestDatabase) {
    seed(&db, AccountingMode::CostOnly, false).await;
    for (record, name, suffix) in [
        (10100, Some("openai/gpt-4o-mini"), None),
        (10101, Some("openai/gpt-4o-mini-fast"), Some("fast")),
        (10102, Some("chat"), None),
        (10103, Some("chat-fast"), Some("fast")),
        (10104, Some("chat/fast"), Some("fast")),
        (10105, None, None),
    ] {
        let value = input(record, AccountingMode::CostOnly, None);
        let mut graph = value.terminal().input().clone();
        graph.record.requested_model_name = name.map(str::to_owned);
        graph.record.resolved_patch_suffix = suffix.map(str::to_owned);
        write(
            &db,
            TerminalRequestInput::new(
                TerminalRecord::try_new(graph).unwrap(),
                value.rated().clone(),
                value.pricing().cloned().map(Box::new),
                None,
            ),
            false,
            false,
            false,
        )
        .await;
    }
    for (variant, namespace, expected) in [
        ("BASE", None, vec![10102, 10100]),
        ("SUFFIX", None, vec![10103, 10101]),
        ("UNKNOWN", None, vec![10105, 10104]),
        ("SUFFIX", Some("DIRECT"), vec![10101]),
        ("SUFFIX", Some("LOGICAL"), vec![10103]),
    ] {
        let filters = RequestFilters {
            requested_model_variant: Some(variant.into()),
            requested_model_namespace: namespace.map(str::to_owned),
            ..Default::default()
        };
        let mut cursor = None;
        for (offset, record) in expected.iter().enumerate() {
            let page = RequestQueryRepository::list_numbered(
                &db,
                filters.clone(),
                110,
                offset as i64 + 1,
                1,
            )
            .await
            .unwrap();
            assert_eq!(page.total, expected.len() as i64, "{variant} {namespace:?}");
            assert_eq!(page.items.len(), 1);
            assert_eq!(page.items[0].record.record_id, *record);
            let page =
                RequestQueryRepository::list_cursor(&db, filters.clone(), 110, cursor, None, 1)
                    .await
                    .unwrap();
            assert_eq!(page.total, expected.len() as i64, "{variant} {namespace:?}");
            assert_eq!(page.items.len(), 1);
            assert_eq!(page.items[0].record.record_id, *record);
            cursor = page.next;
            assert_eq!(cursor.is_some(), offset + 1 < expected.len());
        }
        let page =
            RequestQueryRepository::list_numbered(&db, filters, 110, expected.len() as i64 + 1, 1)
                .await
                .unwrap();
        assert_eq!(page.total, expected.len() as i64);
        assert!(page.items.is_empty());
    }
    db.runtime().close_and_drain().await;
}
async fn pagination(db: TestDatabase) {
    seed(&db, AccountingMode::CostOnly, false).await;
    db.execute_transactional_fixture_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(8,'native-reader','Other native reader',TRUE,0,1,1,'user','$argon2id$native-reader-synthetic-verifier','00000000-0000-4000-8000-000000000002',1); INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(60,8,'other-key',TRUE,0,1,1); INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(62,60,'other-synthetic-hash','other-mask',1)").await.unwrap();
    CatalogRepository::insert_adjustment(
        &db,
        PricingAdjustment {
            id: 310,
            model_id: 10,
            name: "Read multiplier".into(),
            description: None,
            factor_permille: 2000,
            starts_at: 80,
            ends_at: 200,
            stopped_at: None,
            created_at: 1,
        },
    )
    .await
    .unwrap();
    write(
        &db,
        input(10010, AccountingMode::CostOnly, None),
        false,
        false,
        false,
    )
    .await;
    write(
        &db,
        fixture::input_with_output(10011, AccountingMode::CostOnly, None, 9_007_199_254_740_999),
        false,
        false,
        false,
    )
    .await;
    write(
        &db,
        input(10012, AccountingMode::CostOnly, Some((310, 2000))),
        false,
        true,
        false,
    )
    .await;
    write(
        &db,
        input(10013, AccountingMode::CostOnly, None),
        false,
        false,
        true,
    )
    .await;
    write(
        &db,
        input(10014, AccountingMode::CostOnly, None),
        true,
        false,
        false,
    )
    .await;
    for user in [7, 8] {
        let options = RequestQueryRepository::user_filter_options(&db, user, String::new(), 1, 0)
            .await
            .unwrap();
        assert_eq!(options.total, 1);
        assert_eq!(options.items.len(), 1);
        assert_eq!(options.items[0].id, 10);
        assert_eq!(options.items[0].kind, "PHYSICAL");
        let page = RequestQueryRepository::user_filter_options(&db, user, String::new(), 1, 1)
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert!(page.items.is_empty());
    }
    assert_eq!(
        RequestQueryRepository::user_filter_options(&db, 999, String::new(), 100, 0)
            .await
            .unwrap()
            .total,
        0
    );
    assert_eq!(
        RequestQueryRepository::user_filter_options(&db, 7, "no-match' OR 1=1 --".into(), 100, 0)
            .await
            .unwrap()
            .total,
        0
    );
    assert!(
        RequestQueryRepository::user_filter_options(&db, 0, String::new(), 100, 0)
            .await
            .is_err()
    );
    let all = RequestQueryRepository::list_numbered(&db, RequestFilters::default(), 110, 1, 2)
        .await
        .unwrap();
    assert_eq!(all.total, 5);
    assert_eq!(
        all.items
            .iter()
            .map(|r| r.record.record_id)
            .collect::<Vec<_>>(),
        vec![10014, 10013]
    );
    let second = RequestQueryRepository::list_numbered(&db, RequestFilters::default(), 110, 2, 2)
        .await
        .unwrap();
    assert_eq!(second.total, 5);
    assert_eq!(
        second
            .items
            .iter()
            .map(|r| r.record.record_id)
            .collect::<Vec<_>>(),
        vec![10012, 10011]
    );
    let last = RequestQueryRepository::list_numbered(&db, RequestFilters::default(), 110, 9, 2)
        .await
        .unwrap();
    assert_eq!(last.total, 5);
    assert!(last.items.is_empty());
    let filters = RequestFilters {
        user_id: Some(7),
        ..Default::default()
    };
    let first = RequestQueryRepository::list_cursor(&db, filters.clone(), 110, None, None, 2)
        .await
        .unwrap();
    assert_eq!(first.total, 4);
    assert_eq!(first.items[0].record.record_id, 10013);
    let second = RequestQueryRepository::list_cursor(&db, filters, 110, first.next, None, 2)
        .await
        .unwrap();
    assert_eq!(second.total, 4);
    assert_eq!(
        second
            .items
            .iter()
            .map(|r| r.record.record_id)
            .collect::<Vec<_>>(),
        vec![10011, 10010]
    );
    assert!(second.next.is_none());
    assert_eq!(
        RequestQueryRepository::list_numbered(&db, RequestFilters::default(), 109, 1, 100)
            .await
            .unwrap()
            .total,
        0,
        "persisted_at participates in snapshot exclusion"
    );
    for (filters, expected) in [
        (
            RequestFilters {
                user_id: Some(7),
                has_pricing_adjustment: Some(true),
                ..Default::default()
            },
            vec![10012],
        ),
        (
            RequestFilters {
                client_request_id: Some("quoted' OR 1=1 --".into()),
                ..Default::default()
            },
            vec![10012],
        ),
        (
            RequestFilters {
                requested_model_namespace: Some("DIRECT".into()),
                requested_model_variant: Some("SUFFIX".into()),
                ..Default::default()
            },
            vec![10012],
        ),
        (
            RequestFilters {
                request_source: Some("ADMIN_DIAGNOSTIC".into()),
                channel_type: Some("DEEPSEEK".into()),
                api_id: Some("chat_completions".into()),
                provider_credential_id: Some(3),
                ..Default::default()
            },
            vec![10013],
        ),
        (
            RequestFilters {
                request_id: Some(request(10011).as_str().to_owned()),
                ..Default::default()
            },
            vec![10011],
        ),
        (
            RequestFilters {
                money_metric: OperationsMoneyMetric::WalletDebit,
                has_tool: Some(false),
                ..Default::default()
            },
            vec![10014, 10013, 10012, 10011, 10010],
        ),
        (
            RequestFilters {
                money_metric: OperationsMoneyMetric::Cost,
                has_pricing_adjustment: Some(true),
                ..Default::default()
            },
            vec![10012],
        ),
        (
            RequestFilters {
                received_at_to: Some(100),
                ..Default::default()
            },
            vec![],
        ),
    ] {
        let page = RequestQueryRepository::list_numbered(&db, filters, 110, 1, 1)
            .await
            .unwrap();
        assert_eq!(page.total, expected.len() as i64);
        assert_eq!(
            page.items
                .iter()
                .map(|r| r.record.record_id)
                .collect::<Vec<_>>(),
            expected.into_iter().take(1).collect::<Vec<_>>(),
            "all predicates must run before LIMIT"
        );
    }
    let id = request(10011).as_str().to_owned();
    let summary = RequestQueryRepository::get_request(&db, id.clone())
        .await
        .unwrap();
    let wire = serde_json::to_value(&summary).unwrap();
    assert_eq!(
        wire["totals"]["usage"]["known_output_tokens"],
        "9007199254740999"
    );
    assert_eq!(wire["record_id"], "10011");
    assert_eq!(wire["totals"]["wallet_amount_picos"], "0");
    assert!(wire.get("detail").is_none() && wire.get("billing").is_none());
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
    let history = detail.history.primary.as_ref().unwrap();
    assert_eq!(history.billing_profile_version_id.get(), 31);
    assert_eq!(history.rate_card_version_id.unwrap().get(), 101);
    assert_eq!(history.accounting_mode, AccountingMode::CostOnly);
    assert_eq!(
        detail
            .billing
            .usage
            .iter()
            .find(|q| q.direction == cyder_domain::usage::observation::UsageDirection::Output)
            .unwrap()
            .quantity
            .unwrap()
            .get(),
        9_007_199_254_740_999
    );
    assert_eq!(
        detail.summary.display.api_key_mask.as_deref(),
        Some("synthetic-key")
    );
    let rotated = cyder_database::user::UserKeyRepository::rotate_credential_for_user(
        &db,
        7,
        50,
        0,
        &cyder_database::api_key::ApiKeyIssuance::new(53, "native-query-new-synthetic-key", None),
        120,
    )
    .await
    .unwrap();
    assert_eq!(rotated.credential_id, 53);
    db.execute_batch("UPDATE api_key SET name='Renamed key',revision=2,updated_at=121,is_enabled=FALSE WHERE id=50").await.unwrap();
    let historical = RequestQueryRepository::get_request(&db, request(10011).as_str().to_owned())
        .await
        .unwrap();
    assert_eq!(
        historical.display.api_key_mask.as_deref(),
        Some("synthetic-key"),
        "the actual old credential generation stays visible after rotation"
    );
    assert_eq!(
        historical.display.api_key_name.as_deref(),
        Some("Renamed key")
    );
    assert_eq!(historical.record.api_key_credential_id, Some(52));
    db.runtime().close_and_drain().await;
}

fn selection(view: OperationsView, model: i64, primary: Option<i64>) -> OperationsSelection {
    OperationsSelection {
        view,
        grouping: OperationsGrouping::Physical,
        money_metric: OperationsMoneyMetric::Valuation,
        filters: OperationsFilters {
            physical_model_id: Some(model),
            primary_model_id: primary,
            ..Default::default()
        },
    }
}
async fn tools(db: TestDatabase) {
    seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    write(
        &db,
        input(10020, AccountingMode::WalletAndCost, None),
        false,
        false,
        false,
    )
    .await;
    write(&db, fixture::input_with_tool(10021), false, false, false).await;
    for (filters, total) in [
        (
            RequestFilters {
                has_tool: Some(true),
                tool_model_id: Some(20),
                ..Default::default()
            },
            1,
        ),
        (
            RequestFilters {
                operations: Some(selection(OperationsView::Component, 20, Some(10))),
                ..Default::default()
            },
            1,
        ),
        (
            RequestFilters {
                operations: Some(selection(OperationsView::Request, 20, Some(10))),
                ..Default::default()
            },
            0,
        ),
        (
            RequestFilters {
                operations: Some(selection(OperationsView::Component, 20, Some(999))),
                ..Default::default()
            },
            0,
        ),
        (
            RequestFilters {
                operations: Some(selection(OperationsView::Component, 20, None)),
                group: Some(OperationsGroup::Physical(20)),
                ..Default::default()
            },
            1,
        ),
    ] {
        let page = RequestQueryRepository::list_numbered(&db, filters, 110, 1, 1)
            .await
            .unwrap();
        assert_eq!(page.total, total);
        assert_eq!(page.items.len(), total as usize);
        if let Some(row) = page.items.first() {
            assert_eq!(row.record.record_id, 10021);
        }
    }
    let detail = RequestQueryRepository::get_detail(&db, request(10021).as_str().to_owned())
        .await
        .unwrap();
    assert_eq!(detail.summary.data.primary_amount_picos, 10);
    assert_eq!(detail.summary.totals.wallet_amount_picos.get(), 11);
    assert_eq!(detail.tools[0].summary.model_version_id, Some(21));
    assert_eq!(detail.tools[0].summary.usd_amount_picos, 1);
    assert_eq!(
        detail.tools[0].summary.model_name.as_deref(),
        Some("native-tool")
    );
    assert_eq!(
        detail.history.primary.as_ref().unwrap().accounting_mode,
        AccountingMode::WalletAndCost
    );
    assert_eq!(
        detail.history.tools[0]
            .owner
            .as_ref()
            .unwrap()
            .rate_card_version_id
            .unwrap()
            .get(),
        201
    );
    assert_eq!(
        detail.history.tools[0].owner.as_ref().unwrap().currency,
        Some(MoneyCurrency::Cny)
    );
    assert_eq!(detail.history.fx.len(), 1);
    assert_eq!(detail.history.fx[0].id(), 500);
    assert_eq!(detail.history.fx[0].candidate().ratio().numerator(), 7);
    let (drop_trigger, restore_trigger) = if db.database_url().starts_with("postgres") {
        (
            "DROP TRIGGER trg_credit_transaction_immutable ON credit_transaction",
            "CREATE TRIGGER trg_credit_transaction_immutable BEFORE UPDATE OR DELETE ON credit_transaction FOR EACH ROW EXECUTE FUNCTION reject_fact_mutation()",
        )
    } else {
        (
            "DROP TRIGGER trg_credit_transaction_immutable_update",
            "CREATE TRIGGER trg_credit_transaction_immutable_update BEFORE UPDATE ON credit_transaction BEGIN SELECT RAISE(ABORT,'fact is immutable'); END",
        )
    };
    db.execute_transactional_fixture_batch(format!("{drop_trigger}; UPDATE credit_transaction SET amount_picos=-12 WHERE request_record_id=10021; {restore_trigger};")).await.unwrap();
    assert!(
        matches!(
            RequestQueryRepository::get_request(&db, request(10021).as_str().to_owned()).await,
            Err(PersistenceError::DatabaseFatal(_))
        ),
        "a mismatched actual debit cannot be displayed as a pending projection"
    );
    db.execute_transactional_fixture_batch(format!("{drop_trigger}; UPDATE credit_transaction SET amount_picos=-11 WHERE request_record_id=10021; {restore_trigger};")).await.unwrap();
    assert_eq!(
        detail.billing.request_charge.unwrap().amount_picos.get(),
        10
    );
    let tool = &detail.tools[0];
    assert_eq!(tool.summary.pricing_currency_code.as_deref(), Some("CNY"));
    assert_eq!(tool.summary.wallet_amount_picos, 1);
    assert_eq!(tool.billing.images.len(), 1);
    assert!(tool.billing.images[0].spec.is_none());
    assert!(tool.billing.images[0].price.is_none());
    assert_eq!(
        tool.billing
            .usage
            .iter()
            .find(|q| q.measure == cyder_domain::usage::observation::UsageMeasure::Image)
            .unwrap()
            .price
            .as_ref()
            .unwrap()
            .amount_picos
            .get(),
        7
    );
    db.runtime().close_and_drain().await;
}

async fn json_boundaries(db: TestDatabase) {
    seed(&db, AccountingMode::CostOnly, false).await;
    let original = input(10030, AccountingMode::CostOnly, None);
    write(&db, original.clone(), false, false, false).await;
    let request = request(10030).as_str().to_owned();
    let stored = RequestQueryRepository::get_detail(&db, request.clone())
        .await
        .unwrap();
    assert_eq!(
        stored.billing,
        original.terminal().input().data.billing_json
    );
    for (field, payload) in [
        (
            "detail_json",
            r#"{"terminal_stage":"DOWNSTREAM_DELIVERY","unexpected":true}"#,
        ),
        ("billing_json", r#"{"pricing_at":100,"pricing_at":100}"#),
        ("billing_json", r#"{"usage":[["TOKEN"]]}"#),
    ] {
        let restore = if field == "detail_json" {
            original.terminal().detail_json()
        } else {
            original.terminal().billing_json()
        };
        mutate_json(&db, field, payload).await;
        let page = RequestQueryRepository::list_numbered(&db, RequestFilters::default(), 110, 1, 1)
            .await
            .unwrap();
        assert_eq!(page.total, 1, "ordinary lists do not decode detailed JSON");
        assert!(
            matches!(
                RequestQueryRepository::get_detail(&db, request.clone()).await,
                Err(PersistenceError::DatabaseFatal(_))
            ),
            "closed details reject corruption: {field}"
        );
        mutate_json(&db, field, &restore).await;
        assert_eq!(
            RequestQueryRepository::get_detail(&db, request.clone())
                .await
                .unwrap(),
            stored
        );
    }
    for (field, from, to) in [("billing_profile_version_id", "31", "999")] {
        let original_json = original.terminal().billing_json();
        let changed = original_json.replace(
            &format!("\"{field}\":\"{from}\""),
            &format!("\"{field}\":\"{to}\""),
        );
        assert_ne!(changed, original_json);
        mutate_json(&db, "billing_json", &changed).await;
        assert!(
            matches!(
                RequestQueryRepository::get_detail(&db, request.clone()).await,
                Err(PersistenceError::DatabaseFatal(_))
            ),
            "missing immutable {field} cannot use today's selected version"
        );
        mutate_json(&db, "billing_json", &original_json).await;
    }
    for field in ["rate_card_version_id", "pricing_adjustment_id"] {
        let mut old_body: serde_json::Value =
            serde_json::from_str(&original.terminal().billing_json()).unwrap();
        old_body[field] = serde_json::json!("101");
        mutate_json(&db, "billing_json", &old_body.to_string()).await;
        assert!(
            matches!(
                RequestQueryRepository::get_detail(&db, request.clone()).await,
                Err(PersistenceError::DatabaseFatal(_))
            ),
            "stored reference key {field} is rejected despite valid ordinary columns"
        );
        mutate_json(&db, "billing_json", &original.terminal().billing_json()).await;
    }
    fixture::seed_tool(&db).await;
    mutate_json(&db, "rate_card_version_id", "201").await;
    assert!(
        matches!(
            RequestQueryRepository::get_detail(&db, request.clone()).await,
            Err(PersistenceError::DatabaseFatal(_))
        ),
        "ordinary card reference must belong to the frozen profile"
    );
    mutate_json(&db, "rate_card_version_id", "101").await;
    // Saved owner P/W/U remain authoritative even when retained unit-price
    // metadata cannot reproduce them. Reading never runs the old price verifier.
    let mut metadata: serde_json::Value =
        serde_json::from_str(&original.terminal().billing_json()).unwrap();
    metadata["request_charge"]["unit_amount_picos"] = serde_json::json!("999");
    metadata["request_charge"]["amount_picos"] = serde_json::json!("777");
    mutate_json(&db, "billing_json", &metadata.to_string()).await;
    let saved = RequestQueryRepository::get_detail(&db, request.clone())
        .await
        .unwrap();
    assert_eq!(saved.summary, stored.summary);
    assert_eq!(saved.summary.data.primary_amount_picos, 10);
    assert_eq!(
        saved.billing.request_charge.unwrap().amount_picos.get(),
        777
    );
    mutate_json(&db, "billing_json", &original.terminal().billing_json()).await;
    db.runtime().close_and_drain().await;
}
async fn mutate_json(db: &TestDatabase, field: &str, payload: &str) {
    assert!(matches!(
        field,
        "detail_json" | "billing_json" | "rate_card_version_id"
    ));
    let (drop, restore) = if db.database_url().starts_with("postgres") {
        (
            "DROP TRIGGER trg_request_record_data_immutable ON request_record_data",
            "CREATE TRIGGER trg_request_record_data_immutable BEFORE UPDATE OR DELETE ON request_record_data FOR EACH ROW EXECUTE FUNCTION reject_fact_mutation()",
        )
    } else {
        (
            "DROP TRIGGER trg_request_record_data_immutable_update",
            "CREATE TRIGGER trg_request_record_data_immutable_update BEFORE UPDATE ON request_record_data BEGIN SELECT RAISE(ABORT,'fact is immutable'); END",
        )
    };
    // An owned corruption fixture, never a product repair or disabled check.
    // SQL object/JSON validity constraints and every other protection stay on.
    db.execute_transactional_fixture_batch(format!("{drop}; UPDATE request_record_data SET {field}='{}' WHERE request_record_id=10030; {restore};",payload.replace('\'',"''"))).await.unwrap();
}

both!(
    sqlite_pagination_filters_exact_strings_and_user_ownership,
    postgres_pagination_filters_exact_strings_and_user_ownership,
    pagination
);
both!(
    sqlite_tool_filters_currency_and_exact_ledger,
    postgres_tool_filters_currency_and_exact_ledger,
    tools
);
both!(
    sqlite_lazy_lists_strict_detail_and_column_associations,
    postgres_lazy_lists_strict_detail_and_column_associations,
    json_boundaries
);
both!(
    sqlite_model_variant_filters,
    postgres_model_variant_filters,
    model_variants
);
