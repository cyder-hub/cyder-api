use cyder_database::{
    TestDatabase,
    operation_audit::{
        OperationRecordRepository as Records, OperationRecordWriteError as WriteError,
        OperationRecordWriteFault,
    },
    test_support::source29::postgres as pg,
};
use cyder_domain::operation_audit::records::*;
use diesel::{
    Connection, QueryableByName, RunQueryDsl,
    sql_types::{BigInt, Nullable, Text},
};

fn id(value: i64) -> EntityId {
    EntityId::new(value).unwrap()
}
fn context(value: i64, kind: OperationKind) -> RecordContext {
    RecordContext {
        id: id(value),
        occurred_at: 100 + value,
        actor_user_id: id(7),
        operation_kind: kind,
        target: RecordTarget {
            kind: kind.target_kind(),
            id: (!kind.target_kind().is_global()).then(|| id(800)),
        },
    }
}
fn change() -> SingleOutcome {
    SingleOutcome::Applied {
        changes: Changes {
            fields: vec![FieldChange::Name(ValueChange {
                before: Some("before".into()),
                after: Some("after".into()),
            })],
            ..Default::default()
        },
        post_commit_failure: None,
    }
}
fn record(value: i64) -> OperationRecord {
    context(value, OperationKind::ProviderUpdate)
        .finish(change())
        .unwrap()
        .unwrap()
}

#[derive(QueryableByName, Debug, PartialEq, Eq)]
struct Stored {
    #[diesel(sql_type=BigInt)]
    id: i64,
    #[diesel(sql_type=BigInt)]
    occurred_at: i64,
    #[diesel(sql_type=BigInt)]
    actor_user_id: i64,
    #[diesel(sql_type=Text)]
    operation_kind: String,
    #[diesel(sql_type=Text)]
    result: String,
    #[diesel(sql_type=Text)]
    target_kind: String,
    #[diesel(sql_type=Nullable<BigInt>)]
    target_id: Option<i64>,
    #[diesel(sql_type=Text)]
    detail_json: String,
}
fn rows(db: &TestDatabase) -> Vec<Stored> {
    let sql = "SELECT id,occurred_at,actor_user_id,operation_kind,result,target_kind,target_id,detail_json FROM operation_audit ORDER BY id";
    if db.database_url().starts_with("postgres") {
        diesel::sql_query(sql)
            .load(&mut diesel::PgConnection::establish(db.database_url()).unwrap())
            .unwrap()
    } else {
        diesel::sql_query(sql)
            .load(&mut diesel::SqliteConnection::establish(db.database_url()).unwrap())
            .unwrap()
    }
}

async fn typed_results(db: TestDatabase) {
    // Neither the historical actor nor this deleted target needs to exist now.
    let success = record(1);
    let mut failed = context(2, OperationKind::ProviderUpdate);
    failed.target.id = None;
    let failed = failed
        .finish(SingleOutcome::Failed(FailureReason::NotFound))
        .unwrap()
        .unwrap();
    let unknown = context(3, OperationKind::ProviderUpdate)
        .finish(SingleOutcome::Unknown {
            reason: UnknownReason::CommitUnconfirmed,
            known_changes: None,
        })
        .unwrap()
        .unwrap();
    let partial = context(4, OperationKind::ModelBatchUpdate)
        .finish_batch(vec![
            BatchItem {
                target: RecordTarget {
                    kind: TargetKind::PhysicalModel,
                    id: Some(id(801)),
                },
                unresolved_public_name: None,
                outcome: BatchItemOutcome::Noop,
            },
            BatchItem {
                target: RecordTarget {
                    kind: TargetKind::PhysicalModel,
                    id: Some(id(802)),
                },
                unresolved_public_name: None,
                outcome: BatchItemOutcome::Failed {
                    reason: FailureReason::Conflict,
                },
            },
        ])
        .unwrap();
    let expected = [success, failed, unknown, partial];
    for r in &expected {
        Records::insert(&db, r.clone()).await.unwrap();
    }
    let saved = rows(&db);
    assert_eq!(saved.len(), 4);
    assert_eq!(
        saved.iter().map(|r| r.result.as_str()).collect::<Vec<_>>(),
        ["SUCCESS", "FAILED", "UNKNOWN", "PARTIAL"]
    );
    for (row, record) in saved.iter().zip(expected.iter()) {
        let record = record.input();
        assert_eq!(
            (row.id, row.occurred_at, row.actor_user_id),
            (record.id.get(), record.occurred_at, 7)
        );
        assert_eq!(
            serde_json::to_value(record.operation_kind).unwrap(),
            row.operation_kind
        );
        assert_eq!(
            serde_json::to_value(record.target_kind).unwrap(),
            row.target_kind
        );
        assert_eq!(row.target_id, record.target_id.map(EntityId::get));
        assert_eq!(
            RecordDetail::decode(row.detail_json.as_bytes()).unwrap(),
            record.detail_json
        );
    }
    // Role conversion cannot invalidate saved minimal history. The existing
    // security mutation preserves its credential/session cutover invariants.
    db.execute_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(7,'record-actor','Actor',TRUE,0,1,1,'manager','$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00','00000000-0000-4000-8000-000000000007',1);").await.unwrap();
    let converted = cyder_database::user_auth::UserAuthRepository::change_user_role(
        &db,
        cyder_database::user_auth::UserSecurityMutationInput {
            user_id: 7,
            expected: cyder_domain::user::ExpectedUserRevisions {
                revision: 0,
                credential_revision: 1,
            },
            new_epoch: "00000000-0000-4000-8000-000000000017".into(),
            now_ms: 200,
        },
        cyder_domain::user::UserRole::User,
    )
    .await
    .unwrap();
    assert!(converted.changed);
    Records::insert(&db, record(5)).await.unwrap();
    assert_eq!(&rows(&db)[..4], saved.as_slice());
    db.runtime().close_and_drain().await;
}

