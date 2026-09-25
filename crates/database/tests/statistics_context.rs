use cyder_database::{
    TestDatabase,
    statistics::{StatisticsEntityKind, StatisticsRepository},
};

const FIXTURE_SQL: &str = include_str!("fixtures/r102_query_v2.sql");

async fn verify_selector_options(database: &TestDatabase) {
    let providers = StatisticsRepository::entity_options(
        database,
        StatisticsEntityKind::Provider,
        String::new(),
        0,
        100,
    )
    .await
    .unwrap();
    assert_eq!(providers.items.len(), 1);
    assert_eq!(
        (
            providers.items[0].id,
            providers.items[0].name.as_str(),
            providers.items[0].deleted
        ),
        (1, "Provider", false)
    );
    let models = StatisticsRepository::entity_options(
        database,
        StatisticsEntityKind::Model,
        String::new(),
        0,
        1,
    )
    .await
    .unwrap();
    assert_eq!(models.items.len(), 1);
    assert_eq!(models.items[0].provider_id, Some(1));
    assert_eq!(models.next_offset, Some(1));
    let second = StatisticsRepository::entity_options(
        database,
        StatisticsEntityKind::Model,
        String::new(),
        1,
        1,
    )
    .await
    .unwrap();
    assert_eq!(second.items.len(), 1);
    assert_eq!(second.items[0].provider_id, Some(1));
    assert_ne!(models.items[0].id, second.items[0].id);
    assert_eq!(second.next_offset, None);
    let keys = StatisticsRepository::entity_options(
        database,
        StatisticsEntityKind::ApiKey,
        "operator".into(),
        0,
        100,
    )
    .await
    .unwrap();
    assert_eq!(keys.items.len(), 1);
    assert_eq!(keys.items[0].id, 50);

    StatisticsRepository::ingest_request_participation(database, 1001, 130000)
        .await
        .unwrap();
    database.execute_batch("UPDATE provider SET current_name='Renamed%Provider',deleted_at=130001 WHERE id=1; UPDATE model SET current_public_name='Renamed Model',deleted_at=130001 WHERE id=10;").await.unwrap();
    let renamed = StatisticsRepository::entity_options(
        database,
        StatisticsEntityKind::Provider,
        "Renamed%".into(),
        0,
        100,
    )
    .await
    .unwrap();
    assert_eq!(renamed.items.len(), 1);
    assert_eq!(renamed.items[0].name, "Renamed%Provider");
    assert!(renamed.items[0].deleted);
    assert!(
        StatisticsRepository::entity_options(
            database,
            StatisticsEntityKind::Provider,
            "Renamed_".into(),
            0,
            100
        )
        .await
        .unwrap()
        .items
        .is_empty(),
        "search wildcards must remain literal"
    );
    let current_model = StatisticsRepository::entity_options(
        database,
        StatisticsEntityKind::Model,
        "Renamed Model".into(),
        0,
        100,
    )
    .await
    .unwrap();
    assert_eq!(current_model.items[0].id, 10);
    assert_eq!(current_model.items[0].provider_id, Some(1));
    assert!(current_model.items[0].deleted);
    database.execute_batch("INSERT INTO statistics_request_day(bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy_signature,request_count,success_count,error_count,cancelled_count,duration_sum_ms,duration_count,ttft_sum_ms,ttft_count,scope_label,created_at,updated_at) VALUES
        (0,'PROVIDER',99,50,'OPENAI','CONVERSATION',0,1,1,0,0,1,1,0,0,'Frozen Provider',1,1),
        (0,'MODEL',199,50,'OPENAI','CONVERSATION',0,1,1,0,0,1,1,0,0,'Frozen Model',1,1);").await.unwrap();
    for (kind, expected_id, expected_name) in [
        (StatisticsEntityKind::Provider, 99, "Frozen Provider"),
        (StatisticsEntityKind::Model, 199, "Frozen Model"),
    ] {
        let page = StatisticsRepository::entity_options(database, kind, "Frozen".into(), 0, 100)
            .await
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(
            (
                page.items[0].id,
                page.items[0].name.as_str(),
                page.items[0].deleted
            ),
            (expected_id, expected_name, true)
        );
        if kind == StatisticsEntityKind::Model {
            assert_eq!(page.items[0].provider_id, None);
        }
    }
    assert!(
        StatisticsRepository::entity_options(
            database,
            StatisticsEntityKind::Provider,
            " Provider".into(),
            0,
            100
        )
        .await
        .is_err()
    );
    assert!(
        StatisticsRepository::entity_options(
            database,
            StatisticsEntityKind::Provider,
            String::new(),
            0,
            0
        )
        .await
        .is_err()
    );
    assert!(
        StatisticsRepository::entity_options(
            database,
            StatisticsEntityKind::Provider,
            String::new(),
            10_001,
            1
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn sqlite_statistics_context_options_include_current_and_retained_entities() {
    let database = TestDatabase::new_sqlite_default("statistics-context.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    verify_selector_options(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres17_statistics_context_options_match_sqlite() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_home_usage_accounting_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&url).await;
    database
        .execute_batch(FIXTURE_SQL.replace("X'", "'\\x"))
        .await
        .unwrap();
    verify_selector_options(&database).await;
    database.runtime().close_and_drain().await;
}
