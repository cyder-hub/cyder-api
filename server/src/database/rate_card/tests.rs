use super::*;
use crate::{
    database::{
        TestDatabase,
        provider::{NewProvider, NewUpstreamSource},
        rate_card::lifecycle::RateCardLifecycleRepository,
        runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
    },
    domain::cost::rate_card::{
        MAX_TIERS, MAX_TOU_WINDOWS, MULTIPLIER_SCALE, validate_card_metadata,
    },
    schema::enum_def::{ProviderApiKeyMode, UpstreamProfileType},
};

const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
const POSTGRES_DATABASE: &str = "cyder_r73_migration_test";
const POSTGRES_USER: &str = "postgres";

fn create_input(id: i64, draft_id: i64, name: &str, timestamp: i64) -> CreateEmptyRateCardInput {
    CreateEmptyRateCardInput {
        rate_card_id: id,
        draft_version_id: draft_id,
        metadata: validate_card_metadata(name, Some(format!("description {id}"))).unwrap(),
        model_kind: ModelKind::Embedding,
        currency: CurrencyCode::parse(if name.contains("USD") { "USD" } else { "CNY" }).unwrap(),
        created_at: timestamp,
    }
}

async fn insert_rate_card_bindings(database: &DatabaseRuntime, bindings: &[(i64, i64)]) {
    let statements = bindings
        .iter()
        .map(|(model_id, rate_card_id)| {
            format!(
                "INSERT INTO model_rate_card_binding (
                        model_id, rate_card_id, revision, created_at, updated_at
                     ) VALUES ({model_id}, {rate_card_id}, 0, 1, 1)"
            )
        })
        .collect::<Vec<_>>();
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    for statement in statements {
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query(statement),
                            &mut **conn,
                        )
                        .await
                        .map_err(crate::database::error::PersistenceError::from)?;
                    }
                    Ok(())
                })
            })
        })
        .await
        .unwrap();
}

async fn seed_binding_cleanup_provider(
    runtime: &DatabaseRuntime,
    provider_id: i64,
    source_id: i64,
    provider_key: &str,
) {
    crate::database::provider::ProviderRepository::create(
        runtime,
        &NewProvider {
            id: provider_id,
            provider_key: provider_key.to_string(),
            name: provider_key.to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: source_id,
            provider_id,
            profile_type: UpstreamProfileType::Openai,
            base_url: format!("https://{provider_key}.example/v1"),
            use_proxy: false,
            is_enabled: true,
            is_default: true,
            created_at: 1,
            updated_at: 1,
            ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
        },
    )
    .await
    .unwrap();
}

