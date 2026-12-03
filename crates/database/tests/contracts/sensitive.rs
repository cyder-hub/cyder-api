use cyder_database::{
    StoredSecretEnvelope, TestDatabase,
    runtime::DatabaseBackendKind,
    sensitive_content::{
        PreparedSensitiveContentSummary, SensitivePolicyRepository, SensitivePolicyRepositoryError,
        SensitivePolicyWrite, SensitiveSummaryRepository, SensitiveSummaryRepositoryError,
    },
    startup::{
        SensitivePolicySecretRotation, StartupSecretTransactionError,
        with_startup_secret_transaction,
    },
};
use cyder_domain::{
    request_evidence::RequestRecordId,
    sensitive_content::{EvaluationStatus, SensitiveContentSummary, SensitiveContentSummaryInput},
};
use diesel::{
    backend::DieselReserveSpecialization,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Text},
};
use diesel_async::AsyncConnection;

use crate::support::rows;
const NOW: i64 = 1_800_000_000_000;

pub fn envelope(byte: u8) -> StoredSecretEnvelope {
    StoredSecretEnvelope::new(vec![byte; 48], vec![byte; 24], "a".repeat(64))
}
fn write(user_id: i64, expected_revision: i64, byte: u8) -> SensitivePolicyWrite {
    SensitivePolicyWrite {
        user_id,
        expected_revision,
        secret: envelope(byte),
        now_ms: NOW.saturating_add(expected_revision),
    }
}

