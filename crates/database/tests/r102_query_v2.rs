use std::collections::BTreeMap;

use cyder_database::{
    TestDatabase,
    catalog_v2::{CatalogV2PersistenceError, CatalogV2Repository},
    query_v2::{
        MetricIngestOutcomeV2, QueryV2Repository, RequestCursorV2, RequestListFiltersV2,
        RequestReadBoundaryV2, UsdBackfillCursorV2, UsdComponentInputV2, UsdProjectionInputV2,
        source_currency_totals,
    },
    transform_diagnostics::TransformDiagnosticsRepository,
};
use cyder_domain::{
    cost::rate_card::{
        ChargeTrigger, CurrencyCode,
        v2::{
            DaySelectorV2, PRICING_V2_SCHEMA_VERSION, PriceBandV2, PriceItemV2, PriceProfileV2,
            PriceSelectorV2, PricingPayloadV2, RateCardAggregateV2, RateCardRootV2,
            RateCardVersionV2, ScheduleWindowV2, ScheduledPricingV2, ValidatedPricingPayloadV2,
        },
    },
    enums::BillingMode,
    model::{
        BillingScene, CapabilityModelDraft, CapabilityModelRoot, CapabilityModelVersion,
        ModelCapability, ModelCapabilitySet, VersionedCapabilityModel,
    },
};

const FIXTURE_SQL: &str = include_str!("fixtures/r102_query_v2.sql");