async fn assert_rate_card_binding_cleanup_contract(database: &TestDatabase) {
    let runtime = database.runtime();
    RateCardLifecycleRepository::create_empty(
        runtime.as_ref(),
        create_input(60_001, 61_001, "Cleanup shared", 1),
    )
    .await
    .unwrap();
    RateCardLifecycleRepository::create_empty(
        runtime.as_ref(),
        create_input(60_002, 61_002, "Cleanup unrelated", 1),
    )
    .await
    .unwrap();
    seed_binding_cleanup_provider(&runtime, 62_001, 62_101, "cleanup-one").await;
    seed_binding_cleanup_provider(&runtime, 62_002, 62_102, "cleanup-two").await;
    let model_1 = crate::database::model::ModelRepository::create(
        &runtime,
        62_001,
        "cleanup-1a",
        None,
        ModelKind::Embedding,
        crate::schema::enum_def::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    let model_2 = crate::database::model::ModelRepository::create(
        &runtime,
        62_001,
        "cleanup-1b",
        None,
        ModelKind::Embedding,
        crate::schema::enum_def::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    let model_3 = crate::database::model::ModelRepository::create(
        &runtime,
        62_002,
        "cleanup-2a",
        None,
        ModelKind::Embedding,
        crate::schema::enum_def::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    let model_4 = crate::database::model::ModelRepository::create(
        &runtime,
        62_002,
        "cleanup-2b",
        None,
        ModelKind::Embedding,
        crate::schema::enum_def::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    insert_rate_card_bindings(
        &runtime,
        &[
            (model_1.id, 60_001),
            (model_2.id, 60_001),
            (model_3.id, 60_001),
            (model_4.id, 60_002),
        ],
    )
    .await;

    crate::database::provider::UpstreamSourceRepository::delete(&runtime, 62_101, 62_001)
        .await
        .unwrap();
    assert_eq!(
        RateCardRepository::load_bindings_for_models(&runtime, &[model_1.id])
            .await
            .unwrap()[&model_1.id]
            .rate_card_id,
        60_001,
        "Source deletion must not alter Rate Card binding"
    );

    let model_result =
        crate::database::model::ModelRepository::delete_with_dependents(&runtime, model_1.id)
            .await
            .unwrap();
    assert_eq!(model_result.updated, 1);
    assert_eq!(model_result.affected_rate_card_ids, vec![60_001]);
    let after_model = RateCardRepository::load_bindings_for_models(
        &runtime,
        &[model_1.id, model_2.id, model_3.id, model_4.id],
    )
    .await
    .unwrap();
    assert!(!after_model.contains_key(&model_1.id));
    assert_eq!(after_model.len(), 3);

    let provider_result =
        crate::database::provider::ProviderRepository::delete_with_dependents(&runtime, 62_001)
            .await
            .unwrap();
    assert_eq!(provider_result.updated, 1);
    assert_eq!(provider_result.affected_rate_card_ids, vec![60_001]);
    assert_eq!(
        provider_result
            .affected_models
            .iter()
            .map(|model| model.id)
            .collect::<Vec<_>>(),
        vec![model_1.id, model_2.id]
    );
    let after_provider = RateCardRepository::load_bindings_for_models(
        &runtime,
        &[model_1.id, model_2.id, model_3.id, model_4.id],
    )
    .await
    .unwrap();
    assert!(!after_provider.contains_key(&model_1.id));
    assert!(!after_provider.contains_key(&model_2.id));
    assert_eq!(after_provider[&model_3.id].rate_card_id, 60_001);
    assert_eq!(after_provider[&model_4.id].rate_card_id, 60_002);
    assert!(
        crate::database::model::ModelRepository::get_by_id(&runtime, model_2.id)
            .await
            .is_err()
    );
    assert!(
        crate::database::model::ModelRepository::get_by_id(&runtime, model_3.id)
            .await
            .is_ok()
    );

    let missing_model =
        crate::database::model::ModelRepository::delete_with_dependents(&runtime, i64::MAX)
            .await
            .unwrap();
    assert_eq!(missing_model.updated, 0);
    assert!(missing_model.affected_rate_card_ids.is_empty());
    let missing_provider =
        crate::database::provider::ProviderRepository::delete_with_dependents(&runtime, i64::MAX)
            .await
            .unwrap();
    assert_eq!(missing_provider.updated, 0);
    assert!(missing_provider.affected_models.is_empty());
    assert!(missing_provider.affected_rate_card_ids.is_empty());
}

#[tokio::test]
async fn repository_creates_card_and_empty_draft_atomically() {
    let database = TestDatabase::new_sqlite_default("rate-card-create.sqlite").await;
    let runtime = database.runtime();
    RateCardLifecycleRepository::create_empty(
        runtime.as_ref(),
        create_input(1001, 2001, "Shared Embedding", 10),
    )
    .await
    .unwrap();
    let aggregate = RateCardRepository::load(runtime.as_ref(), 1001)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(aggregate.card.id, 1001);
    assert_eq!(aggregate.card.name_key, "shared embedding");
    assert_eq!(aggregate.card.state, CardState::Active);
    let draft = aggregate.draft().unwrap();
    assert_eq!(draft.id, 2001);
    assert_eq!(draft.version_number.get(), 1);
    assert!(draft.bands.is_empty());
    assert!(aggregate.timeline().next().is_none());
}

#[tokio::test]
async fn repository_eager_loads_deterministic_aggregate_and_published_snapshot() {
    let database = TestDatabase::new_sqlite_default("rate-card-aggregate.sqlite").await;
    let runtime = database.runtime();
    RateCardLifecycleRepository::create_empty(
        runtime.as_ref(),
        create_input(1101, 2101, "Snapshot", 10),
    )
    .await
    .unwrap();
    database
        .execute_sqlite_batch(
            "UPDATE rate_card_version
                 SET state = 'PUBLISHED', effective_from = 100, updated_at = 20
                 WHERE id = 2101;
                 INSERT INTO rate_card_price_band VALUES (3102, 2101, 1000, 20, 20);
                 INSERT INTO rate_card_price_band VALUES (3101, 2101, 0, 20, 20);
                 INSERT INTO rate_card_price_item VALUES
                    (4102, 3102, 'token.uncached_input', 80, 1000, NULL, 20, 20),
                    (4101, 3101, 'token.uncached_input', 100, 1000, NULL, 20, 20);
                 INSERT INTO rate_card_tou_window VALUES
                    (5102, 2101, 2, 60, 120, 2000000, 20, 20),
                    (5101, 2101, 1, 60, 120, 1000000, 20, 20);",
        )
        .await
        .unwrap();

    let aggregate = RateCardRepository::load(runtime.as_ref(), 1101)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(aggregate.versions.len(), 1);
    assert_eq!(aggregate.versions[0].bands[0].min_total_input_tokens, 0);
    assert_eq!(aggregate.versions[0].bands[1].min_total_input_tokens, 1000);
    assert_eq!(aggregate.versions[0].tou_windows[0].weekday, 1);

    let snapshot = RateCardRepository::load_published_snapshot(runtime.as_ref(), 2101)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(snapshot.rate_card_id(), 1101);
    assert_eq!(snapshot.effective_from(), 100);
    assert_eq!(snapshot.config().config().tiers.len(), 1);
}

#[tokio::test]
async fn list_filters_and_pages_with_stable_updated_id_order() {
    let database = TestDatabase::new_sqlite_default("rate-card-list.sqlite").await;
    let runtime = database.runtime();
    for (id, name, timestamp) in [
        (1201, "Alpha USD", 10),
        (1202, "Alpha CNY older", 20),
        (1203, "Alpha CNY newer", 20),
        (1204, "Beta CNY", 30),
    ] {
        RateCardLifecycleRepository::create_empty(
            runtime.as_ref(),
            create_input(id, id + 1000, name, timestamp),
        )
        .await
        .unwrap();
    }
    database
        .execute_sqlite_batch("UPDATE rate_card SET state = 'ARCHIVED' WHERE id = 1204;")
        .await
        .unwrap();

    let page = RateCardRepository::list(
        runtime.as_ref(),
        RateCardListFilter {
            name: Some("alpha".into()),
            model_kind: Some(ModelKind::Embedding),
            currency: Some(CurrencyCode::parse("CNY").unwrap()),
            state: Some(CardState::Active),
            offset: 0,
            limit: 1,
            ..RateCardListFilter::default()
        },
        1_000,
    )
    .await
    .unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].card.id, 1203);

    let second = RateCardRepository::list(
        runtime.as_ref(),
        RateCardListFilter {
            name: Some("alpha".into()),
            currency: Some(CurrencyCode::parse("CNY").unwrap()),
            offset: 1,
            limit: 1,
            ..RateCardListFilter::default()
        },
        1_000,
    )
    .await
    .unwrap();
    assert_eq!(second.items[0].card.id, 1202);
}

#[tokio::test]
async fn list_eager_loads_a_full_hundred_item_page() {
    let database = TestDatabase::new_sqlite_default("rate-card-hundred-page.sqlite").await;
    let runtime = database.runtime();
    let mut fixture = String::new();
    for offset in 0..100_i64 {
        let card_id = 10_000 + offset;
        let version_id = 20_000 + offset;
        fixture.push_str(&format!(
            "INSERT INTO rate_card VALUES (
                    {card_id}, 'Card {offset:03}', 'card {offset:03}', NULL,
                    'EMBEDDING', 'USD', 'ACTIVE', 0, 10, 10
                 );
                 INSERT INTO rate_card_version VALUES (
                    {version_id}, {card_id}, 1, 'DRAFT', 0, NULL, 10, 10
                 );"
        ));
    }
    database.execute_sqlite_batch(&fixture).await.unwrap();

    let page = RateCardRepository::list(
        runtime.as_ref(),
        RateCardListFilter {
            limit: 100,
            ..RateCardListFilter::default()
        },
        1_000,
    )
    .await
    .unwrap();

    assert_eq!(page.total, 100);
    assert_eq!(page.items.len(), 100);
    assert_eq!(page.items.first().unwrap().card.id, 10_099);
    assert_eq!(page.items.last().unwrap().card.id, 10_000);
    assert!(
        page.items
            .iter()
            .all(|aggregate| { aggregate.versions.len() == 1 && aggregate.draft().is_some() })
    );
    assert_eq!(RATE_CARD_AGGREGATE_QUERY_COUNT, 6);
    assert_eq!(RATE_CARD_LIST_QUERY_COUNT, 8);
}

#[tokio::test]
async fn maximum_detail_shape_round_trips_with_fixed_queries_and_indexed_ordering() {
    let database = TestDatabase::new_sqlite_default("rate-card-maximum-detail-shape.sqlite").await;
    let runtime = database.runtime();
    let mut input = create_input(11_001, 21_001, "Maximum detail shape", 10);
    input.model_kind = ModelKind::Chat;
    RateCardLifecycleRepository::create_empty(runtime.as_ref(), input)
        .await
        .unwrap();

    let items = || {
        UsageMeter::ALL
            .into_iter()
            .map(|meter| PriceItemCandidate {
                meter,
                amount_picos: meter.index() as i64 + 1,
                pricing_quantity: 1_000_000,
                charge_trigger: (meter == UsageMeter::RequestCount)
                    .then_some(ChargeTrigger::UpstreamDispatched),
            })
            .collect::<Vec<_>>()
    };
    let candidate = RateCardConfigCandidate {
        effective_from: None,
        base: Some(PriceBandCandidate {
            min_total_input_tokens: 0,
            items: items(),
        }),
        tiers: (1..=MAX_TIERS)
            .map(|tier| PriceBandCandidate {
                min_total_input_tokens: tier as i64 * 1_000,
                items: items(),
            })
            .collect(),
        tou_windows: (0..MAX_TOU_WINDOWS)
            .map(|window| TouWindowCandidate {
                weekday: (window / 10 + 1) as i16,
                start_minute: ((window % 10) * 60) as i16,
                end_minute: ((window % 10 + 1) * 60) as i16,
                multiplier_ppm: MULTIPLIER_SCALE,
            })
            .collect(),
    };
    RateCardLifecycleRepository::replace_draft(
        runtime.as_ref(),
        11_001,
        Revision::new(0).unwrap(),
        candidate,
    )
    .await
    .unwrap();

    let aggregate = RateCardRepository::load(runtime.as_ref(), 11_001)
        .await
        .unwrap()
        .unwrap();
    let draft = aggregate.draft().unwrap();
    assert_eq!(draft.bands.len(), MAX_TIERS + 1);
    assert!(
        draft
            .bands
            .iter()
            .all(|band| band.items.len() == UsageMeter::ALL.len())
    );
    assert_eq!(draft.tou_windows.len(), MAX_TOU_WINDOWS);
    assert_eq!(RATE_CARD_AGGREGATE_QUERY_COUNT, 6);

    for (query, expected_index) in [
        (
            "SELECT id FROM rate_card ORDER BY updated_at DESC, id DESC LIMIT 100",
            "idx_rate_card_updated",
        ),
        (
            "SELECT id FROM rate_card_version WHERE rate_card_id = 11001 \
                 ORDER BY rate_card_id, version_number, id",
            "sqlite_autoindex_rate_card_version_2",
        ),
        (
            "SELECT id FROM rate_card_price_band WHERE version_id = 21001 \
                 ORDER BY version_id, min_total_input_tokens, id",
            "idx_rate_card_price_band_version_threshold",
        ),
        (
            "SELECT id FROM rate_card_tou_window WHERE version_id = 21001 \
                 ORDER BY version_id, weekday, start_minute, end_minute, id",
            "idx_rate_card_tou_window_version_time",
        ),
    ] {
        let plan = database.sqlite_query_plan(query);
        assert!(
            plan.iter().any(|step| step.contains(expected_index)),
            "query did not use {expected_index}: {plan:?}"
        );
    }
}

#[tokio::test]
async fn binding_batch_query_is_deterministic_and_does_not_synthesize_rows() {
    let database = TestDatabase::new_sqlite_default("rate-card-bindings.sqlite").await;
    let runtime = database.runtime();
    RateCardLifecycleRepository::create_empty(
        runtime.as_ref(),
        create_input(1301, 2301, "Bound", 10),
    )
    .await
    .unwrap();
    database
        .execute_sqlite_batch(
            "INSERT INTO provider (
                    id, provider_key, name, provider_api_key_mode,
                    is_enabled, created_at, updated_at
                 ) VALUES (1, 'provider', 'Provider', 'QUEUE', 1, 1, 1);
                 INSERT INTO model (
                    id, provider_id, model_name, model_kind,
                    source_selection_mode, is_enabled, created_at, updated_at
                 ) VALUES
                    (31, 1, 'model-31', 'EMBEDDING', 'INHERIT_ALL', 1, 1, 1),
                    (32, 1, 'model-32', 'EMBEDDING', 'INHERIT_ALL', 1, 1, 1);
                 INSERT INTO model_rate_card_binding VALUES (32, 1301, 0, 2, 2);
                 INSERT INTO model_rate_card_binding VALUES (31, 1301, 2, 1, 3);",
        )
        .await
        .unwrap();
    let bindings = RateCardRepository::load_bindings_for_models(runtime.as_ref(), &[32, 999, 31])
        .await
        .unwrap();
    assert_eq!(bindings.keys().copied().collect::<Vec<_>>(), vec![31, 32]);
    assert_eq!(bindings[&31].revision.get(), 2);
    assert!(!bindings.contains_key(&999));

    let aggregate = RateCardRepository::load(runtime.as_ref(), 1301)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        aggregate
            .bindings
            .iter()
            .map(|binding| binding.model_id)
            .collect::<Vec<_>>(),
        vec![31, 32]
    );
}