async fn policy_cas_and_startup_rewrap(database: &TestDatabase) {
    seed(database).await;
    let user_id = user_id(database);
    let runtime = database.runtime();
    assert!(
        SensitivePolicyRepository::load(&runtime, user_id)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(table_count(database, "user_sensitive_content_policy"), 0);
    let first = SensitivePolicyRepository::compare_and_swap(&runtime, write(user_id, 0, 1))
        .await
        .unwrap();
    assert_eq!(first.policy_revision, 1);
    assert_eq!(first.secret, envelope(1));
    assert_eq!(first.created_at, NOW);
    assert!(matches!(
        SensitivePolicyRepository::compare_and_swap(&runtime, write(user_id, 0, 2)).await,
        Err(SensitivePolicyRepositoryError::RevisionConflict)
    ));
    let (a, b) = tokio::join!(
        SensitivePolicyRepository::compare_and_swap(&runtime, write(user_id, 1, 2)),
        SensitivePolicyRepository::compare_and_swap(&runtime, write(user_id, 1, 3))
    );
    let winner = match (a, b) {
        (Ok(row), Err(SensitivePolicyRepositoryError::RevisionConflict))
        | (Err(SensitivePolicyRepositoryError::RevisionConflict), Ok(row)) => row,
        other => panic!("CAS must have one winner: {other:?}"),
    };
    assert_eq!(winner.policy_revision, 2);
    assert_eq!(winner.created_at, NOW);
    assert_eq!(
        SensitivePolicyRepository::load(&runtime, user_id)
            .await
            .unwrap()
            .unwrap(),
        winner
    );
    assert!(
        SensitivePolicyRepository::compare_and_swap(&runtime, write(i64::MAX - 1, 0, 4))
            .await
            .is_err()
    );
    assert!(
        SensitivePolicyRepository::load(&runtime, i64::MAX - 1)
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        SensitivePolicyRepository::compare_and_swap(&runtime, write(user_id, i64::MAX, 1)).await,
        Err(SensitivePolicyRepositoryError::RevisionConflict)
    ));
    for secret in [
        StoredSecretEnvelope::new(vec![1; 15], vec![1; 24], "a".repeat(64)),
        StoredSecretEnvelope::new(vec![1; 48], vec![1; 23], "a".repeat(64)),
        StoredSecretEnvelope::new(vec![1; 48], vec![1; 24], "a".repeat(63)),
        StoredSecretEnvelope::new(vec![1; 48], vec![1; 24], "A".repeat(64)),
    ] {
        let mut input = write(user_id, 2, 1);
        input.secret = secret;
        assert!(matches!(
            SensitivePolicyRepository::compare_and_swap(&runtime, input).await,
            Err(SensitivePolicyRepositoryError::Invalid)
        ));
    }
    for change in [
        "policy_revision=0",
        "policy_revision=4",
        "nonce=NULL",
        "key_fingerprint='bad'",
        "created_at=0",
        "updated_at=0",
    ] {
        assert!(
            database
                .execute_batch(format!(
                    "UPDATE user_sensitive_content_policy SET {change} WHERE user_id={user_id}"
                ))
                .await
                .is_err(),
            "accepted invalid {change}"
        );
    }
    assert_eq!(
        SensitivePolicyRepository::load(&runtime, user_id)
            .await
            .unwrap()
            .unwrap(),
        winner
    );
    let columns_sql = match database.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT name AS value FROM pragma_table_info('user_sensitive_content_policy') ORDER BY name"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT column_name AS value FROM information_schema.columns WHERE table_schema='public' AND table_name='user_sensitive_content_policy' ORDER BY column_name"
        }
    };
    assert_eq!(
        rows(database, columns_sql),
        [
            "ciphertext",
            "created_at",
            "key_fingerprint",
            "nonce",
            "policy_revision",
            "updated_at",
            "user_id"
        ]
    );

    // The startup store participates in the existing one-transaction rotation.
    let mut connection = start(database).unwrap();
    let result: Result<(), StartupSecretTransactionError<&str>> =
        with_startup_secret_transaction(&mut connection, |store| {
            let policies = store.load_sensitive_content_policies()?;
            assert_eq!(policies.len(), 1);
            assert_eq!(policies[0], winner);
            assert_eq!(
                store.rotate_sensitive_content_policy(SensitivePolicySecretRotation {
                    user_id,
                    policy_revision: 1,
                    expected: winner.secret.clone(),
                    replacement: envelope(9)
                })?,
                0
            );
            assert_eq!(
                store.rotate_sensitive_content_policy(SensitivePolicySecretRotation {
                    user_id,
                    policy_revision: 2,
                    expected: winner.secret.clone(),
                    replacement: envelope(9)
                })?,
                1
            );
            Err(StartupSecretTransactionError::Operation(
                "injected rotation abort",
            ))
        });
    assert!(result.is_err());
    assert_eq!(
        SensitivePolicyRepository::load(&runtime, user_id)
            .await
            .unwrap()
            .unwrap(),
        winner
    );
    let result: Result<(), StartupSecretTransactionError<&str>> =
        with_startup_secret_transaction(&mut connection, |store| {
            assert_eq!(
                store.rotate_sensitive_content_policy(SensitivePolicySecretRotation {
                    user_id,
                    policy_revision: 2,
                    expected: winner.secret.clone(),
                    replacement: envelope(9)
                })?,
                1
            );
            Ok(())
        });
    result.unwrap();
    let rotated = SensitivePolicyRepository::load(&runtime, user_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(rotated.secret, envelope(9));
    assert_eq!(rotated.policy_revision, winner.policy_revision);
    assert_eq!(rotated.created_at, winner.created_at);
    assert_eq!(rotated.updated_at, winner.updated_at);
    database
        .execute_batch(format!(
            "UPDATE users SET is_enabled=FALSE,credential_epoch='22222222-2222-4222-8222-222222222222',credential_revision=credential_revision+1 WHERE id={user_id}"
        ))
        .await
        .unwrap();
    let same = SensitivePolicyRepository::compare_and_swap(&runtime, write(user_id, 2, 9))
        .await
        .unwrap();
    assert_eq!(same.policy_revision, 3);
    assert_eq!(same.secret, rotated.secret);
    assert_eq!(same.created_at, rotated.created_at);
}