async fn one_insert(db: TestDatabase) {
    let (one, two) = tokio::join!(
        Records::insert(&db, record(1)),
        Records::insert(&db, record(1))
    );
    assert_eq!(usize::from(one.is_ok()) + usize::from(two.is_ok()), 1);
    assert_eq!(one.err().or(two.err()), Some(WriteError::Storage));
    let before = rows(&db);
    for sql in [
        "UPDATE operation_audit SET occurred_at=0",
        "DELETE FROM operation_audit",
    ] {
        assert!(db.execute_batch(sql).await.is_err());
        assert_eq!(rows(&db), before);
    }
    let mut changed = record(1).into_input();
    changed.occurred_at = 999;
    assert_eq!(
        Records::insert(&db, OperationRecord::try_new(changed).unwrap()).await,
        Err(WriteError::Storage)
    );
    assert_eq!(rows(&db), before);
    db.runtime().close_and_drain().await;
}

async fn safe_failures(db: TestDatabase) {
    assert_eq!(
        Records::insert_with_test_fault(&db, record(1), OperationRecordWriteFault::Serialization)
            .await,
        Err(WriteError::Serialization)
    );
    assert!(rows(&db).is_empty());
    let sql = if db.database_url().starts_with("postgres") {
        "CREATE FUNCTION phase3_record_fail() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'secret-canary-operation-record'; END $$; CREATE TRIGGER phase3_record_fail BEFORE INSERT ON operation_audit FOR EACH ROW EXECUTE FUNCTION phase3_record_fail();"
    } else {
        "CREATE TRIGGER phase3_record_fail BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'secret-canary-operation-record'); END;"
    };
    db.execute_batch(sql).await.unwrap();
    let error = Records::insert(&db, record(1)).await.unwrap_err();
    assert_eq!(error, WriteError::Storage);
    assert!(!format!("{error:?} {error}").contains("secret-canary"));
    assert!(rows(&db).is_empty());
    db.execute_batch(if db.database_url().starts_with("postgres") {
        "DROP TRIGGER phase3_record_fail ON operation_audit; DROP FUNCTION phase3_record_fail();"
    } else {
        "DROP TRIGGER phase3_record_fail;"
    })
    .await
    .unwrap();
    Records::insert(&db, record(1)).await.unwrap();
    assert_eq!(rows(&db).len(), 1);
    db.runtime().close_and_drain().await;
}

macro_rules! paired {
    ($sqlite:ident,$postgres:ident,$run:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            $run(TestDatabase::new_sqlite_default(concat!(stringify!($sqlite), ".sqlite")).await)
                .await;
        }
        #[tokio::test]
        #[ignore = "requires dedicated loopback PostgreSQL17 phase3 database"]
        async fn $postgres() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated phase3 PG17 URL");
            pg::validate_url(&url).unwrap();
            TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
            $run(TestDatabase::new_postgres(&url).await).await;
        }
    };
}
paired!(
    sqlite_typed_four_results_preserve_time_and_missing_historical_identities,
    postgres_typed_four_results_preserve_time_and_missing_historical_identities,
    typed_results
);
paired!(
    sqlite_duplicate_concurrent_insert_never_updates_an_existing_result,
    postgres_duplicate_concurrent_insert_never_updates_an_existing_result,
    one_insert
);
paired!(
    sqlite_serialization_and_real_database_errors_have_no_secret_or_partial_row,
    postgres_serialization_and_real_database_errors_have_no_secret_or_partial_row,
    safe_failures
);

#[path = "phase3_operation_records_read.rs"]
mod read;