#[tokio::test]
async fn rate_card_binding_cleanup_is_exact_for_model_provider_and_source_deletes() {
    let database = TestDatabase::new_sqlite_default("rate-card-binding-cleanup.sqlite").await;
    assert_rate_card_binding_cleanup_contract(&database).await;
}

#[tokio::test]
async fn rate_card_binding_cleanup_failure_rolls_back_model_and_provider_deletes() {
    let database =
        TestDatabase::new_sqlite_default("rate-card-binding-cleanup-rollback.sqlite").await;
    let runtime = database.runtime();
    RateCardLifecycleRepository::create_empty(
        runtime.as_ref(),
        create_input(63_001, 63_101, "Cleanup rollback", 1),
    )
    .await
    .unwrap();
    seed_binding_cleanup_provider(&runtime, 63_201, 63_301, "cleanup-rollback").await;
    let model = crate::database::model::ModelRepository::create(
        &runtime,
        63_201,
        "cleanup-rollback",
        None,
        ModelKind::Embedding,
        crate::schema::enum_def::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    insert_rate_card_bindings(&runtime, &[(model.id, 63_001)]).await;
    database
        .execute_sqlite_batch(format!(
            "CREATE TRIGGER fail_rate_card_binding_cleanup
                 BEFORE DELETE ON model_rate_card_binding
                 WHEN OLD.model_id = {}
                 BEGIN
                    SELECT RAISE(ABORT, 'injected Rate Card binding cleanup failure');
                 END;",
            model.id
        ))
        .await
        .unwrap();

    assert!(
        crate::database::model::ModelRepository::delete_with_dependents(&runtime, model.id)
            .await
            .is_err()
    );
    assert!(
        crate::database::model::ModelRepository::get_by_id(&runtime, model.id)
            .await
            .is_ok()
    );
    assert!(
        RateCardRepository::load_bindings_for_models(&runtime, &[model.id])
            .await
            .unwrap()
            .contains_key(&model.id)
    );

    assert!(
        crate::database::provider::ProviderRepository::delete_with_dependents(&runtime, 63_201)
            .await
            .is_err()
    );
    assert!(
        crate::database::provider::ProviderRepository::get_by_id(&runtime, 63_201)
            .await
            .is_ok()
    );
    assert!(
        crate::database::model::ModelRepository::get_by_id(&runtime, model.id)
            .await
            .is_ok()
    );
    assert!(
        RateCardRepository::load_bindings_for_models(&runtime, &[model.id])
            .await
            .unwrap()
            .contains_key(&model.id)
    );
}

#[tokio::test]
#[ignore = "requires the destructive dedicated R7.3 PostgreSQL 17 database"]
async fn rate_card_binding_cleanup_postgres_matches_sqlite_contract() {
    let database_url = std::env::var(POSTGRES_URL_ENV).unwrap_or_else(|_| {
        panic!("{POSTGRES_URL_ENV} must point to the dedicated R7.3 PostgreSQL 17 database")
    });
    let version = TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    assert!(version.starts_with("170"));
    let database = TestDatabase::new_postgres(&database_url).await;
    assert_rate_card_binding_cleanup_contract(&database).await;

    let runtime = database.runtime();
    RateCardLifecycleRepository::create_empty(
        runtime.as_ref(),
        create_input(70_001, 70_101, "Postgres cleanup rollback", 1),
    )
    .await
    .unwrap();
    seed_binding_cleanup_provider(&runtime, 70_201, 70_301, "pg-cleanup-rollback").await;
    let model = crate::database::model::ModelRepository::create(
        &runtime,
        70_201,
        "pg-cleanup-rollback",
        None,
        ModelKind::Embedding,
        crate::schema::enum_def::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    insert_rate_card_bindings(&runtime, &[(model.id, 70_001)]).await;
    let model_id = model.id;
    runtime
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let statements = [
                        "CREATE FUNCTION fail_rate_card_binding_cleanup()
                             RETURNS trigger LANGUAGE plpgsql AS $$
                             BEGIN
                                RAISE EXCEPTION 'injected Rate Card binding cleanup failure';
                             END
                             $$"
                        .to_string(),
                        format!(
                            "CREATE TRIGGER fail_rate_card_binding_cleanup
                                 BEFORE DELETE ON model_rate_card_binding
                                 FOR EACH ROW WHEN (OLD.model_id = {model_id})
                                 EXECUTE FUNCTION fail_rate_card_binding_cleanup()"
                        ),
                    ];
                    for statement in statements {
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query(statement),
                            &mut **conn,
                        )
                        .await
                        .map_err(crate::database::error::PersistenceError::from)?;
                    }
                    Ok(())
                })
            })
        })
        .await
        .unwrap();

    assert!(
        crate::database::model::ModelRepository::delete_with_dependents(&runtime, model.id)
            .await
            .is_err()
    );
    assert!(
        crate::database::model::ModelRepository::get_by_id(&runtime, model.id)
            .await
            .is_ok()
    );
    assert!(
        crate::database::provider::ProviderRepository::delete_with_dependents(&runtime, 70_201)
            .await
            .is_err()
    );
    assert!(
        crate::database::provider::ProviderRepository::get_by_id(&runtime, 70_201)
            .await
            .is_ok()
    );
    assert!(
        RateCardRepository::load_bindings_for_models(&runtime, &[model.id])
            .await
            .unwrap()
            .contains_key(&model.id)
    );
}

