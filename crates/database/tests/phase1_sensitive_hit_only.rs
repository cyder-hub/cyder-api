#[path = "fixtures/phase1_terminal_v21.rs"]
mod fixture;
use cyder_database::{TestDatabase, sensitive_content::*, terminal_v21::*};
use cyder_domain::sensitive_content::*;
use fixture::{setup, summary};
macro_rules! paired {
    ($sq:ident,$pg:ident,$case:ident) => {
        #[tokio::test]
        async fn $sq() {
            $case(
                TestDatabase::new_sqlite_source16_default(concat!(stringify!($sq), ".sqlite"))
                    .await,
            )
            .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 cyder_database_refactor_phase1_test"]
        async fn $pg() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
            TestDatabase::validate_phase1_postgres_url(&url).unwrap();
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                "cyder_database_refactor_phase1_test",
                "postgres",
            );
            $case(TestDatabase::new_postgres_source16(&url).await).await;
        }
    };
}

async fn absence_and_retry(db: TestDatabase) {
    let input = setup(&db).await;
    let request = input.envelope.request_id().as_str().to_owned();
    assert_eq!(
        TerminalStoreV21::persist(&db, input.clone()).await.unwrap(),
        TerminalPersistOutcomeV21::Inserted
    );
    let mut retry = input.clone();
    retry.record_id += 1;
    assert_eq!(
        TerminalStoreV21::persist(&db, retry).await.unwrap(),
        TerminalPersistOutcomeV21::Existing
    );
    assert!(
        SensitiveSummaryRepository::load_by_request_id(&db, request)
            .await
            .unwrap()
            .is_none()
    );
    let mut with_hit = input;
    with_hit.sensitive_content_summary = Some(summary(&with_hit, 1));
    assert!(matches!(
        TerminalStoreV21::persist(&db, with_hit).await,
        Err(TerminalStoreV21Error::IdempotencyConflict)
    ));
    assert_eq!(
        fixture::fixture::fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record"
        ),
        ["1"]
    );
    assert_eq!(
        fixture::fixture::fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_sensitive_content_summary"
        ),
        ["0"]
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_sensitive_hit_only_absence,
    postgres17_phase1_sensitive_hit_only_absence,
    absence_and_retry
);
async fn hit_versions_and_retry(db: TestDatabase) {
    let mut input = setup(&db).await;
    let request = input.envelope.request_id().as_str().to_owned();
    let hit = summary(&input, 1);
    let value = hit.validate().unwrap();
    assert!(value.has_rule_hits());
    assert_eq!(
        hit.schema_version,
        i32::try_from(value.schema_version()).unwrap()
    );
    let mut empty = value.input().clone();
    empty.candidates = 0;
    empty.replacements = 0;
    empty.mappings = 0;
    empty.rules.clear();
    let empty = SensitiveContentSummaryV1::try_new(empty).unwrap();
    assert!(PreparedSensitiveContentSummaryV1::try_new(&empty).is_err());
    let mut missing_policy = value.input().clone();
    missing_policy.policy_revision = None;
    assert!(
        PreparedSensitiveContentSummaryV1::try_new(
            &SensitiveContentSummaryV1::try_new(missing_policy).unwrap()
        )
        .is_err()
    );
    for bad in 0..4 {
        let mut invalid = hit.clone();
        match bad {
            0 => invalid.schema_version += 1,
            1 => {
                invalid.payload = invalid
                    .payload
                    .replace("\"schema_version\":1", "\"schema_version\":2")
            }
            2 => invalid.digest[0] ^= 1,
            _ => {
                invalid.payload = empty.canonical_payload().unwrap();
                invalid.digest = empty.content_digest().unwrap().as_bytes().to_vec();
            }
        }
        assert!(invalid.validate().is_err(), "reader validation: {bad}");
        let mut invalid_input = input.clone();
        invalid_input.sensitive_content_summary = Some(invalid);
        assert!(
            matches!(
                TerminalStoreV21::persist(&db, invalid_input).await,
                Err(TerminalStoreV21Error::InvalidInput)
            ),
            "invalid version/hash/empty must not persist"
        );
    }
    input.sensitive_content_summary = Some(hit.clone());
    assert_eq!(
        TerminalStoreV21::persist(&db, input.clone()).await.unwrap(),
        TerminalPersistOutcomeV21::Inserted
    );
    assert_eq!(
        SensitiveSummaryRepository::load_by_request_id(&db, request)
            .await
            .unwrap()
            .unwrap(),
        value
    );
    let mut retry = input.clone();
    retry.record_id += 1;
    assert_eq!(
        TerminalStoreV21::persist(&db, retry).await.unwrap(),
        TerminalPersistOutcomeV21::Existing
    );
    for different in [None, Some(summary(&input, 2))] {
        let mut changed = input.clone();
        changed.sensitive_content_summary = different;
        assert!(matches!(
            TerminalStoreV21::persist(&db, changed).await,
            Err(TerminalStoreV21Error::IdempotencyConflict)
        ));
    }
    assert_eq!(
        fixture::fixture::fixture::rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_sensitive_content_summary"
        ),
        ["1"]
    );
    assert_eq!(
        fixture::fixture::fixture::rows(
            &db,
            "SELECT CAST(schema_version AS TEXT) AS value FROM request_sensitive_content_summary"
        ),
        ["1"]
    );
    db.runtime().close_and_drain().await;
}
paired!(
    sqlite_phase1_sensitive_hit_only_versions,
    postgres17_phase1_sensitive_hit_only_versions,
    hit_versions_and_retry
);
