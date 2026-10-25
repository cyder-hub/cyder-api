//! Native Current30 Artifact, source and hit-only sensitive summaries.
#[path = "phase2_requests/query.rs"]
mod query;
use cyder_database::{
    TestDatabase,
    error::PersistenceError,
    request_artifact::{ArtifactLifecycleCursor, v22::RequestArtifactRepositoryV22 as Artifacts},
    terminal_v23::{TerminalRequestInputV23, TerminalStoreV23},
    test_support::{
        phase2_source28_postgres as pg,
        phase3_terminal::{self as fixture, input, seed},
    },
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    request_evidence::{v22::*, v23::*, *},
};
use diesel::{Connection, QueryableByName, RunQueryDsl, sql_types::BigInt};
#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type=BigInt)]
    count: i64,
}
fn scalar(db: &TestDatabase, sql: &str) -> i64 {
    if db.database_url().starts_with("postgres") {
        diesel::sql_query(sql)
            .get_result::<Count>(&mut diesel::PgConnection::establish(db.database_url()).unwrap())
            .unwrap()
            .count
    } else {
        diesel::sql_query(sql)
            .get_result::<Count>(
                &mut diesel::SqliteConnection::establish(db.database_url()).unwrap(),
            )
            .unwrap()
            .count
    }
}
async fn fresh_pg() -> TestDatabase {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    TestDatabase::new_postgres(&url).await
}
fn request(record: i64) -> RequestRecordId {
    RequestRecordId::parse(uuid::Uuid::from_u128(record as u128).to_string()).unwrap()
}
fn captures(record: i64, backend: ArtifactStorageBackendV4) -> Vec<ArtifactInitialManifestV4> {
    let request = request(record);
    vec![
        ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
            request_id: request.clone(),
            artifact_kind: ArtifactKindV4::DownstreamRequest,
            content_type: ArtifactContentTypeV4::Json,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: 2,
            stored_size_bytes: 22,
            content_sha256: "a".repeat(64),
            object_sha256: "b".repeat(64),
            storage_backend: backend,
            object_key: ArtifactObjectKeyV1::for_request(
                &request,
                ArtifactKindV4::DownstreamRequest,
            ),
            captured_at: 105,
        })
        .unwrap(),
        ArtifactInitialManifestV4::try_partial(PartialArtifactManifestInputV4 {
            request_id: request.clone(),
            artifact_kind: ArtifactKindV4::UpstreamRequest,
            partial_reason: ArtifactPartialReasonV4::Timeout,
            content_type: ArtifactContentTypeV4::Binary,
            content_encoding: ArtifactContentEncodingV4::Gzip,
            original_size_bytes: 2,
            stored_size_bytes: 22,
            content_sha256: "a".repeat(64),
            object_sha256: "b".repeat(64),
            storage_backend: backend,
            object_key: ArtifactObjectKeyV1::for_request(&request, ArtifactKindV4::UpstreamRequest),
            captured_at: 105,
        })
        .unwrap(),
        ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: request.clone(),
            artifact_kind: ArtifactKindV4::UpstreamResponse,
            failure_code: ArtifactFailureCodeV4::BodyReadFailed,
            content_type: ArtifactContentTypeV4::Unknown,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: None,
            captured_at: 105,
        })
        .unwrap(),
        ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
            request_id: request.clone(),
            artifact_kind: ArtifactKindV4::DownstreamResponse,
            content_type: ArtifactContentTypeV4::Text,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: 2,
            stored_size_bytes: 22,
            content_sha256: "a".repeat(64),
            object_sha256: "b".repeat(64),
            storage_backend: backend,
            object_key: ArtifactObjectKeyV1::for_request(
                &request,
                ArtifactKindV4::DownstreamResponse,
            ),
            captured_at: 105,
        })
        .unwrap(),
    ]
}
async fn persist(
    db: &TestDatabase,
    record: i64,
    captures: &[ArtifactInitialManifestV4],
    auxiliary: bool,
) {
    let value = input(record, AccountingMode::CostOnly, None);
    let mut graph = value.terminal().input().clone();
    graph.data.detail_json.downstream_http_status = Some(200);
    graph.record.request_source = if auxiliary {
        RequestSourceV23::AdminDiagnostic
    } else {
        RequestSourceV23::Standard
    };
    graph.artifacts = captures
        .iter()
        .map(|c| {
            RequestArtifactV22::from_capture(graph.record.record_id, &graph.record.request_id, c)
                .unwrap()
        })
        .collect();
    TerminalStoreV23::persist(
        db,
        TerminalRequestInputV23::new(
            TerminalRecordV23::try_new(graph).unwrap(),
            value.usage().clone(),
            value.pricing().cloned().map(Box::new),
            auxiliary.then(|| fixture::sensitive(record)),
        ),
    )
    .await
    .unwrap();
}
async fn metadata(db: TestDatabase) {
    seed(&db, AccountingMode::CostOnly, false).await;
    for (record, backend) in [
        (9800, ArtifactStorageBackendV4::Local),
        (9801, ArtifactStorageBackendV4::S3),
    ] {
        let captured = captures(record, backend);
        persist(&db, record, &captured, false).await;
        let context = Artifacts::get_record_context(&db, request(record).as_str())
            .await
            .unwrap();
        assert_eq!(context.record_format_version, 23);
        assert_eq!(context.downstream_http_status, Some(200));
        assert_eq!(context.artifacts.len(), 4);
        for (stored, original) in context.artifacts.iter().zip(&captured) {
            assert_eq!(
                stored.metadata,
                RequestArtifactV22::from_capture(
                    FactIdV22::try_new(record).unwrap(),
                    &request(record),
                    original
                )
                .unwrap()
            );
            assert_eq!(
                stored.metadata.capture_outcome(),
                original.capture_outcome()
            );
            assert_eq!(
                Artifacts::final_reference_exists(&db, &request(record), original.artifact_kind())
                    .await
                    .unwrap(),
                original.failure_code().is_none()
            );
            assert_eq!(
                ArtifactObjectKeyV1::for_request(&stored.request_id, stored.metadata.artifact_kind),
                ArtifactObjectKeyV1::for_request(original.request_id(), original.artifact_kind())
            );
        }
    }
    assert!(
        Artifacts::backend_mismatch_exists(&db, ArtifactStorageBackendV4::Local)
            .await
            .unwrap()
    );
    persist(&db, 9802, &[], false).await;
    assert!(
        Artifacts::get_record_context(&db, request(9802).as_str())
            .await
            .unwrap()
            .artifacts
            .is_empty()
    );
    assert!(
        !Artifacts::final_reference_exists(&db, &request(9802), ArtifactKindV4::DownstreamRequest)
            .await
            .unwrap()
    );
    assert!(matches!(
        Artifacts::get_record_context(&db, request(9899).as_str()).await,
        Err(PersistenceError::NotFound(_))
    ));
    db.runtime().close_and_drain().await;
}
async fn lifecycle(db: TestDatabase) {
    seed(&db, AccountingMode::CostOnly, false).await;
    persist(
        &db,
        9810,
        &captures(9810, ArtifactStorageBackendV4::Local),
        false,
    )
    .await;
    if db.database_url().starts_with("postgres") {
        db.execute_transactional_fixture_batch("CREATE FUNCTION phase2_reject_same_artifact_state() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.object_state=OLD.object_state THEN RAISE EXCEPTION 'same-value Artifact UPDATE'; END IF; RETURN NEW; END; $$; CREATE TRIGGER reject_same_artifact_state BEFORE UPDATE ON request_artifact FOR EACH ROW EXECUTE FUNCTION phase2_reject_same_artifact_state();".to_owned()).await.unwrap();
    } else {
        db.execute_batch("CREATE TRIGGER reject_same_artifact_state BEFORE UPDATE ON request_artifact WHEN NEW.object_state=OLD.object_state BEGIN SELECT RAISE(ABORT,'same-value Artifact UPDATE'); END;").await.unwrap();
    }
    let req = request(9810);
    let kind = ArtifactKindV4::DownstreamRequest;
    assert!(
        Artifacts::verify_state(&db, &req, kind, ArtifactObjectStateV4::Present, 111)
            .await
            .unwrap()
    );
    assert!(
        Artifacts::verify_state(&db, &req, kind, ArtifactObjectStateV4::Present, 112)
            .await
            .unwrap()
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT object_state_updated_at AS count FROM request_artifact WHERE request_record_id=9810 AND artifact_kind='DOWNSTREAM_REQUEST'"
        ),
        105
    );
    assert!(
        Artifacts::transition_state(
            &db,
            &req,
            kind,
            ArtifactObjectStateV4::Present,
            ArtifactObjectStateV4::Missing,
            113
        )
        .await
        .unwrap()
    );
    assert!(
        !Artifacts::verify_state(&db, &req, kind, ArtifactObjectStateV4::Present, 114)
            .await
            .unwrap()
    );
    assert!(
        Artifacts::verify_state(&db, &req, kind, ArtifactObjectStateV4::Missing, 114)
            .await
            .unwrap()
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT object_state_updated_at AS count FROM request_artifact WHERE request_record_id=9810 AND artifact_kind='DOWNSTREAM_REQUEST'"
        ),
        114
    );
    assert!(
        Artifacts::transition_state(
            &db,
            &req,
            kind,
            ArtifactObjectStateV4::Present,
            ArtifactObjectStateV4::Corrupt,
            115
        )
        .await
        .unwrap()
    );
    assert!(
        !Artifacts::verify_state(&db, &req, kind, ArtifactObjectStateV4::Present, 116)
            .await
            .unwrap()
    );
    assert!(
        Artifacts::transition_state(
            &db,
            &req,
            kind,
            ArtifactObjectStateV4::Corrupt,
            ArtifactObjectStateV4::Present,
            117
        )
        .await
        .is_err()
    );
    // Partial objects remain references even while missing or corrupt.
    assert!(
        Artifacts::final_reference_exists(&db, &req, ArtifactKindV4::UpstreamRequest)
            .await
            .unwrap()
    );
    let mut cursor = None;
    let mut found = std::collections::BTreeSet::new();
    loop {
        let page = Artifacts::list_present(&db, cursor, 1).await.unwrap();
        if page.is_empty() {
            break;
        }
        assert_eq!(page.len(), 1);
        let row = &page[0];
        assert!(found.insert(row.metadata.artifact_kind.as_str()));
        cursor = Some(ArtifactLifecycleCursor {
            request_record_id: row.metadata.request_record_id.get(),
            artifact_kind: row.metadata.artifact_kind,
        });
    }
    assert_eq!(found.len(), 2);
    assert!(!found.contains(kind.as_str()));
    db.runtime().close_and_drain().await;
}
async fn adjuncts(db: TestDatabase) {
    seed(&db, AccountingMode::CostOnly, false).await;
    persist(&db, 9820, &[], true).await;
    persist(&db, 9821, &[], false).await;
    use cyder_database::query_v2::v22::RequestQueryRepositoryV22 as Query;
    let formal = Query::get_request(&db, request(9820).as_str().into())
        .await
        .unwrap();
    assert_eq!(formal.record.model_version_id, Some(11));
    assert_eq!(formal.record.request_source, "ADMIN_DIAGNOSTIC");
    assert_eq!(formal.data.record_format_version, 23);
    assert_eq!(formal.data.request_transform_status, "UNKNOWN");
    assert_eq!(formal.data.response_transform_status, "UNKNOWN");
    let summary =
        cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
            &db,
            request(9820).as_str().into(),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(summary.input().user_id, 7);
    let ordinary = Query::get_request(&db, request(9821).as_str().into())
        .await
        .unwrap();
    assert_eq!(ordinary.record.request_source, "STANDARD");
    assert_eq!(ordinary.record.api_key_id, formal.record.api_key_id);
    assert!(
        cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
            &db,
            request(9821).as_str().into()
        )
        .await
        .unwrap()
        .is_none()
    );
    let catalog = if db.database_url().starts_with("postgres") {
        "SELECT COUNT(*) AS count FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace WHERE n.nspname='public' AND c.relkind IN ('r','p') AND c.relname IN ('request_diagnostic_context','request_transform_issue_projection','request_transform_segment_projection')"
    } else {
        "SELECT COUNT(*) AS count FROM sqlite_master WHERE type='table' AND name IN ('request_diagnostic_context','request_transform_issue_projection','request_transform_segment_projection')"
    };
    assert_eq!(scalar(&db, catalog), 0);
    db.runtime().close_and_drain().await;
}
macro_rules! paired {
    ($sq:ident,$pg:ident,$case:ident) => {
        #[tokio::test]
        async fn $sq() {
            $case(TestDatabase::new_sqlite_default(concat!(stringify!($sq), ".sqlite")).await)
                .await;
        }
        #[tokio::test]
        #[ignore = "requires owned phase2 PostgreSQL17 fixture"]
        async fn $pg() {
            $case(fresh_pg().await).await;
        }
    };
}
paired!(
    sqlite_artifact_metadata_and_missing_stage_are_native,
    postgres17_artifact_metadata_and_missing_stage_are_native,
    metadata
);
paired!(
    sqlite_artifact_verification_reads_present_and_cas_changes_real_states,
    postgres17_artifact_verification_reads_present_and_cas_changes_real_states,
    lifecycle
);
paired!(
    sqlite_formal_and_hit_only_adjuncts_share_native_request_graph,
    postgres17_formal_and_hit_only_adjuncts_share_native_request_graph,
    adjuncts
);
