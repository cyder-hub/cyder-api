#[path = "fixtures/user_foundation_baseline/mod.rs"]
mod fixture;

use cyder_database::TestDatabase;
use serde_json::Value;

async fn assert_baseline(database: &TestDatabase) {
    fixture::seed(database).await;
    assert_eq!(fixture::markers(database).len(), 16);
    assert_eq!(
        fixture::markers(database).last().unwrap(),
        fixture::SOURCE_TAIL
    );
    assert!(fixture::name_issues(database).is_empty());
    assert!(fixture::ownership_issues(database).is_empty());
    let facts_only = |mut value: Value| {
        value.as_object_mut().unwrap().retain(|name, _| {
            ![
                "statistics_ingest",
                "statistics_lifetime",
                "statistics_money_minute",
                "statistics_request_minute",
                "statistics_usage_minute",
            ]
            .contains(&name.as_str())
        });
        value
    };
    let snapshot = facts_only(fixture::snapshot(database));
    let expected: Value = serde_json::from_str(include_str!(
        "fixtures/user_foundation_baseline/snapshot.json"
    ))
    .unwrap();
    let expected = facts_only(expected);
    for (name, value) in snapshot.as_object().unwrap() {
        assert_eq!(
            value, &expected[name],
            "frozen source graph changed: {name}"
        );
    }
    let generated = fixture::generated_evidence(database);
    drop(database.startup_connection());
    assert_eq!(
        facts_only(fixture::snapshot(database)),
        expected,
        "source restart changed data"
    );
    assert_eq!(fixture::generated_evidence(database), generated);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_committed_source_graph_is_frozen() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-foundation-baseline.sqlite").await;
    assert_baseline(&database).await;
}

async fn assert_preflight_risks(database: &TestDatabase) {
    fixture::seed(database).await;
    let before = fixture::snapshot(database);
    for (sql, expected) in [
        (
            "UPDATE api_key SET current_name='Chen' WHERE id=90",
            vec!["90:invalid username"],
        ),
        (
            "UPDATE api_key SET current_name=' chen' WHERE id=90",
            vec!["90:invalid username"],
        ),
        (
            "UPDATE api_key SET current_name='chen!' WHERE id=90",
            vec!["90:invalid username"],
        ),
        (
            "UPDATE api_key SET current_name='abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijklm' WHERE id=90",
            vec!["90:invalid username"],
        ),
        (
            "UPDATE api_key SET current_name='chen' WHERE id=60",
            vec!["60:duplicate username", "90:duplicate username"],
        ),
    ] {
        database.execute_batch(sql).await.unwrap();
        assert_eq!(fixture::name_issues(database), expected, "{sql}");
        database
            .execute_batch("UPDATE api_key SET current_name='chen' WHERE id=90; UPDATE api_key SET current_name='zhaoyi' WHERE id=60")
            .await
            .unwrap();
        assert_eq!(fixture::snapshot(database), before);
    }
    database.execute_batch("BEGIN; INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at) VALUES(95,96,'unowned',0,1,1); INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at) VALUES(96,95,1,'unowned',TRUE,'ALLOW',1); COMMIT;").await.unwrap();
    assert_eq!(fixture::ownership_issues(database), ["95:missing account"]);
    assert!(fixture::name_issues(database).is_empty());
}

#[tokio::test]
async fn sqlite_preflight_risks_include_deleted_roots() {
    let database =
        TestDatabase::new_sqlite_source16_default("user-foundation-name-risks.sqlite").await;
    assert_preflight_risks(&database).await;
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_committed_source_graph_is_frozen() {
    let url = fixture::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_baseline(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_foundation_test"]
async fn postgres17_preflight_risks_include_deleted_roots() {
    let url = fixture::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_preflight_risks(&database).await;
    database.runtime().close_and_drain().await;
}