async fn summary_ownership_immutability_and_transaction(database: &TestDatabase) {
    seed(database).await;
    let row = rows(
        database,
        "SELECT CAST(record_id AS TEXT) || '|' || request_id || '|' || CAST(user_id AS TEXT) AS value FROM request_record WHERE user_id IS NOT NULL ORDER BY record_id LIMIT 1",
    );
    let fields = row[0].split('|').collect::<Vec<_>>();
    let record_id = fields[0].parse::<i64>().unwrap();
    let request_id = fields[1].to_owned();
    let input = SensitiveContentSummaryInput {
        request_id: RequestRecordId::parse(&request_id).unwrap(),
        user_id: fields[2].parse().unwrap(),
        provider_id: None,
        policy_revision: Some(0),
        status: EvaluationStatus::Disabled,
        candidates: 0,
        replacements: 0,
        mappings: 0,
        restorations: 0,
        failure_reason: None,
        rules: vec![],
    };
    let no_hit = SensitiveContentSummary::try_new(input.clone()).unwrap();
    assert!(PreparedSensitiveContentSummary::try_new(&no_hit).is_err());
    let mut input = input;
    input.status = EvaluationStatus::Evaluated;
    input.candidates = 1;
    input.rules = vec![cyder_domain::sensitive_content::RuleSummary {
        rule_id: cyder_domain::sensitive_content::RuleId::Preset(
            cyder_domain::sensitive_content::PresetId::PrivateKey,
        ),
        action: cyder_domain::sensitive_content::RuleAction::Replace,
        candidates: 1,
        replacements: 0,
    }];
    let summary = SensitiveContentSummary::try_new(input.clone()).unwrap();
    let prepared = PreparedSensitiveContentSummary::try_new(&summary).unwrap();
    assert!(
        SensitiveSummaryRepository::load_by_request_id(&database.runtime(), request_id.clone())
            .await
            .unwrap()
            .is_none()
    );
    let mut invalid = prepared.clone();
    invalid.payload.push(' ');
    assert!(invalid.validate().is_err());
    match database.backend() {
        DatabaseBackendKind::Sqlite => {
            use diesel_async::{
                SimpleAsyncConnection, sync_connection_wrapper::SyncConnectionWrapper,
            };
            let mut conn = SyncConnectionWrapper::<diesel::SqliteConnection>::establish(
                database.database_url(),
            )
            .await
            .unwrap();
            conn.batch_execute("PRAGMA foreign_keys=ON").await.unwrap();
            assert_transaction(&mut conn, record_id, prepared.clone()).await;
        }
        DatabaseBackendKind::Postgres => {
            let mut conn = diesel_async::AsyncPgConnection::establish(database.database_url())
                .await
                .unwrap();
            assert_transaction(&mut conn, record_id, prepared.clone()).await;
        }
    }
    assert_eq!(
        SensitiveSummaryRepository::load_by_request_id(&database.runtime(), request_id.clone())
            .await
            .unwrap()
            .unwrap(),
        summary
    );
    assert!(database.execute_batch(format!("UPDATE request_sensitive_content_summary SET summary_payload=summary_payload WHERE request_record_id={record_id}")).await.is_err());
    assert_eq!(
        table_count(database, "request_sensitive_content_summary"),
        1
    );
    assert_eq!(prepared.canonical_size_bytes(), prepared.payload.len());
    // Missing historical adjuncts are represented as None, not a fabricated check.
    assert!(
        SensitiveSummaryRepository::load_by_request_id(
            &database.runtime(),
            "a562311e-3a74-43f3-b687-563c937e0f05".into()
        )
        .await
        .unwrap()
        .is_none()
    );
}

