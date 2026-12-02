use crate::support::{rows, seed_request_owner, snapshot};
use cyder_database::{
    TestDatabase,
    error::PersistenceError,
    request_artifact::{ArtifactLifecycleCursor, RequestArtifactRepository as Artifacts},
};
use cyder_domain::request_evidence::{
    ArtifactKind as Kind, ArtifactObjectState as State, ArtifactStorageBackend as Backend,
    RequestRecordId,
};

const REQUEST: &str = "11111111-1111-4111-8111-111111111111";
const NOW: i64 = 1_800_000_000_000;
const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
fn request() -> RequestRecordId {
    RequestRecordId::parse(REQUEST).unwrap()
}

async fn seed(db: &TestDatabase) {
    seed_request_owner(db, "artifact-owner", NOW).await;
    // Root/data circular ownership is committed atomically, including fixtures.
    db.execute_batch("BEGIN; INSERT INTO request_record(record_id,request_id,user_id,api_key_id,api_key_credential_id,operation,downstream_protocol,status,visibility,upstream_outcome,actual_response_mode,received_at,persisted_at,total_duration_ms,request_source) SELECT 1002,'22222222-2222-4222-8222-222222222222',user_id,api_key_id,api_key_credential_id,operation,downstream_protocol,status,visibility,upstream_outcome,actual_response_mode,received_at,persisted_at,total_duration_ms,request_source FROM request_record WHERE record_id=1001; INSERT INTO request_record_data(request_record_id,primary_pricing_status,primary_cost_status,primary_wallet_settlement_status,request_transform_status,response_transform_status,detail_json,billing_json) VALUES(1002,'NOT_BILLABLE','NOT_BILLABLE','NOT_REQUIRED','NOT_EXECUTED','NOT_EXECUTED','{}','{}'); COMMIT;").await.unwrap();
}

async fn capture(db: &TestDatabase, kind: Kind, backend: Option<Backend>, partial: bool) {
    let (backend, state, partial, failure, original, stored, sha_a, sha_b) = match backend {
        Some(backend) => (
            format!("'{}'", backend.as_str()),
            "PRESENT",
            if partial { "'TIMEOUT'" } else { "NULL" },
            "NULL",
            "0",
            "20",
            format!("'{SHA_A}'"),
            format!("'{SHA_B}'"),
        ),
        None => (
            "NULL".into(),
            "NOT_CREATED",
            "NULL",
            "'BODY_READ_FAILED'",
            "NULL",
            "NULL",
            "NULL".into(),
            "NULL".into(),
        ),
    };
    db.execute_batch(format!("INSERT INTO request_artifact VALUES(1001,'{}',{backend},'{state}',{NOW},{NOW},{partial},{failure},'JSON','IDENTITY',{original},{stored},{sha_a},{sha_b})",kind.as_str())).await.unwrap();
}