#[tokio::test]
async fn empty_database_supports_every_dashboard_database_projection() {
    let database = TestDatabase::new_sqlite_default("r102-empty-dashboard-stats.sqlite").await;
    let overview = QueryV2Repository::system_overview(&database)
        .await
        .expect("empty configuration should still produce a system overview");
    assert_eq!(overview.provider_count, 0);
    assert_eq!(overview.model_count, 0);

    let stats = QueryV2Repository::stat_from_facts(&database, 0, 1)
        .await
        .expect("empty request facts should still produce dashboard statistics");
    assert_eq!(stats.request_count, 0);
    assert_eq!(stats.success_count, 0);
    assert_eq!(stats.error_count, 0);
    assert_eq!(stats.cancelled_count, 0);

    assert!(
        QueryV2Repository::provider_runtime(&database, 0, 1)
            .await
            .expect("empty request facts should produce an empty Provider runtime")
            .is_empty()
    );
    let diagnostics = TransformDiagnosticsRepository::global_summary(&database, 0, 1)
        .await
        .expect("empty request facts should produce an empty Transform summary");
    assert_eq!(diagnostics.scope_request_count, 0);
    assert!(
        diagnostics
            .outcomes
            .iter()
            .all(|bucket| bucket.request_count == 0)
    );
    assert!(diagnostics.top_issues.is_empty());

    let usage_facts =
        QueryV2Repository::dashboard_period_usage_facts(&database, 0, 60_000, None, None)
            .await
            .expect("empty request facts should produce zero dashboard-period usage evidence");
    assert_eq!(usage_facts.fact_count, 0);
    assert_eq!(usage_facts.complete_count, 0);
    assert_eq!(usage_facts.partial_count, 0);
    assert_eq!(usage_facts.non_final_count, 0);
    assert_eq!(usage_facts.request_count_sum, 0);
    assert_eq!(usage_facts.request_count_known, 0);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn catalog_v2_model_graph_round_trips_through_the_current_schema() {
    let database = TestDatabase::new_sqlite_default("r102-catalog-v2.sqlite").await;
    database
        .execute_batch(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at) VALUES(1,2,'p','Provider',0,1,1);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(2,1,1,'Provider',TRUE,'QUEUE',1,'OPENAI',1,'{}');
             COMMIT;",
        )
        .await
        .unwrap();
    let model = VersionedCapabilityModel {
        root: CapabilityModelRoot {
            id: 10,
            provider_id: 1,
            current_version_id: 11,
            current_public_name: "multi-capability".into(),
            revision: 0,
            deleted_at: None,
            created_at: 2,
            updated_at: 2,
        },
        current: CapabilityModelVersion {
            id: 11,
            model_id: 10,
            provider_id: 1,
            version_no: 1,
            public_name: "multi-capability".into(),
            upstream_model_name: "upstream".into(),
            is_enabled: true,
            direct_access_enabled: true,
            capabilities: ModelCapabilitySet::from_array([
                ModelCapability::Conversation,
                ModelCapability::ImageGeneration,
            ]),
            default_image_tool_model_id: None,
            created_at: 2,
        },
    };
    CatalogV2Repository::insert_model(&database, model.clone())
        .await
        .unwrap();
    assert_eq!(
        CatalogV2Repository::get_model(&database, 10).await.unwrap(),
        model
    );

    let update = model
        .plan_update(
            0,
            12,
            3,
            CapabilityModelDraft {
                public_name: "multi-capability".into(),
                upstream_model_name: "upstream-v2".into(),
                is_enabled: true,
                direct_access_enabled: true,
                capabilities: ModelCapabilitySet::from_array([
                    ModelCapability::Conversation,
                    ModelCapability::ImageGeneration,
                ]),
                default_image_tool_model_id: None,
            },
        )
        .unwrap();
    assert_eq!(
        CatalogV2Repository::commit_model(&database, update.clone(), 3)
            .await
            .unwrap(),
        Some(12)
    );
    let updated = CatalogV2Repository::get_model(&database, 10).await.unwrap();
    assert_eq!(updated.root.revision, 1);
    assert_eq!(updated.current.id, 12);
    assert_eq!(updated.current.upstream_model_name, "upstream-v2");
    assert!(matches!(
        CatalogV2Repository::commit_model(&database, update, 4).await,
        Err(CatalogV2PersistenceError::RevisionConflict)
    ));
    assert!(
        CatalogV2Repository::delete_model(&database, 10, 1, 4)
            .await
            .unwrap()
    );
    assert_eq!(
        CatalogV2Repository::get_model(&database, 10)
            .await
            .unwrap()
            .root
            .deleted_at,
        Some(4)
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn scheduled_rate_card_round_trips_when_alternate_profile_sorts_first() {
    let database = TestDatabase::new_sqlite_default("r102-scheduled-rate-card.sqlite").await;
    let profile = |amount_picos| PriceProfileV2 {
        tier_basis: None,
        base: PriceBandV2 {
            min_basis_quantity: 0,
            items: vec![PriceItemV2 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: cyder_domain::cost::rate_card::v2::UnitPriceV2::Flat {
                    amount_picos,
                    pricing_quantity: 1,
                },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: Vec::new(),
    };
    let pricing = ValidatedPricingPayloadV2::try_new(
        BillingScene::Conversation,
        PricingPayloadV2 {
            standard: None,
            scheduled: Some(ScheduledPricingV2 {
                default_profile: profile(1),
                alternate_profile: profile(2),
                timezone: "Asia/Shanghai".into(),
                windows: vec![ScheduleWindowV2 {
                    day_selector: DaySelectorV2::Weekdays,
                    start_minute: 9 * 60,
                    end_minute: 12 * 60,
                }],
            }),
        },
    )
    .unwrap();
    let aggregate = RateCardAggregateV2 {
        root: RateCardRootV2 {
            id: 100,
            name_key: "scheduled-conversation".into(),
            name: "Scheduled conversation".into(),
            description: None,
            scene: BillingScene::Conversation,
            currency_code: CurrencyCode::parse("CNY").unwrap(),
            archived_at: None,
            revision: 0,
            created_at: 1,
            updated_at: 1,
        },
        versions: vec![RateCardVersionV2 {
            id: 101,
            rate_card_id: 100,
            version_no: 1,
            effective_from: 2,
            pricing_schema_version: PRICING_V2_SCHEMA_VERSION,
            pricing_payload: pricing.canonical().to_owned(),
            payload_hash: pricing.digest(),
            cancelled_at: None,
            cancellation_reason: None,
            created_at: 1,
        }],
    };

    CatalogV2Repository::insert_rate_card(&database, aggregate.clone(), 10)
        .await
        .unwrap();
    assert_eq!(
        CatalogV2Repository::list_rate_cards(&database, 10)
            .await
            .unwrap(),
        vec![aggregate]
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn free_billing_profile_retains_only_its_scene_rate_card_binding() {
    let database = TestDatabase::new_sqlite_default("r102-free-rate-card-binding.sqlite").await;
    database
        .execute_batch(
            "BEGIN;
             INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at) VALUES(1,2,'p','Provider',0,1,1);
             INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(2,1,1,'Provider',TRUE,'QUEUE',1,'OPENAI',1,'{}');
             INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(10,1,11,'image',0,1,1);
             INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(11,10,1,1,'image','image',TRUE,TRUE,1);
             INSERT INTO model_version_capability(model_version_id,capability) VALUES(11,'IMAGE_GENERATION');
             INSERT INTO rate_card(id,name_key,name,billing_scene,currency_code,current_version_id,revision,created_at,updated_at) VALUES(100,'image-usd','Image USD','IMAGE_GENERATION','USD',101,0,1,1);
             INSERT INTO rate_card_version(id,rate_card_id,version_no,effective_from,pricing_schema_version,canonical_sha256,created_at) VALUES(101,100,1,2,2,zeroblob(32),1);
             INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES(200,10,'IMAGE_GENERATION',201,0,2,2);
             INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(201,200,10,1,'FREE',100,2);
             COMMIT;",
        )
        .await
        .unwrap();
    let profile = CatalogV2Repository::get_billing_profile(&database, 200)
        .await
        .unwrap();
    assert_eq!(profile.root.scene, BillingScene::ImageGeneration);
    assert_eq!(profile.current.mode, BillingMode::Free);
    assert_eq!(profile.current.rate_card_id, Some(100));
    assert!(profile.is_dispatch_ready());
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn request_cost_metrics_projection_and_keyset_share_one_request_cardinality() {
    let database = TestDatabase::new_sqlite_default("r102-query-v2.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    database
        .execute_batch(
            "INSERT INTO request_usage_quantity(
                 request_record_id,component_ordinal,quantity_ordinal,measure,direction,modality,
                 cache_kind,purpose,observation_scope,accounting_role,availability,quantity,source
             ) VALUES(
                 1001,0,1,'TOKEN','INPUT','TEXT','READ','STANDARD','COMPONENT',
                 'BILLABLE_LEAF','KNOWN',5,'PROVIDER_REPORTED'
             );
             UPDATE request_usage_fact SET known_token_lower_bound=15 WHERE request_record_id=1001;",
        )
        .await
        .unwrap();
    let boundary = RequestReadBoundaryV2 {
        cutoff: RequestCursorV2 {
            received_at: 120000,
            record_id: 1001,
        },
        after: None,
    };
    let first = QueryV2Repository::list_requests(&database, boundary, 2)
        .await
        .unwrap();
    assert_eq!(
        first
            .items
            .iter()
            .map(|row| row.record_id)
            .collect::<Vec<_>>(),
        [1001, 1002]
    );
    assert_eq!(first.items[0].request_count, 1);
    assert_eq!(first.items[0].api_key_name, "operator-key");
    assert_eq!(first.items[0].total_duration_ms, 10);
    assert_eq!(first.items[0].first_response_body_after_ms, Some(4));
    assert_eq!(first.items[0].first_token_after_ms, Some(6));
    assert_eq!(first.items[0].known_input_tokens, Some(15));
    assert_eq!(first.items[0].known_cache_read_input_tokens, Some(5));
    assert_eq!(first.items[0].known_output_tokens, None);
    assert_eq!(first.items[0].known_token_lower_bound, Some(15));
    assert_eq!(first.items[0].unknown_usage_count, 1);
    assert_eq!(first.items[1].known_output_images, Some(1));
    assert_eq!(first.items[0].cost.component_count, 2);
    assert_eq!(first.items[0].cost.unknown_component_count, 1);
    assert_eq!(first.items[0].cost.single_source_currency, None);
    assert_eq!(first.items[0].cost.known_source_amount_picos, None);

    let second = QueryV2Repository::list_requests(
        &database,
        RequestReadBoundaryV2 {
            after: first.next,
            ..boundary
        },
        2,
    )
    .await
    .unwrap();
    assert_eq!(
        second
            .items
            .iter()
            .map(|row| row.record_id)
            .collect::<Vec<_>>(),
        [1003]
    );

    let components = QueryV2Repository::load_cost_components(&database, 1001)
        .await
        .unwrap();
    assert_eq!(components.len(), 2);
    assert_eq!(
        source_currency_totals(&components),
        BTreeMap::from([("USD".to_string(), 100)])
    );

    let upper = UsdBackfillCursorV2 {
        created_at: 120010,
        request_record_id: 1001,
    };
    assert_eq!(
        QueryV2Repository::scan_usd_backfill(&database, upper, None, 10)
            .await
            .unwrap()
            .len(),
        2
    );
    let usd = UsdProjectionInputV2 {
        request_record_id: 1001,
        source_coverage: "PARTIAL".into(),
        usd_amount_picos: Some(100),
        input_fingerprint: vec![1; 32],
        canonical_sha256: vec![2; 32],
        capture_source: "BACKFILL".into(),
        created_at: 121000,
        components: vec![
            UsdComponentInputV2 {
                component_ordinal: 0,
                source_currency_code: Some("USD".into()),
                source_amount_picos: Some(100),
                fx_rate_fact_id: None,
                fx_numerator: Some(1),
                fx_denominator: Some(1),
                usd_amount_picos: Some(100),
                missing_reason: None,
            },
            UsdComponentInputV2 {
                component_ordinal: 1,
                source_currency_code: Some("EUR".into()),
                source_amount_picos: None,
                fx_rate_fact_id: None,
                fx_numerator: None,
                fx_denominator: None,
                usd_amount_picos: None,
                missing_reason: Some("SOURCE_AMOUNT_UNKNOWN".into()),
            },
        ],
    };
    assert_eq!(
        QueryV2Repository::persist_usd_projection(&database, usd.clone())
            .await
            .unwrap(),
        MetricIngestOutcomeV2::Inserted
    );
    assert_eq!(
        QueryV2Repository::persist_usd_projection(&database, usd)
            .await
            .unwrap(),
        MetricIngestOutcomeV2::Existing
    );
    assert_eq!(
        QueryV2Repository::scan_usd_backfill(&database, upper, None, 10)
            .await
            .unwrap()
            .iter()
            .map(|v| v.request_record_id)
            .collect::<Vec<_>>(),
        [1002]
    );

    QueryV2Repository::rebuild_analysis_request(&database, 1001, 7, 122000)
        .await
        .unwrap();
    for id in [1001, 1002, 1003] {
        assert_eq!(
            QueryV2Repository::ingest_metrics(&database, id, 123000)
                .await
                .unwrap(),
            MetricIngestOutcomeV2::Inserted
        );
    }
    assert_eq!(
        QueryV2Repository::ingest_metrics(&database, 1001, 123001)
            .await
            .unwrap(),
        MetricIngestOutcomeV2::Existing
    );
    assert_eq!(
        QueryV2Repository::stat_from_facts(&database, 0, 180000)
            .await
            .unwrap(),
        QueryV2Repository::stat_from_metrics(&database, 0, 180000)
            .await
            .unwrap()
    );

    let mutation = database
        .execute_batch("UPDATE cost_usd_fact SET usd_amount_picos=999 WHERE request_record_id=1001")
        .await;
    assert!(
        mutation.is_err(),
        "USD facts are append-only and must not mutate credit or history"
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn dashboard_period_queries_preserve_filters_usage_cost_and_top_dimensions() {
    let database = TestDatabase::new_sqlite_default("r102-dashboard-period.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();

    let requests = QueryV2Repository::dashboard_period_request_minutes(
        &database,
        0,
        200_000,
        Some(1),
        Some(50),
    )
    .await
    .unwrap();
    assert_eq!(requests.iter().map(|row| row.request_count).sum::<i64>(), 2);
    assert_eq!(requests.iter().map(|row| row.success_count).sum::<i64>(), 1);
    assert_eq!(requests.iter().map(|row| row.error_count).sum::<i64>(), 1);

    let usage =
        QueryV2Repository::dashboard_period_usage_minutes(&database, 0, 200_000, Some(1), Some(50))
            .await
            .unwrap();
    assert!(usage.iter().any(|row| {
        row.measure == "TOKEN" && row.direction == "INPUT" && row.known_quantity_sum == 10
    }));
    assert!(usage.iter().any(|row| {
        row.measure == "IMAGE"
            && row.direction == "OUTPUT"
            && row.known_quantity_sum == 1
            && row.unknown_count == 0
    }));

    let costs =
        QueryV2Repository::dashboard_period_cost_minutes(&database, 0, 200_000, Some(1), Some(50))
            .await
            .unwrap();
    assert!(
        costs
            .iter()
            .any(|row| row.currency_code == "USD" && row.amount_picos == 100)
    );
    assert!(
        costs
            .iter()
            .any(|row| row.currency_code == "EUR" && row.amount_picos == 200)
    );

    let facts =
        QueryV2Repository::dashboard_period_usage_facts(&database, 0, 200_000, Some(1), Some(50))
            .await
            .unwrap();
    assert_eq!(facts.fact_count, 2);
    assert_eq!(facts.complete_count, 1);
    assert_eq!(facts.partial_count, 1);

    let top_requests =
        QueryV2Repository::dashboard_period_top_requests(&database, 0, 200_000, Some(1), Some(50))
            .await
            .unwrap();
    assert!(
        top_requests
            .iter()
            .any(|row| row.model_id == 10 && row.value == 1)
    );

    let top_tokens =
        QueryV2Repository::dashboard_period_top_tokens(&database, 0, 200_000, Some(1), Some(50))
            .await
            .unwrap();
    assert!(
        top_tokens
            .iter()
            .any(|row| row.model_id == 10 && row.value == 10)
    );

    let top_costs =
        QueryV2Repository::dashboard_period_top_costs(&database, 0, 200_000, Some(1), Some(50))
            .await
            .unwrap();
    assert!(top_costs.iter().any(|row| {
        row.model_id == 10 && row.currency_code == "USD" && row.amount_picos == 100
    }));

    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn numbered_request_list_applies_current_filters_and_stable_snapshot_paging() {
    let database = TestDatabase::new_sqlite_default("r102-request-numbered-page.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    database
        .execute_batch(
            "UPDATE request_record SET client_request_id='client-1001' WHERE record_id=1001;
             INSERT INTO request_channel_api_snapshot(
                 request_record_id,provider_id,provider_version_id,channel_type,api_id,
                 request_contract,rules_version,selection_reason,provider_credential_id,
                 credential_form,credential_key_prefix,credential_key_last4,
                 actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,
                 actual_upstream_url_original_bytes
             ) VALUES(
                 1001,1,2,'OPENAI','chat_completions','OPENAI_CHAT',3,'PROTOCOL_MATCH',60,
                 'API_KEY','sk-test','1234','POST','https://provider.example/v1/chat/completions',FALSE,48
             );
             INSERT INTO request_transform_segment_projection(request_record_id,segment,highest_outcome)
             VALUES(1001,'REQUEST','LOSSY');
             INSERT INTO request_transform_issue_projection(
                 request_record_id,segment,issue_ordinal,outcome,action,reason_code,failure_origin,occurrence_count
             ) VALUES(1001,'REQUEST',0,'LOSSY','DROP','UNSUPPORTED_CONTENT','DOWNSTREAM_INPUT',1);",
        )
        .await
        .unwrap();

    let first = QueryV2Repository::list_requests_numbered(
        &database,
        RequestListFiltersV2::default(),
        200_000,
        1,
        1,
    )
    .await
    .unwrap();
    assert_eq!(first.total, 3);
    assert_eq!(first.items[0].record_id, 1001);

    let second = QueryV2Repository::list_requests_numbered(
        &database,
        RequestListFiltersV2::default(),
        first.snapshot_at,
        2,
        1,
    )
    .await
    .unwrap();
    assert_eq!(second.total, 3);
    assert_eq!(second.items[0].record_id, 1002);

    let identity_filtered = QueryV2Repository::list_requests_numbered(
        &database,
        RequestListFiltersV2 {
            client_request_id: Some("client-1001".into()),
            api_key_id: Some(50),
            provider_id: Some(1),
            model_id: Some(10),
            channel_type: Some("OPENAI".into()),
            api_id: Some("chat_completions".into()),
            provider_credential_id: Some(60),
            requested_model_namespace: Some("PHYSICAL".into()),
            requested_model_variant: Some("BASE".into()),
            operation: Some("CONVERSATION".into()),
            status: Some("SUCCESS".into()),
            downstream_protocol: Some("OPENAI".into()),
            visibility: Some("body_started".into()),
            received_at_from: Some(119_500),
            received_at_to: Some(120_500),
            total_duration_ms_min: Some(5),
            total_duration_ms_max: Some(15),
            known_token_lower_bound_min: Some(5),
            known_token_lower_bound_max: Some(15),
            ..Default::default()
        },
        200_000,
        1,
        50,
    )
    .await
    .unwrap();
    assert_eq!(identity_filtered.total, 1);
    assert_eq!(identity_filtered.items[0].record_id, 1001);

    let transform_filtered = QueryV2Repository::list_requests_numbered(
        &database,
        RequestListFiltersV2 {
            transform_segment: Some("REQUEST".into()),
            transform_outcome: Some("LOSSY".into()),
            transform_issue_outcome: Some("LOSSY".into()),
            transform_action: Some("DROP".into()),
            transform_reason_code: Some("UNSUPPORTED_CONTENT".into()),
            transform_failure_origin: Some("DOWNSTREAM_INPUT".into()),
            ..Default::default()
        },
        200_000,
        1,
        50,
    )
    .await
    .unwrap();
    assert_eq!(transform_filtered.total, 1);
    assert_eq!(transform_filtered.items[0].record_id, 1001);

    let stable = QueryV2Repository::list_requests_numbered(
        &database,
        RequestListFiltersV2::default(),
        119_500,
        1,
        50,
    )
    .await
    .unwrap();
    assert_eq!(stable.total, 2);
    assert_eq!(
        stable
            .items
            .iter()
            .map(|item| item.record_id)
            .collect::<Vec<_>>(),
        [1002, 1003]
    );

    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn request_cost_lines_expose_the_rate_card_unit_price_and_amount() {
    let database = TestDatabase::new_sqlite_default("r102-request-cost-lines.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    database
        .execute_batch(
            "BEGIN;
             INSERT INTO cost_line(request_record_id,component_ordinal,line_ordinal,selector_kind,measure,direction,modality,cache_kind,purpose,observation_scope,quantity,pricing_quantity,unit_amount_picos,amount_picos,unit_price_source,image_result_id)
             VALUES
             (1001,0,0,'REQUEST_COUNT',NULL,NULL,NULL,NULL,NULL,NULL,1,1,2000000000,2000000000,'RATE_CARD',NULL),
             (1001,0,1,'USAGE','TOKEN','INPUT','TEXT','UNCACHED','STANDARD','COMPONENT',10,1000000,3000000000000,30000000,'RATE_CARD',NULL),
             (1002,0,0,'USAGE','IMAGE','OUTPUT','IMAGE','NOT_APPLICABLE','FINAL_IMAGE','COMPONENT',1,1,40000000000,40000000000,'RATE_CARD','openai:img-1');
             COMMIT;",
        )
        .await
        .unwrap();

    let lines = QueryV2Repository::load_cost_lines(&database, 1001)
        .await
        .unwrap();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].selector_kind, "REQUEST_COUNT");
    assert_eq!(lines[0].measure, None);
    assert_eq!(lines[0].quantity, 1);
    assert_eq!(lines[0].pricing_quantity, 1);
    assert_eq!(lines[0].unit_amount_picos, 2_000_000_000);
    assert_eq!(lines[0].amount_picos, 2_000_000_000);
    assert_eq!(lines[1].selector_kind, "USAGE");
    assert_eq!(lines[1].measure.as_deref(), Some("TOKEN"));
    assert_eq!(lines[1].cache_kind.as_deref(), Some("UNCACHED"));
    assert_eq!(lines[1].observation_scope.as_deref(), Some("COMPONENT"));
    assert_eq!(lines[1].pricing_quantity, 1_000_000);
    assert_eq!(lines[1].unit_amount_picos, 3_000_000_000_000);
    assert_eq!(lines[1].amount_picos, 30_000_000);
    assert_eq!(lines[1].unit_price_source, "RATE_CARD");

    let image_lines = QueryV2Repository::load_cost_lines(&database, 1002)
        .await
        .unwrap();
    assert_eq!(image_lines.len(), 1);
    assert_eq!(
        image_lines[0].image_result_id.as_deref(),
        Some("openai:img-1")
    );

    assert!(
        QueryV2Repository::load_cost_lines(&database, 1003)
            .await
            .unwrap()
            .is_empty()
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn request_summary_reports_logical_physical_and_upstream_model_identity() {
    let database = TestDatabase::new_sqlite_default("r102-request-model-identity.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    database
        .execute_batch(
            "BEGIN;
             INSERT INTO logical_model (
                id, current_version_id, current_public_name, description,
                revision, deleted_at, created_at, updated_at
             ) VALUES (70, 71, 'primary-alias', NULL, 0, NULL, 1, 1);
             INSERT INTO logical_model_version (
                id, logical_model_id, version_no, public_name, target_model_id,
                is_enabled, capability_policy, created_at
             ) VALUES (71, 70, 1, 'primary-alias', 10, TRUE, 'FOLLOW_TARGET', 1);
             UPDATE request_record
                SET logical_model_id=70, logical_model_version_id=71,
                    requested_model_name='primary-alias',
                    requested_model_namespace='LOGICAL'
              WHERE record_id=1003;
             COMMIT;",
        )
        .await
        .unwrap();

    let logical =
        QueryV2Repository::get_request(&database, "00000000-0000-0000-0000-000000001003".into())
            .await
            .unwrap();
    assert_eq!(logical.logical_model_name.as_deref(), Some("primary-alias"));
    assert_eq!(logical.physical_model_name, None);
    assert_eq!(logical.upstream_model_name, None);

    let physical =
        QueryV2Repository::get_request(&database, "00000000-0000-0000-0000-000000001001".into())
            .await
            .unwrap();
    assert_eq!(physical.logical_model_name, None);
    assert_eq!(physical.physical_model_name.as_deref(), Some("primary"));
    assert_eq!(
        physical.upstream_model_name.as_deref(),
        Some("primary-upstream")
    );

    let cursor_page = QueryV2Repository::list_requests(
        &database,
        RequestReadBoundaryV2 {
            cutoff: RequestCursorV2 {
                received_at: 200_000,
                record_id: i64::MAX,
            },
            after: None,
        },
        50,
    )
    .await
    .unwrap();
    let cursor_row = cursor_page
        .items
        .iter()
        .find(|item| item.record_id == 1003)
        .expect("the logical request should stay in the cursor page");
    assert_eq!(
        cursor_row.logical_model_name.as_deref(),
        Some("primary-alias")
    );

    let numbered = QueryV2Repository::list_requests_numbered(
        &database,
        RequestListFiltersV2::default(),
        200_000,
        1,
        50,
    )
    .await
    .unwrap();
    let numbered_row = numbered
        .items
        .iter()
        .find(|item| item.record_id == 1001)
        .expect("the physical request should stay in the numbered page");
    assert_eq!(numbered_row.logical_model_name, None);
    assert_eq!(numbered_row.physical_model_name.as_deref(), Some("primary"));
    assert_eq!(
        numbered_row.upstream_model_name.as_deref(),
        Some("primary-upstream")
    );
    let primary_component_only = numbered
        .items
        .iter()
        .find(|item| item.record_id == 1002)
        .expect("the image request should stay in the numbered page");
    assert_eq!(
        primary_component_only.physical_model_name.as_deref(),
        Some("image-tool"),
        "the request identity must use the PRIMARY execution component only"
    );

    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres17_query_v2_aggregates_decode_as_i64_across_operator_projections() {
    const POSTGRES_DATABASE: &str = "cyder_r102_schema";
    const POSTGRES_USER: &str = "postgres";

    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must select the dedicated PostgreSQL database");
    TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    let database = TestDatabase::new_postgres(&database_url).await;
    database
        .execute_batch(FIXTURE_SQL.replace("X'", "'\\x"))
        .await
        .expect("PostgreSQL should accept the shared R10.2 evidence fixture");

    let request_id = "00000000-0000-0000-0000-000000001001".to_string();
    let request = QueryV2Repository::get_request(&database, request_id)
        .await
        .expect("request detail aggregate should decode PostgreSQL SUM(BIGINT)");
    assert_eq!(request.known_input_tokens, Some(10));

    let cursor_page = QueryV2Repository::list_requests(
        &database,
        RequestReadBoundaryV2 {
            cutoff: RequestCursorV2 {
                received_at: 200_000,
                record_id: i64::MAX,
            },
            after: None,
        },
        50,
    )
    .await
    .expect("cursor request list should decode PostgreSQL SUM(BIGINT)");
    assert_eq!(cursor_page.items.len(), 3);

    let numbered = QueryV2Repository::list_requests_numbered(
        &database,
        RequestListFiltersV2::default(),
        200_000,
        1,
        50,
    )
    .await
    .expect("numbered request list should decode PostgreSQL SUM(BIGINT)");
    assert_eq!(numbered.total, 3);
    assert_eq!(numbered.items[0].known_input_tokens, Some(10));

    let usage = QueryV2Repository::usage_metrics(&database, 0, 200_000)
        .await
        .expect("usage metrics should decode PostgreSQL SUM(BIGINT)");
    assert!(usage.iter().any(|row| row.known_quantity_sum == 10));
    let period_requests =
        QueryV2Repository::dashboard_period_request_minutes(&database, 0, 200_000, None, None)
            .await
            .expect("dashboard request series should load on PostgreSQL");
    assert_eq!(
        period_requests
            .iter()
            .map(|row| row.request_count)
            .sum::<i64>(),
        3
    );
    let period_usage =
        QueryV2Repository::dashboard_period_usage_minutes(&database, 0, 200_000, None, None)
            .await
            .expect("dashboard usage should decode PostgreSQL SUM(BIGINT)");
    assert!(period_usage.iter().any(|row| row.known_quantity_sum == 10));
    assert!(
        !QueryV2Repository::dashboard_period_cost_minutes(&database, 0, 200_000, None, None)
            .await
            .expect("dashboard cost series should load on PostgreSQL")
            .is_empty()
    );
    let usage_facts =
        QueryV2Repository::dashboard_period_usage_facts(&database, 0, 200_000, None, None)
            .await
            .expect("dashboard facts should decode PostgreSQL SUM(BIGINT)");
    assert_eq!(usage_facts.request_count_sum, 2);
    assert!(
        !QueryV2Repository::dashboard_period_top_requests(&database, 0, 200_000, None, None)
            .await
            .expect("dashboard top requests should load on PostgreSQL")
            .is_empty()
    );
    let top_tokens =
        QueryV2Repository::dashboard_period_top_tokens(&database, 0, 200_000, None, None)
            .await
            .expect("dashboard top tokens should decode PostgreSQL SUM(BIGINT)");
    assert!(top_tokens.iter().any(|row| row.value == 10));
    assert!(
        !QueryV2Repository::dashboard_period_top_costs(&database, 0, 200_000, None, None)
            .await
            .expect("dashboard top costs should load on PostgreSQL")
            .is_empty()
    );

    let quota = QueryV2Repository::list_current_api_key_quota_rollups(&database, 120_010)
        .await
        .expect("API key quota rollups should decode PostgreSQL SUM(BIGINT)");
    assert!(
        quota
            .iter()
            .any(|row| row.api_key_id == 50 && row.known_token_lower_bound == 10)
    );

    assert_eq!(
        QueryV2Repository::ingest_metrics(&database, 1001, 123_000)
            .await
            .expect("metric ingestion should assign PostgreSQL aggregates to BIGINT columns"),
        MetricIngestOutcomeV2::Inserted
    );
    let metric_stats = QueryV2Repository::stat_from_metrics(&database, 0, 180_000)
        .await
        .expect("metric statistics should decode PostgreSQL SUM(BIGINT)");
    assert_eq!(metric_stats.request_count, 1);

    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn usd_projection_resolves_pricing_time_fx_and_freezes_missing_fx() {
    let converted = TestDatabase::new_sqlite_default("r102-query-v2-usd-fx.sqlite").await;
    converted.execute_batch(FIXTURE_SQL).await.unwrap();
    converted
        .execute_batch(
            "BEGIN;
             INSERT INTO fx_rate_observation(
                 id,kind,provider,provider_date,published_at,observed_at,
                 server_local_date,idempotency_sha256,raw_sha256,manual_reason
             ) VALUES(
                 2001,'MANUAL',NULL,NULL,NULL,118000,'2026-09-20',
                 X'1111111111111111111111111111111111111111111111111111111111111111',
                 NULL,'R10.2 USD projection fixture'
             );
             INSERT INTO fx_rate_fact(
                 id,observation_id,ordinal,base_currency,quote_currency,
                 rate_numerator,rate_denominator,derivation,
                 parent_fact_id_a,parent_fact_id_b,effective_at
             ) VALUES(2002,2001,0,'EUR','USD',2,1,'DIRECT',NULL,NULL,118000);
             COMMIT;",
        )
        .await
        .unwrap();

    assert_eq!(
        QueryV2Repository::ensure_usd_projection(&converted, 1002, 121000)
            .await
            .unwrap(),
        MetricIngestOutcomeV2::Inserted
    );
    let components = QueryV2Repository::load_cost_components(&converted, 1002)
        .await
        .unwrap();
    assert_eq!(components[0].source_amount_picos, Some(200));
    assert_eq!(components[0].usd_amount_picos, Some(400));
    converted.runtime().close_and_drain().await;

    let missing = TestDatabase::new_sqlite_default("r102-query-v2-usd-missing.sqlite").await;
    missing.execute_batch(FIXTURE_SQL).await.unwrap();
    assert_eq!(
        QueryV2Repository::ensure_usd_projection(&missing, 1002, 121000)
            .await
            .unwrap(),
        MetricIngestOutcomeV2::Inserted
    );
    assert_eq!(
        QueryV2Repository::load_cost_components(&missing, 1002)
            .await
            .unwrap()[0]
            .usd_amount_picos,
        None
    );

    missing
        .execute_batch(
            "BEGIN;
             INSERT INTO fx_rate_observation(
                 id,kind,provider,provider_date,published_at,observed_at,
                 server_local_date,idempotency_sha256,raw_sha256,manual_reason
             ) VALUES(
                 2011,'MANUAL',NULL,NULL,NULL,118000,'2026-09-20',
                 X'2222222222222222222222222222222222222222222222222222222222222222',
                 NULL,'R10.2 immutable missing-FX fixture'
             );
             INSERT INTO fx_rate_fact(
                 id,observation_id,ordinal,base_currency,quote_currency,
                 rate_numerator,rate_denominator,derivation,
                 parent_fact_id_a,parent_fact_id_b,effective_at
             ) VALUES(2012,2011,0,'EUR','USD',2,1,'DIRECT',NULL,NULL,118000);
             COMMIT;",
        )
        .await
        .unwrap();
    assert!(
        QueryV2Repository::ensure_usd_projection(&missing, 1002, 122000)
            .await
            .is_err(),
        "a newly available FX fact must not rewrite immutable USD evidence"
    );
    assert_eq!(
        QueryV2Repository::load_cost_components(&missing, 1002)
            .await
            .unwrap()[0]
            .usd_amount_picos,
        None
    );
    missing.runtime().close_and_drain().await;
}

#[tokio::test]
async fn wallet_usd_uses_actual_debit_and_keeps_request_cardinality() {
    let database = TestDatabase::new_sqlite_default("r102-wallet-usd-kind.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    database.execute_batch("BEGIN;
        INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at)
        VALUES(70,50,'USD','OPEN',0,1,1);
        INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at)
        VALUES(1001,2,50,70,'SETTLED','USD',50,FALSE,120010);
        INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,account_currency_code,converted_amount_picos)
        VALUES(1001,0,'USD',100,'USD',50);
        INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at)
        VALUES(71,70,'COST_DEBIT',-50,1001,120010);
        COMMIT;").await.unwrap();
    assert_eq!(
        QueryV2Repository::ensure_usd_projection(&database, 1001, 121000)
            .await
            .unwrap(),
        MetricIngestOutcomeV2::Inserted
    );
    let valuation = QueryV2Repository::load_usd_projection(&database, 1001, "VALUATION")
        .await
        .unwrap()
        .unwrap();
    let wallet = QueryV2Repository::load_usd_projection(&database, 1001, "WALLET_DEBIT")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(valuation.schema_version, 3);
    assert_eq!(wallet.schema_version, 3);
    assert_eq!(
        valuation.components[0].usd_amount_picos.as_deref(),
        Some("100")
    );
    assert_eq!(wallet.usd_amount_picos.as_deref(), Some("50"));
    assert_eq!(wallet.components.len(), 1);
    assert_eq!(
        wallet.components[0].source_amount_picos.as_deref(),
        Some("50")
    );
    assert_eq!(
        QueryV2Repository::ensure_usd_projection(&database, 1001, 121001)
            .await
            .unwrap(),
        MetricIngestOutcomeV2::Existing
    );
    assert_eq!(
        QueryV2Repository::load_cost_components(&database, 1001)
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        QueryV2Repository::get_request(&database, "00000000-0000-0000-0000-000000001001".into())
            .await
            .unwrap()
            .record_id,
        1001
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn wallet_usd_distinguishes_settled_zero_from_missing_debit() {
    let database = TestDatabase::new_sqlite_default("r102-wallet-usd-zero.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    database.execute_batch("BEGIN;
        INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at)
        VALUES(70,50,'CNY','OPEN',0,1,1);
        INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at)
        VALUES(1001,2,50,70,'SETTLED','CNY',0,FALSE,120010),
              (1002,2,50,70,'SETTLED','CNY',20,FALSE,119020);
        INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,account_currency_code,converted_amount_picos)
        VALUES(1001,0,'USD',100,'CNY',0),(1002,0,'EUR',200,'CNY',20);
        COMMIT;").await.unwrap();
    QueryV2Repository::ensure_usd_projection(&database, 1001, 121000)
        .await
        .unwrap();
    QueryV2Repository::ensure_usd_projection(&database, 1002, 121000)
        .await
        .unwrap();
    let zero = QueryV2Repository::load_usd_projection(&database, 1001, "WALLET_DEBIT")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(zero.source_coverage, "COMPLETE");
    assert_eq!(zero.usd_amount_picos.as_deref(), Some("0"));
    assert_eq!(zero.components[0].usd_amount_picos.as_deref(), Some("0"));
    assert!(
        QueryV2Repository::load_usd_projection(&database, 1002, "WALLET_DEBIT")
            .await
            .unwrap()
            .is_none()
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn wallet_usd_missing_fx_is_frozen_and_backfill_appends_beside_v2() {
    let database = TestDatabase::new_sqlite_default("r102-wallet-usd-history.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    let legacy = UsdProjectionInputV2 {
        request_record_id: 1001,
        source_coverage: "PARTIAL".into(),
        usd_amount_picos: None,
        input_fingerprint: vec![3; 32],
        canonical_sha256: vec![4; 32],
        capture_source: "BACKFILL".into(),
        created_at: 120010,
        components: vec![UsdComponentInputV2 {
            component_ordinal: 0,
            source_currency_code: Some("USD".into()),
            source_amount_picos: Some(100),
            fx_rate_fact_id: None,
            fx_numerator: Some(1),
            fx_denominator: Some(1),
            usd_amount_picos: Some(100),
            missing_reason: None,
        }],
    };
    QueryV2Repository::persist_usd_projection(&database, legacy)
        .await
        .unwrap();
    database.execute_batch("BEGIN;
        INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at)
        VALUES(70,50,'CNY','OPEN',0,1,1);
        INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at)
        VALUES(1001,2,50,70,'SETTLED','CNY',50,FALSE,120010);
        INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,account_currency_code,converted_amount_picos)
        VALUES(1001,0,'USD',100,'CNY',50);
        INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at)
        VALUES(71,70,'COST_DEBIT',-50,1001,120010);
        COMMIT;").await.unwrap();
    let upper = QueryV2Repository::usd_backfill_upper_bound(&database)
        .await
        .unwrap()
        .unwrap();
    assert!(
        QueryV2Repository::scan_usd_backfill(&database, upper, None, 10)
            .await
            .unwrap()
            .iter()
            .any(|row| row.request_record_id == 1001)
    );
    assert_eq!(
        QueryV2Repository::ensure_missing_usd_projections(&database, 1001, 121000)
            .await
            .unwrap(),
        MetricIngestOutcomeV2::Inserted
    );
    let valuation = QueryV2Repository::load_usd_projection(&database, 1001, "VALUATION")
        .await
        .unwrap()
        .unwrap();
    let wallet = QueryV2Repository::load_usd_projection(&database, 1001, "WALLET_DEBIT")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(valuation.schema_version, 2);
    assert_eq!(
        valuation.components[0].usd_amount_picos.as_deref(),
        Some("100")
    );
    assert_eq!(wallet.schema_version, 3);
    assert_eq!(wallet.source_coverage, "UNAVAILABLE");
    assert_eq!(
        wallet.components[0].missing_reason.as_deref(),
        Some("USD_FX_UNAVAILABLE")
    );
    database.execute_batch("BEGIN;
        INSERT INTO fx_rate_observation(id,kind,provider,provider_date,published_at,observed_at,server_local_date,idempotency_sha256,raw_sha256,manual_reason)
        VALUES(2001,'MANUAL',NULL,NULL,NULL,118000,'2026-09-20',X'1111111111111111111111111111111111111111111111111111111111111111',NULL,'wallet USD immutable FX');
        INSERT INTO fx_rate_fact(id,observation_id,ordinal,base_currency,quote_currency,rate_numerator,rate_denominator,derivation,parent_fact_id_a,parent_fact_id_b,effective_at)
        VALUES(2002,2001,0,'CNY','USD',2,1,'DIRECT',NULL,NULL,118000);
        COMMIT;").await.unwrap();
    assert!(
        QueryV2Repository::ensure_usd_projection(&database, 1001, 122000)
            .await
            .is_err()
    );
    assert_eq!(
        QueryV2Repository::ensure_missing_usd_projections(&database, 1001, 122000)
            .await
            .unwrap(),
        MetricIngestOutcomeV2::Existing
    );
    assert_eq!(
        QueryV2Repository::load_usd_projection(&database, 1001, "WALLET_DEBIT")
            .await
            .unwrap()
            .unwrap()
            .usd_amount_picos,
        None
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn wallet_usd_rejects_settlement_that_does_not_reconcile_to_ledger() {
    let database = TestDatabase::new_sqlite_default("r102-wallet-usd-mismatch.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    database.execute_batch("BEGIN;
        INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at)
        VALUES(70,50,'USD','OPEN',0,1,1);
        INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at)
        VALUES(1001,2,50,70,'SETTLED','USD',50,FALSE,120010);
        INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,account_currency_code,converted_amount_picos)
        VALUES(1001,0,'USD',100,'USD',50);
        INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at)
        VALUES(71,70,'COST_DEBIT',-60,1001,120010);
        COMMIT;").await.unwrap();
    assert!(
        QueryV2Repository::ensure_usd_projection(&database, 1001, 121000)
            .await
            .is_err()
    );
    assert!(
        QueryV2Repository::load_usd_projection(&database, 1001, "WALLET_DEBIT")
            .await
            .unwrap()
            .is_none()
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_r102_schema"]
async fn postgres17_wallet_usd_uses_ledger_and_preserves_component_count() {
    const POSTGRES_DATABASE: &str = "cyder_r102_schema";
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&database_url).await;
    database
        .execute_batch(FIXTURE_SQL.replace("X'", "'\\x"))
        .await
        .unwrap();
    database.execute_batch("BEGIN;
        INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at)
        VALUES(70,50,'USD','OPEN',0,1,1);
        INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at)
        VALUES(1001,2,50,70,'SETTLED','USD',50,FALSE,120010);
        INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,account_currency_code,converted_amount_picos)
        VALUES(1001,0,'USD',100,'USD',50);
        INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at)
        VALUES(71,70,'COST_DEBIT',-50,1001,120010);
        COMMIT;").await.unwrap();
    assert_eq!(
        QueryV2Repository::ensure_usd_projection(&database, 1001, 121000)
            .await
            .unwrap(),
        MetricIngestOutcomeV2::Inserted
    );
    let wallet = QueryV2Repository::load_usd_projection(&database, 1001, "WALLET_DEBIT")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(wallet.usd_amount_picos.as_deref(), Some("50"));
    assert_eq!(
        wallet.components[0].source_amount_picos.as_deref(),
        Some("50")
    );
    assert_eq!(
        QueryV2Repository::load_cost_components(&database, 1001)
            .await
            .unwrap()
            .len(),
        2
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn manager_request_projection_preserves_terminal_outcome_boundaries() {
    let database = TestDatabase::new_sqlite_default("r102-query-v2-terminal-states.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    database
        .execute_batch(
            "INSERT INTO request_record(
                 record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,
                 operation,downstream_protocol,requested_model_name,requested_model_namespace,
                 requested_model_variant,status,terminal_stage,visibility,error_code,
                 received_at,persisted_at,total_duration_ms,evidence_schema_version,
                 evidence_content_sha256,canonical_request_sha256
             ) VALUES
             (1004,'00000000-0000-0000-0000-000000001004',50,51,52,
              'CONVERSATION','OPENAI','primary','PHYSICAL','BASE','ERROR',
              'DOWNSTREAM_DELIVERY','body_started','downstream_send_error',
              117000,117010,10,17,X'04',X'14'),
             (1005,'00000000-0000-0000-0000-000000001005',50,51,52,
              'IMAGE_GENERATION','OPENAI','image-tool','PHYSICAL','BASE','ERROR',
              'PRE_DISPATCH','not_visible','capability_not_supported_error',
              116000,116005,5,17,X'05',X'15');",
        )
        .await
        .unwrap();

    let success =
        QueryV2Repository::get_request(&database, "00000000-0000-0000-0000-000000001001".into())
            .await
            .unwrap();
    assert_eq!(
        (success.status.as_str(), success.terminal_stage.as_str()),
        ("SUCCESS", "DOWNSTREAM_DELIVERY")
    );
    assert_eq!(success.cost.component_count, 2);

    let cancelled =
        QueryV2Repository::get_request(&database, "00000000-0000-0000-0000-000000001003".into())
            .await
            .unwrap();
    assert_eq!(
        (cancelled.status.as_str(), cancelled.terminal_stage.as_str()),
        ("CANCELLED", "PRE_DISPATCH")
    );
    assert_eq!(cancelled.cost.component_count, 0);

    let delivery_failed =
        QueryV2Repository::get_request(&database, "00000000-0000-0000-0000-000000001004".into())
            .await
            .unwrap();
    assert_eq!(
        (
            delivery_failed.status.as_str(),
            delivery_failed.terminal_stage.as_str()
        ),
        ("ERROR", "DOWNSTREAM_DELIVERY")
    );
    assert_eq!(delivery_failed.visibility, "body_started");
    assert_eq!(
        delivery_failed.error_code.as_deref(),
        Some("downstream_send_error")
    );

    let rejected =
        QueryV2Repository::get_request(&database, "00000000-0000-0000-0000-000000001005".into())
            .await
            .unwrap();
    assert_eq!(
        (rejected.status.as_str(), rejected.terminal_stage.as_str()),
        ("ERROR", "PRE_DISPATCH")
    );
    assert_eq!(rejected.cost.component_count, 0);
    assert_eq!(
        rejected.error_code.as_deref(),
        Some("capability_not_supported_error")
    );
    database.runtime().close_and_drain().await;
}
