use super::*;
use cyder_database::catalog::CatalogRepository as Catalog;
use cyder_domain::{
    cost::{
        rate_card::*,
        rating::{request::FrozenRequestPricing, *},
    },
    enums::{ActualResponseMode, RequestRecordStatus, ResponseVisibility, UpstreamOutcome},
    model::{BillingScene, CapabilityModelDraft},
    request_evidence::facts::*,
    usage::{observation::*, owners::normalize_request_usage},
};

async fn native_saved_unit_price_quantity_and_amount_are_exact(db: TestDatabase) {
    let payload = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        None,
        PricingPayload {
            standard: Some(PriceProfile {
                tier_mode: TierMode::None,
                base: PriceBand {
                    min_basis_quantity: 0,
                    items: vec![
                        PriceItem {
                            selector: PriceSelector::RequestCount,
                            unit_price: UnitPrice::Flat { amount_picos: 10 },
                            charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                        },
                        PriceItem {
                            selector: PriceSelector::Usage {
                                key: TOKEN_INPUT_STANDARD,
                            },
                            unit_price: UnitPrice::Flat {
                                amount_picos: 3_000_000_000_000,
                            },
                            charge_trigger: None,
                        },
                        PriceItem {
                            selector: PriceSelector::Usage {
                                key: TOKEN_OUTPUT_STANDARD,
                            },
                            unit_price: UnitPrice::Flat {
                                amount_picos: 4_000_000_000_000,
                            },
                            charge_trigger: None,
                        },
                    ],
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    fixture::seed_with_pricing(&db, AccountingMode::CostOnly, false, payload.clone()).await;
    let base = fixture::input(9840, AccountingMode::CostOnly, None);
    let old = base.pricing().unwrap();
    let mut primary = old.primary().draft().clone();
    primary.card = Some(
        FrozenRateCard::try_new(
            FactId::try_new(101).unwrap(),
            MoneyCurrency::Usd,
            payload.clone(),
            1,
            None,
            100,
        )
        .unwrap(),
    );
    let context = FrozenRequestPricing::try_new(
        100,
        FrozenOwnerPricing::try_new(primary).unwrap(),
        Default::default(),
        None,
        old.fx(),
    )
    .unwrap();
    let identity = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        1,
        10,
        11,
        "native-terminal",
        "upstream",
    )
    .unwrap();
    let mut component =
        UsageComponentObservation::new(identity, UsageProducerProfile::OpenAiConversation).unwrap();
    for (key, value) in [(TOKEN_INPUT_STANDARD, 10), (TOKEN_OUTPUT_STANDARD, 2)] {
        component
            .observe_quantity(
                key,
                value,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
    }
    component.observe_terminal();
    let mut observation = RequestUsageObservation::default();
    observation.add_component(component).unwrap();
    let usage =
        normalize_request_usage(&observation.freeze(UsageFactFinality::Final).unwrap()).unwrap();
    // A self-consistent calculator result cannot substitute a different payload
    // under a committed price version, even when every saved amount reconciles.
    let mut changed_payload = payload.payload().clone();
    changed_payload.standard.as_mut().unwrap().base.items[0].unit_price =
        UnitPrice::Flat { amount_picos: 11 };
    let mut forged = context.primary().draft().clone();
    forged.card = Some(
        FrozenRateCard::try_new(
            FactId::try_new(101).unwrap(),
            MoneyCurrency::Usd,
            ValidatedPricingPayload::try_new(BillingScene::Conversation, None, changed_payload)
                .unwrap(),
            1,
            None,
            100,
        )
        .unwrap(),
    );
    let forged = FrozenRequestPricing::try_new(
        100,
        FrozenOwnerPricing::try_new(forged).unwrap(),
        Default::default(),
        None,
        context.fx(),
    )
    .unwrap();
    let forged = fixture::rated_input(base.terminal().input().clone(), usage.clone(), Some(forged));
    forged.verify_first_write().unwrap();
    let before = crate::support::snapshot(&db);
    assert!(matches!(
        TerminalStore::persist(&db, forged).await,
        Err(TerminalStoreError::HistoricalReference(_))
    ));
    assert_eq!(crate::support::snapshot(&db), before);
    let input = fixture::rated_input(
        base.terminal().input().clone(),
        usage.clone(),
        Some(context.clone()),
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
    let detail = RequestQueryRepository::get_detail(&db, id).await.unwrap();
    let request = detail.billing.request_charge.as_ref().unwrap();
    assert_eq!(
        (request.unit_amount_picos.get(), request.amount_picos.get()),
        (10, 10)
    );
    let input = detail
        .billing
        .usage
        .iter()
        .find(|quantity| {
            quantity.direction == UsageDirection::Input
                && quantity.cache_kind == UsageCache::Uncached
        })
        .unwrap();
    assert_eq!(input.quantity.unwrap().get(), 10);
    assert_eq!(
        (
            input.price.as_ref().unwrap().unit_amount_picos.get(),
            input.price.as_ref().unwrap().amount_picos.get()
        ),
        (3_000_000_000_000, 30_000_000)
    );
    let output = detail
        .billing
        .usage
        .iter()
        .find(|quantity| quantity.direction == UsageDirection::Output)
        .unwrap();
    assert_eq!(output.quantity.unwrap().get(), 2);
    assert_eq!(output.price.as_ref().unwrap().amount_picos.get(), 8_000_000);
    assert_eq!(detail.summary.data.primary_amount_picos, 38_000_010);
    assert_eq!(
        detail
            .billing
            .usage
            .iter()
            .filter_map(|q| q.price.as_ref())
            .map(|price| price.amount_picos.get())
            .sum::<i64>()
            + request.amount_picos.get(),
        38_000_010,
        "all three saved charge lines reconcile to the saved owner amount"
    );
    let wire = serde_json::to_value(&detail).unwrap();
    let input = wire["billing"]["usage"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["direction"] == "INPUT" && item["cache_kind"] == "UNCACHED")
        .unwrap();
    assert_eq!(input["price"]["unit_amount_picos"], "3000000000000");
    assert_eq!(input["price"]["amount_picos"], "30000000");
    assert_eq!(input["quantity"], "10");
    assert_eq!(crate::support::snapshot(&db), before);
    let mut unavailable = context.primary().draft().clone();
    unavailable.card = None;
    let unavailable = FrozenRequestPricing::try_new(
        100,
        FrozenOwnerPricing::try_new(unavailable).unwrap(),
        Default::default(),
        None,
        context.fx(),
    )
    .unwrap();
    let unpriced = fixture::rated_input(
        fixture::input(9844, AccountingMode::CostOnly, None)
            .terminal()
            .input()
            .clone(),
        usage,
        Some(unavailable),
    );
    let id = unpriced
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    TerminalStore::persist(&db, unpriced).await.unwrap();
    let detail = RequestQueryRepository::get_detail(&db, id).await.unwrap();
    assert_eq!(detail.summary.data.primary_pricing_status, "UNRATED");
    assert_eq!(detail.summary.data.primary_amount_picos, 0);
    assert!(!detail.billing.issues.is_empty());
    assert!(detail.billing.usage.iter().all(|q| q.price.is_none()));
    assert_eq!(
        detail
            .billing
            .usage
            .iter()
            .find(|q| q.direction == UsageDirection::Output)
            .unwrap()
            .quantity
            .unwrap()
            .get(),
        2,
        "unpriced billing retains the observed quantity"
    );
    assert!(db.runtime().close_and_drain().await.completed);
}

async fn logical_physical_primary_and_terminal_identity_stay_frozen(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::CostOnly, true).await;
    fixture::seed_tool(&db).await;
    db.execute_transactional_fixture_batch("INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(70,71,'saved-alias',0,1,1); INSERT INTO logical_model_version(id,logical_model_id,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(71,70,'saved-alias',10,TRUE,'FOLLOW_TARGET',1)").await.unwrap();
    TerminalStore::persist(
        &db,
        fixture::input_with_tools(9841, AccountingMode::CostOnly, 1),
    )
    .await
    .unwrap();
    let value = fixture::input(9842, AccountingMode::CostOnly, None);
    let mut graph = value.terminal().input().clone();
    graph.artifacts.clear();
    graph.record.logical_model_id = Some(FactId::try_new(70).unwrap());
    graph.record.logical_model_version_id = Some(FactId::try_new(71).unwrap());
    graph.record.model_id = None;
    graph.record.model_version_id = None;
    graph.record.provider_id = None;
    graph.record.provider_version_id = None;
    graph.record.provider_credential_id = None;
    graph.record.api_id = None;
    graph.record.requested_model_name = Some("saved-alias".into());
    graph.record.status = RequestRecordStatus::Cancelled;
    graph.record.visibility = ResponseVisibility::NotVisible;
    graph.record.upstream_outcome = UpstreamOutcome::NotDispatched;
    graph.record.actual_response_mode = ActualResponseMode::NotFormed;
    graph.record.upstream_http_status = None;
    graph.record.upstream_request_sent_after_ms = None;
    graph.data.first_response_body_after_ms = None;
    graph.data.first_token_after_ms = None;
    graph.data.detail_json =
        serde_json::from_value(serde_json::json!({"terminal_stage":"PRE_DISPATCH"})).unwrap();
    TerminalStore::persist(&db, fixture::rated_input(graph, Default::default(), None))
        .await
        .unwrap();
    let value = fixture::input_with_output(9843, AccountingMode::CostOnly, None, 7);
    let mut graph = value.terminal().input().clone();
    graph.record.status = RequestRecordStatus::Error;
    graph.record.visibility = ResponseVisibility::BodyStarted;
    graph.record.error_code = Some(cyder_domain::enums::ProxyErrorCode::DownstreamSendError);
    graph.record.actual_response_mode = ActualResponseMode::Streaming;
    graph.data.first_token_after_ms = Some(2);
    TerminalStore::persist(
        &db,
        TerminalRequestInput::new(
            TerminalRecord::try_new(graph).unwrap(),
            value.rated().clone(),
            value.pricing().cloned().map(Box::new),
            None,
        ),
    )
    .await
    .unwrap();

    let current = Catalog::get_model(&db, 10).await.unwrap();
    let draft = CapabilityModelDraft {
        public_name: "renamed-current-model".into(),
        upstream_model_name: "new-upstream".into(),
        is_enabled: current.current.is_enabled,
        direct_access_enabled: current.current.direct_access_enabled,
        capabilities: current.current.capabilities.clone(),
        default_image_tool_model_id: current.current.default_image_tool_model_id,
    };
    Catalog::commit_model(
        &db,
        current
            .plan_update(current.root.revision, 12, 120, draft)
            .unwrap(),
        120,
    )
    .await
    .unwrap();
    db.execute_transactional_fixture_batch("INSERT INTO logical_model_version(id,logical_model_id,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(72,70,'renamed-current-alias',10,TRUE,'FOLLOW_TARGET',120); UPDATE logical_model SET current_version_id=72,current_public_name='renamed-current-alias',revision=revision+1,updated_at=120 WHERE id=70").await.unwrap();
    let before = crate::support::snapshot(&db);
    let mut cursor = None;
    let mut items = Vec::new();
    loop {
        let page = RequestQueryRepository::list_cursor(
            &db,
            RequestFilters::default(),
            1000,
            cursor,
            None,
            1,
        )
        .await
        .unwrap();
        assert_eq!(page.total, 3);
        items.extend(page.items);
        cursor = page.next;
        if cursor.is_none() {
            break;
        }
    }
    for (index, summary) in items.iter().enumerate() {
        let numbered = RequestQueryRepository::list_numbered(
            &db,
            RequestFilters::default(),
            1000,
            index as i64 + 1,
            1,
        )
        .await
        .unwrap();
        assert_eq!(numbered.items, [summary.clone()]);
        assert_eq!(
            RequestQueryRepository::get_request(&db, summary.record.request_id.clone())
                .await
                .unwrap(),
            *summary
        );
    }
    let physical = items
        .iter()
        .find(|item| item.record.record_id == 9841)
        .unwrap();
    assert_eq!(
        physical.display.physical_model_name.as_deref(),
        Some("native-terminal")
    );
    assert_eq!(
        physical.display.upstream_model_name.as_deref(),
        Some("upstream")
    );
    assert!(physical.display.logical_model_name.is_none());
    assert_eq!(
        physical.tool_count, 1,
        "the hosted tool cannot replace the primary request identity"
    );
    let logical = items
        .iter()
        .find(|item| item.record.record_id == 9842)
        .unwrap();
    assert_eq!(
        logical.display.logical_model_name.as_deref(),
        Some("saved-alias")
    );
    assert!(
        logical.display.physical_model_name.is_none()
            && logical.display.upstream_model_name.is_none()
    );
    assert_eq!(logical.record.status, "CANCELLED");
    assert_eq!(logical.tool_count, 0);
    let cancelled = RequestQueryRepository::get_detail(&db, logical.record.request_id.clone())
        .await
        .unwrap();
    assert_eq!(cancelled.detail.terminal_stage, TerminalStage::PreDispatch);
    let failed = items
        .iter()
        .find(|item| item.record.record_id == 9843)
        .unwrap();
    assert_eq!(
        (
            failed.record.status.as_str(),
            failed.record.visibility.as_str(),
            failed.record.error_code.as_deref()
        ),
        ("ERROR", "body_started", Some("downstream_send_error"))
    );
    assert_eq!(
        RequestQueryRepository::get_detail(&db, failed.record.request_id.clone())
            .await
            .unwrap()
            .detail
            .terminal_stage,
        TerminalStage::DownstreamDelivery
    );
    assert_eq!(crate::support::snapshot(&db), before);
    assert!(db.runtime().close_and_drain().await.completed);
}

both!(
    sqlite_saved_token_unit_price_quantity_and_amount,
    postgres_saved_token_unit_price_quantity_and_amount,
    native_saved_unit_price_quantity_and_amount_are_exact
);
both!(
    sqlite_frozen_model_identity_and_terminal_boundaries,
    postgres_frozen_model_identity_and_terminal_boundaries,
    logical_physical_primary_and_terminal_identity_stay_frozen
);