#[tokio::test]
#[ignore = "requires the destructive dedicated R7.3 PostgreSQL 17 database"]
async fn postgres_repository_matches_sqlite_aggregate_contract() {
    let database_url = std::env::var(POSTGRES_URL_ENV).unwrap_or_else(|_| {
        panic!("{POSTGRES_URL_ENV} must point to the dedicated R7.3 PostgreSQL 17 database")
    });
    let version = TestDatabase::reset_dedicated_postgres17_schema(
        &database_url,
        POSTGRES_DATABASE,
        POSTGRES_USER,
    );
    assert!(version.starts_with("170"));
    let database = TestDatabase::new_postgres(&database_url).await;
    let runtime = database.runtime();

    RateCardLifecycleRepository::create_empty(
        runtime.as_ref(),
        create_input(14_001, 24_001, "Postgres older", 10),
    )
    .await
    .unwrap();
    RateCardLifecycleRepository::create_empty(
        runtime.as_ref(),
        create_input(14_002, 24_002, "Postgres newer", 20),
    )
    .await
    .unwrap();
    let newest = RateCardRepository::load(runtime.as_ref(), 14_002)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(newest.draft().unwrap().version_number.get(), 1);

    let page = RateCardRepository::list(
        runtime.as_ref(),
        RateCardListFilter {
            name: Some("postgres".into()),
            currency: Some(CurrencyCode::parse("CNY").unwrap()),
            limit: 100,
            ..RateCardListFilter::default()
        },
        1_000,
    )
    .await
    .unwrap();
    assert_eq!(page.total, 2);
    assert_eq!(
        page.items
            .iter()
            .map(|aggregate| aggregate.card.id)
            .collect::<Vec<_>>(),
        vec![14_002, 14_001]
    );
    assert!(
        page.items
            .iter()
            .all(|aggregate| aggregate.draft().is_some())
    );

    runtime
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    diesel_async::RunQueryDsl::execute(
                        diesel::sql_query(
                            "UPDATE rate_card_version
                                 SET state = 'PUBLISHED', revision = 1,
                                     effective_from = 100
                                 WHERE id = 24002",
                        ),
                        &mut **conn,
                    )
                    .await
                    .map_err(crate::database::error::PersistenceError::from)?;
                    Ok(())
                })
            })
        })
        .await
        .unwrap();
    seed_binding_cleanup_provider(&runtime, 34_001, 34_101, "postgres-list").await;
    let model = crate::database::model::ModelRepository::create(
        &runtime,
        34_001,
        "postgres-list-model",
        None,
        ModelKind::Embedding,
        crate::schema::enum_def::BillingMode::Metered,
        true,
    )
    .await
    .unwrap();
    insert_rate_card_bindings(runtime.as_ref(), &[(model.id, 14_002)]).await;

    for (filter, expected_id) in [
        (
            RateCardListFilter {
                version_features: vec![RateCardVersionFeature::HasCurrent],
                limit: 100,
                ..RateCardListFilter::default()
            },
            14_002,
        ),
        (
            RateCardListFilter {
                version_features: vec![RateCardVersionFeature::NoPublished],
                limit: 100,
                ..RateCardListFilter::default()
            },
            14_001,
        ),
        (
            RateCardListFilter {
                binding_state: Some(RateCardBindingState::Bound),
                limit: 100,
                ..RateCardListFilter::default()
            },
            14_002,
        ),
        (
            RateCardListFilter {
                model_id: Some(model.id),
                limit: 100,
                ..RateCardListFilter::default()
            },
            14_002,
        ),
    ] {
        let page = RateCardRepository::list(runtime.as_ref(), filter, 1_000)
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].card.id, expected_id);
    }
}