async fn assert_transaction<C>(
    conn: &mut C,
    record_id: i64,
    prepared: PreparedSensitiveContentSummary,
) where
    C: AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    str: ToSql<Text, C::Backend>,
{
    for bad in 0..6 {
        let mut invalid = prepared.clone();
        let mut value: serde_json::Value = serde_json::from_str(&prepared.payload).unwrap();
        match bad {
            0 => invalid.payload.push(' '),
            1 => {
                value["schema_version"] = serde_json::json!(1);
                invalid.payload = value.to_string();
            }
            2 => {
                value["candidates"] = serde_json::json!("1");
                invalid.payload = value.to_string();
            }
            3 => {
                let duplicate = value["rules"][0].clone();
                value["rules"].as_array_mut().unwrap().push(duplicate);
                value["candidates"] = serde_json::json!(2);
                invalid.payload = value.to_string();
            }
            4 => {
                value["policy_revision"] = serde_json::Value::Null;
                invalid.payload = value.to_string();
            }
            5 => {
                value["rules"] = serde_json::json!([]);
                value["candidates"] = serde_json::json!(0);
                invalid.payload = value.to_string();
            }
            _ => unreachable!(),
        }
        assert!(invalid.validate().is_err());
        assert!(matches!(
            conn.transaction::<(), SensitiveSummaryRepositoryError, _>(async move |conn| {
                SensitiveSummaryRepository::insert_in_transaction(conn, record_id, &invalid).await
            })
            .await,
            Err(SensitiveSummaryRepositoryError::Invalid)
        ));
    }
    let aborted = prepared.clone();
    let result = conn
        .transaction::<(), SensitiveSummaryRepositoryError, _>(async move |conn| {
            SensitiveSummaryRepository::insert_in_transaction(conn, record_id, &aborted).await?;
            Err(SensitiveSummaryRepositoryError::Invalid)
        })
        .await;
    assert!(result.is_err());
    let mut invalid_owner = prepared.validate().unwrap().input().clone();
    invalid_owner.user_id = i64::MAX - 1;
    let invalid = PreparedSensitiveContentSummary::try_new(
        &SensitiveContentSummary::try_new(invalid_owner).unwrap(),
    )
    .unwrap();
    assert!(
        conn.transaction::<(), SensitiveSummaryRepositoryError, _>(async move |conn| {
            SensitiveSummaryRepository::insert_in_transaction(conn, record_id, &invalid).await
        })
        .await
        .is_err()
    );
    let mut invalid_request = prepared.validate().unwrap().input().clone();
    invalid_request.request_id =
        RequestRecordId::parse("22222222-2222-4222-8222-222222222222").unwrap();
    let invalid = PreparedSensitiveContentSummary::try_new(
        &SensitiveContentSummary::try_new(invalid_request).unwrap(),
    )
    .unwrap();
    assert!(
        conn.transaction::<(), SensitiveSummaryRepositoryError, _>(async move |conn| {
            SensitiveSummaryRepository::insert_in_transaction(conn, record_id, &invalid).await
        })
        .await
        .is_err()
    );
    let inserted = prepared.clone();
    conn.transaction::<(), SensitiveSummaryRepositoryError, _>(async move |conn| {
        SensitiveSummaryRepository::insert_in_transaction(conn, record_id, &inserted).await
    })
    .await
    .unwrap();
    assert!(
        conn.transaction::<(), SensitiveSummaryRepositoryError, _>(async move |conn| {
            SensitiveSummaryRepository::insert_in_transaction(conn, record_id, &prepared).await
        })
        .await
        .is_err()
    );
}

// These adjunct contracts seed a request root/data pair; whole Writer atomicity is verified in task12.
async fn seed(database: &TestDatabase) {
    crate::support::seed_request_owner(database, "chen", NOW).await;
}
fn user_id(database: &TestDatabase) -> i64 {
    rows(
        database,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE username='chen'",
    )[0]
    .parse()
    .unwrap()
}
fn table_count(database: &TestDatabase, table: &str) -> i64 {
    assert!(matches!(
        table,
        "user_sensitive_content_policy" | "request_sensitive_content_summary"
    ));
    rows(
        database,
        &format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table}"),
    )[0]
    .parse()
    .unwrap()
}
fn start(
    database: &TestDatabase,
) -> Result<cyder_database::startup::StartupDatabaseConnection, String> {
    cyder_database::startup::StartupDatabaseConnection::establish_for_test(
        database.database_url(),
        std::time::Duration::from_secs(5),
    )
    .map_err(|error| error.to_string())
}

macro_rules! cases {
    ($sqlite:ident, $postgres:ident, $case:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let mut resource = crate::bootstrap::Fixture::new(false);
            let database = resource.repository().await;
            $case(&database).await;
            database.runtime().close_and_drain().await;
        }
        #[tokio::test]
        #[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
        async fn $postgres() {
            let mut resource = crate::bootstrap::Fixture::new(true);
            let database = resource.repository().await;
            $case(&database).await;
            database.runtime().close_and_drain().await;
        }
    };
}
cases!(
    sqlite_policy_cas_rewrap,
    postgres_policy_cas_rewrap,
    policy_cas_and_startup_rewrap
);
cases!(
    sqlite_summary_owner_transaction,
    postgres_summary_owner_transaction,
    summary_ownership_immutability_and_transaction
);