async fn native_metadata_context_and_safe_debug(db: TestDatabase) {
    assert!(matches!(
        Artifacts::get_record_context(&db, REQUEST).await,
        Err(PersistenceError::NotFound(None))
    ));
    assert_eq!(
        rows(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        ["0"]
    );
    seed(&db).await;
    // Insert out of semantic order; the UI receives canonical request/response order.
    capture(&db, Kind::DownstreamResponse, Some(Backend::S3), true).await;
    capture(&db, Kind::UpstreamRequest, None, false).await;
    capture(&db, Kind::UpstreamResponse, Some(Backend::S3), false).await;
    capture(&db, Kind::DownstreamRequest, Some(Backend::Local), false).await;
    let context = Artifacts::get_record_context(&db, REQUEST).await.unwrap();
    assert_eq!(context.operation.as_str(), "CONVERSATION");
    assert_eq!(context.actual_response_mode.as_str(), "NOT_FORMED");
    assert_eq!(context.downstream_http_status, Some(502));
    assert_eq!(
        context
            .artifacts
            .iter()
            .map(|a| a.metadata.artifact_kind)
            .collect::<Vec<_>>(),
        Kind::ALL
    );
    for artifact in &context.artifacts {
        assert_eq!(artifact.request_id, request());
        assert_eq!(artifact.metadata.request_record_id.get(), 1001);
        artifact.metadata.validate_for_request(&request()).unwrap();
        let debug = format!("{artifact:?}");
        assert!(!debug.contains(SHA_A));
        assert!(!debug.contains(SHA_B));
        assert!(!debug.contains(REQUEST));
        assert!(!debug.contains("object_key"));
    }
    let complete = &context.artifacts[0].metadata;
    assert_eq!(complete.content_sha256.as_deref(), Some(SHA_A));
    assert_eq!(complete.object_sha256.as_deref(), Some(SHA_B));
    assert_eq!(complete.storage_backend, Some(Backend::Local));
    let failed = &context.artifacts[1].metadata;
    assert_eq!(failed.storage_backend, None);
    assert_eq!(failed.object_state, State::NotCreated);
    assert!(failed.failure_code.is_some());
    assert_eq!(failed.stored_size_bytes, None);
    assert!(context.artifacts[3].metadata.partial_reason.is_some());
    assert!(
        Artifacts::backend_mismatch_exists(&db, Backend::Local)
            .await
            .unwrap()
    );
    assert!(
        Artifacts::backend_mismatch_exists(&db, Backend::S3)
            .await
            .unwrap()
    );
    let columns = if db.database_url().starts_with("postgres") {
        "SELECT column_name AS value FROM information_schema.columns WHERE table_schema='public' AND table_name='request_artifact' ORDER BY ordinal_position"
    } else {
        "SELECT name AS value FROM pragma_table_info('request_artifact') ORDER BY cid"
    };
    assert_eq!(
        rows(&db, columns),
        [
            "request_record_id",
            "artifact_kind",
            "storage_backend",
            "object_state",
            "object_state_updated_at",
            "captured_at",
            "partial_reason",
            "failure_code",
            "content_type",
            "content_encoding",
            "original_size_bytes",
            "stored_size_bytes",
            "content_sha256",
            "object_sha256"
        ]
    );
    db.runtime().close_and_drain().await;
}

async fn lifecycle_cas_monotone_time_and_immutable_capture(db: TestDatabase) {
    seed(&db).await;
    capture(&db, Kind::DownstreamRequest, Some(Backend::Local), false).await;
    capture(&db, Kind::UpstreamRequest, None, false).await;
    let before = snapshot(&db);
    assert!(
        Artifacts::verify_state(
            &db,
            &request(),
            Kind::DownstreamRequest,
            State::Present,
            NOW + 10
        )
        .await
        .unwrap()
    );
    assert_eq!(
        snapshot(&db),
        before,
        "successful verification is read-only"
    );
    assert!(
        !Artifacts::verify_state(
            &db,
            &request(),
            Kind::DownstreamRequest,
            State::Present,
            NOW - 1
        )
        .await
        .unwrap()
    );
    assert!(
        !Artifacts::transition_state(
            &db,
            &request(),
            Kind::DownstreamRequest,
            State::Present,
            State::Missing,
            NOW - 1
        )
        .await
        .unwrap()
    );
    assert!(
        Artifacts::transition_state(
            &db,
            &request(),
            Kind::DownstreamRequest,
            State::Present,
            State::Missing,
            NOW + 1
        )
        .await
        .unwrap()
    );
    assert!(
        !Artifacts::transition_state(
            &db,
            &request(),
            Kind::DownstreamRequest,
            State::Present,
            State::Missing,
            NOW + 2
        )
        .await
        .unwrap()
    );
    assert!(
        Artifacts::final_reference_exists(&db, &request(), Kind::DownstreamRequest)
            .await
            .unwrap()
    );
    assert!(
        Artifacts::list_present(&db, None, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        Artifacts::verify_state(
            &db,
            &request(),
            Kind::DownstreamRequest,
            State::Missing,
            NOW + 2
        )
        .await
        .unwrap()
    );
    assert!(
        Artifacts::transition_state(
            &db,
            &request(),
            Kind::DownstreamRequest,
            State::Present,
            State::Corrupt,
            NOW + 3
        )
        .await
        .unwrap()
    );
    assert!(
        Artifacts::final_reference_exists(&db, &request(), Kind::DownstreamRequest)
            .await
            .unwrap()
    );
    let changed = snapshot(&db);
    for (expected, next, at) in [
        (State::Corrupt, State::Present, NOW + 4),
        (State::NotCreated, State::Present, NOW + 4),
        (State::Missing, State::Missing, NOW + 4),
        (State::Present, State::Missing, -1),
        (
            State::Present,
            State::Missing,
            cyder_domain::request_evidence::facts::MAX_SAFE_INTEGER + 1,
        ),
    ] {
        assert!(matches!(
            Artifacts::transition_state(
                &db,
                &request(),
                Kind::DownstreamRequest,
                expected,
                next,
                at
            )
            .await,
            Err(PersistenceError::ParamInvalid(_))
        ));
    }
    assert!(
        !Artifacts::final_reference_exists(&db, &request(), Kind::UpstreamRequest)
            .await
            .unwrap()
    );
    assert!(
        !Artifacts::verify_state(
            &db,
            &request(),
            Kind::UpstreamRequest,
            State::Present,
            NOW + 4
        )
        .await
        .unwrap()
    );
    for assignment in [
        "request_record_id=1002",
        "artifact_kind='DOWNSTREAM_RESPONSE'",
        "storage_backend='S3'",
        "captured_at=captured_at-1",
        "partial_reason='TIMEOUT'",
        "failure_code='BODY_READ_FAILED'",
        "content_type='TEXT'",
        "content_encoding='GZIP'",
        "original_size_bytes=1",
        "stored_size_bytes=21",
        "content_sha256='cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc'",
        "object_sha256='dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd'",
        "object_state_updated_at=object_state_updated_at+1",
        "object_state='PRESENT',object_state_updated_at=0",
    ] {
        assert!(
            db.execute_batch(format!(
                "UPDATE request_artifact SET {assignment} WHERE artifact_kind='DOWNSTREAM_REQUEST'"
            ))
            .await
            .is_err(),
            "{assignment}"
        );
        assert_eq!(snapshot(&db), changed);
    }
    let after = Artifacts::get_record_context(&db, REQUEST)
        .await
        .unwrap()
        .artifacts
        .remove(0)
        .metadata;
    let mut expected = before["request_artifact"].1.clone();
    let mut actual = changed["request_artifact"].1.clone();
    expected.sort();
    actual.sort();
    assert_ne!(actual, expected);
    assert_eq!(after.object_state, State::Corrupt);
    assert_eq!(after.object_state_updated_at, NOW + 3);
    assert_eq!(after.captured_at, NOW);
    assert_eq!(after.content_sha256.as_deref(), Some(SHA_A));
    assert_eq!(after.object_sha256.as_deref(), Some(SHA_B));
    db.runtime().close_and_drain().await;
}

async fn bounded_scan_orphan_protection_and_closed_capture(db: TestDatabase) {
    seed(&db).await;
    for kind in Kind::ALL {
        capture(&db, kind, Some(Backend::Local), false).await;
    }
    assert!(
        !Artifacts::backend_mismatch_exists(&db, Backend::Local)
            .await
            .unwrap()
    );
    assert!(
        Artifacts::backend_mismatch_exists(&db, Backend::S3)
            .await
            .unwrap()
    );
    assert!(
        Artifacts::list_present(&db, None, 0)
            .await
            .unwrap()
            .is_empty()
    );
    let first = Artifacts::list_present(&db, None, 2).await.unwrap();
    assert_eq!(first.len(), 2);
    let last = first.last().unwrap();
    let second = Artifacts::list_present(
        &db,
        Some(ArtifactLifecycleCursor {
            request_record_id: last.metadata.request_record_id.get(),
            artifact_kind: last.metadata.artifact_kind,
        }),
        2,
    )
    .await
    .unwrap();
    let kinds = first
        .into_iter()
        .chain(second)
        .map(|a| a.metadata.artifact_kind)
        .collect::<Vec<_>>();
    assert_eq!(kinds.len(), 4);
    assert_eq!(
        kinds
            .iter()
            .map(|k| k.as_str())
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4
    );
    let present = snapshot(&db);
    // Each case is rejected by native capture constraints; no row is rewritten.
    for values in [
        "1002,'DOWNSTREAM_REQUEST','LOCAL','PRESENT',1,1,NULL,NULL,'JSON','IDENTITY',0,20,NULL,NULL",
        "1002,'DOWNSTREAM_REQUEST','LOCAL','NOT_CREATED',1,1,NULL,'BODY_READ_FAILED','JSON','IDENTITY',NULL,NULL,NULL,NULL",
        "1002,'DOWNSTREAM_REQUEST','LOCAL','PRESENT',0,1,NULL,NULL,'JSON','IDENTITY',0,20,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb'",
    ] {
        assert!(
            db.execute_batch(format!("INSERT INTO request_artifact VALUES({values})"))
                .await
                .is_err()
        );
        assert_eq!(snapshot(&db), present);
    }
    // Positive control uses the same existing owner and free composite key.
    db.execute_batch(format!("INSERT INTO request_artifact VALUES(1002,'DOWNSTREAM_REQUEST','LOCAL','PRESENT',{NOW},{NOW},NULL,NULL,'JSON','IDENTITY',0,20,'{SHA_A}','{SHA_B}')")).await.unwrap();
    for kind in Kind::ALL {
        assert!(
            Artifacts::final_reference_exists(&db, &request(), kind)
                .await
                .unwrap()
        );
    }
    db.runtime().close_and_drain().await;
}

macro_rules! both {
    ($sqlite:ident, $postgres:ident, $body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let mut fixture = crate::bootstrap::Fixture::new(false);
            $body(fixture.repository().await).await;
        }
        #[tokio::test]
        #[ignore = "requires owned isolated PostgreSQL test resource; run serially"]
        async fn $postgres() {
            let mut fixture = crate::bootstrap::Fixture::new(true);
            $body(fixture.repository().await).await;
        }
    };
}
both!(
    sqlite_native_metadata_context_and_safe_debug,
    postgres_native_metadata_context_and_safe_debug,
    native_metadata_context_and_safe_debug
);
both!(
    sqlite_lifecycle_cas_monotone_time_and_immutable_capture,
    postgres_lifecycle_cas_monotone_time_and_immutable_capture,
    lifecycle_cas_monotone_time_and_immutable_capture
);
both!(
    sqlite_bounded_scan_orphan_protection_and_closed_capture,
    postgres_bounded_scan_orphan_protection_and_closed_capture,
    bounded_scan_orphan_protection_and_closed_capture
);
