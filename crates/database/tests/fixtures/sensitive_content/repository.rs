use cyder_database::{
    StoredSecretEnvelope, TestDatabase,
    runtime::DatabaseBackendKind,
    sensitive_content::{
        PreparedSensitiveContentSummaryV1, SensitivePolicyRepository,
        SensitivePolicyRepositoryError, SensitivePolicyWrite, SensitiveSummaryRepository,
        SensitiveSummaryRepositoryError,
    },
    startup::{
        SensitivePolicySecretRotation, StartupSecretTransactionError,
        with_startup_secret_transaction,
    },
};
use cyder_domain::{
    request_evidence::RequestRecordId,
    sensitive_content::{
        EvaluationStatus, SensitiveContentSummaryInputV1, SensitiveContentSummaryV1,
    },
};
use diesel::{
    backend::DieselReserveSpecialization,
    serialize::ToSql,
    sql_types::{BigInt, Binary, HasSqlType, Integer, Text},
};
use diesel_async::AsyncConnection;

use super::{NOW, current, rows, start, table_count, user_id};

pub fn envelope(byte: u8) -> StoredSecretEnvelope {
    StoredSecretEnvelope::new(vec![byte; 48], vec![byte; 24], 1, "a".repeat(64))
}
fn write(user_id: i64, expected_revision: i64, byte: u8) -> SensitivePolicyWrite {
    SensitivePolicyWrite {
        user_id,
        expected_revision,
        payload_format_version: 1,
        secret: envelope(byte),
        now_ms: NOW.saturating_add(expected_revision),
    }
}

pub async fn assert_repository(database: &TestDatabase) {
    current(database).await;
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
        StoredSecretEnvelope::new(vec![1; 15], vec![1; 24], 1, "a".repeat(64)),
        StoredSecretEnvelope::new(vec![1; 48], vec![1; 23], 1, "a".repeat(64)),
        StoredSecretEnvelope::new(vec![1; 48], vec![1; 24], 2, "a".repeat(64)),
        StoredSecretEnvelope::new(vec![1; 48], vec![1; 24], 1, "A".repeat(64)),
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
        "payload_format_version=2",
        "nonce=NULL",
        "key_fingerprint='bad'",
        "secret_format_version=2",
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
            "payload_format_version",
            "policy_revision",
            "secret_format_version",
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
                    payload_format_version: 1,
                    expected: winner.secret.clone(),
                    replacement: envelope(9)
                })?,
                0
            );
            assert_eq!(
                store.rotate_sensitive_content_policy(SensitivePolicySecretRotation {
                    user_id,
                    policy_revision: 2,
                    payload_format_version: 1,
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
                    payload_format_version: 1,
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
}

pub async fn assert_summary(database: &TestDatabase) {
    current(database).await;
    let row = rows(
        database,
        "SELECT CAST(record_id AS TEXT) || '|' || request_id || '|' || CAST(user_id AS TEXT) AS value FROM request_record WHERE user_id IS NOT NULL ORDER BY record_id LIMIT 1",
    );
    let fields = row[0].split('|').collect::<Vec<_>>();
    let record_id = fields[0].parse::<i64>().unwrap();
    let request_id = fields[1].to_owned();
    let input = SensitiveContentSummaryInputV1 {
        schema_version: 1,
        request_id: RequestRecordId::parse(&request_id).unwrap(),
        user_id: fields[2].parse().unwrap(),
        provider_id: None,
        policy_revision: Some(0),
        catalog_version: 1,
        status: EvaluationStatus::Disabled,
        candidates: 0,
        replacements: 0,
        mappings: 0,
        restorations: 0,
        failure_reason: None,
        rules: vec![],
    };
    let no_hit = SensitiveContentSummaryV1::try_new(input.clone()).unwrap();
    assert!(PreparedSensitiveContentSummaryV1::try_new(&no_hit).is_err());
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
    let summary = SensitiveContentSummaryV1::try_new(input.clone()).unwrap();
    let prepared = PreparedSensitiveContentSummaryV1::try_new(&summary).unwrap();
    assert!(
        SensitiveSummaryRepository::load_by_request_id(&database.runtime(), request_id.clone())
            .await
            .unwrap()
            .is_none()
    );
    let mut invalid = prepared.clone();
    invalid.digest[0] ^= 1;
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
    assert!(database.execute_batch(format!("UPDATE request_sensitive_content_summary SET schema_version=1 WHERE request_record_id={record_id}")).await.is_err());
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
    prepared: PreparedSensitiveContentSummaryV1,
) where
    C: AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Integer>
        + HasSqlType<Binary>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    i32: ToSql<Integer, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend>,
{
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
    let invalid = PreparedSensitiveContentSummaryV1::try_new(
        &SensitiveContentSummaryV1::try_new(invalid_owner).unwrap(),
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
