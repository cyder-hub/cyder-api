use super::*;
use cyder_database::{
    error::PersistenceError,
    request_artifact::{ArtifactLifecycleCursor, RequestArtifactRepository as Artifacts},
};
use cyder_domain::request_evidence::*;
use fixture::{input, seed};

fn request(record: i64) -> RequestRecordId {
    RequestRecordId::parse(uuid::Uuid::from_u128(record as u128).to_string()).unwrap()
}
fn captures(record: i64, backend: ArtifactStorageBackend) -> Vec<ArtifactInitialManifest> {
    let request = request(record);
    vec![
        ArtifactInitialManifest::try_complete(CompleteArtifactManifestInput {
            request_id: request.clone(),
            artifact_kind: ArtifactKind::DownstreamRequest,
            content_type: ArtifactContentType::Json,
            content_encoding: ArtifactContentEncoding::Identity,
            original_size_bytes: 2,
            stored_size_bytes: 22,
            content_sha256: "a".repeat(64),
            object_sha256: "b".repeat(64),
            storage_backend: backend,
            object_key: ArtifactObjectKey::for_request(&request, ArtifactKind::DownstreamRequest),
            captured_at: 105,
        })
        .unwrap(),
        ArtifactInitialManifest::try_partial(PartialArtifactManifestInput {
            request_id: request.clone(),
            artifact_kind: ArtifactKind::UpstreamRequest,
            partial_reason: ArtifactPartialReason::Timeout,
            content_type: ArtifactContentType::Binary,
            content_encoding: ArtifactContentEncoding::Gzip,
            original_size_bytes: 2,
            stored_size_bytes: 22,
            content_sha256: "a".repeat(64),
            object_sha256: "b".repeat(64),
            storage_backend: backend,
            object_key: ArtifactObjectKey::for_request(&request, ArtifactKind::UpstreamRequest),
            captured_at: 105,
        })
        .unwrap(),
        ArtifactInitialManifest::try_failed(FailedArtifactManifestInput {
            request_id: request.clone(),
            artifact_kind: ArtifactKind::UpstreamResponse,
            failure_code: ArtifactFailureCode::BodyReadFailed,
            content_type: ArtifactContentType::Unknown,
            content_encoding: ArtifactContentEncoding::Identity,
            original_size_bytes: None,
            captured_at: 105,
        })
        .unwrap(),
        ArtifactInitialManifest::try_complete(CompleteArtifactManifestInput {
            request_id: request.clone(),
            artifact_kind: ArtifactKind::DownstreamResponse,
            content_type: ArtifactContentType::Text,
            content_encoding: ArtifactContentEncoding::Identity,
            original_size_bytes: 2,
            stored_size_bytes: 22,
            content_sha256: "a".repeat(64),
            object_sha256: "b".repeat(64),
            storage_backend: backend,
            object_key: ArtifactObjectKey::for_request(&request, ArtifactKind::DownstreamResponse),
            captured_at: 105,
        })
        .unwrap(),
    ]
}
async fn persist(
    db: &TestDatabase,
    record: i64,
    captures: &[ArtifactInitialManifest],
    auxiliary: bool,
) {
    let value = input(record, AccountingMode::CostOnly, None);
    let mut graph = value.terminal().input().clone();
    graph.data.detail_json.downstream_http_status = Some(200);
    graph.record.request_source = if auxiliary {
        RequestSource::AdminDiagnostic
    } else {
        RequestSource::Standard
    };
    graph.artifacts = captures
        .iter()
        .map(|c| {
            RequestArtifactFact::from_capture(graph.record.record_id, &graph.record.request_id, c)
                .unwrap()
        })
        .collect();
    TerminalStore::persist(
        db,
        TerminalRequestInput::new(
            TerminalRecord::try_new(graph).unwrap(),
            value.rated().clone(),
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
        (9800, ArtifactStorageBackend::Local),
        (9801, ArtifactStorageBackend::S3),
    ] {
        let captured = captures(record, backend);
        persist(&db, record, &captured, false).await;
        let context = Artifacts::get_record_context(&db, request(record).as_str())
            .await
            .unwrap();
        assert_eq!(context.downstream_http_status, Some(200));
        assert_eq!(context.artifacts.len(), 4);
        for (stored, original) in context.artifacts.iter().zip(&captured) {
            assert_eq!(
                stored.metadata,
                RequestArtifactFact::from_capture(
                    FactId::try_new(record).unwrap(),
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
                ArtifactObjectKey::for_request(&stored.request_id, stored.metadata.artifact_kind),
                ArtifactObjectKey::for_request(original.request_id(), original.artifact_kind())
            );
        }
    }
    assert!(
        Artifacts::backend_mismatch_exists(&db, ArtifactStorageBackend::Local)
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
        !Artifacts::final_reference_exists(&db, &request(9802), ArtifactKind::DownstreamRequest)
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
        &captures(9810, ArtifactStorageBackend::Local),
        false,
    )
    .await;
    if db.database_url().starts_with("postgres") {
        db.execute_transactional_fixture_batch("CREATE FUNCTION synthetic_reject_same_artifact_state() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.object_state=OLD.object_state THEN RAISE EXCEPTION 'same-value Artifact UPDATE'; END IF; RETURN NEW; END; $$; CREATE TRIGGER reject_same_artifact_state BEFORE UPDATE ON request_artifact FOR EACH ROW EXECUTE FUNCTION synthetic_reject_same_artifact_state();".to_owned()).await.unwrap();
    } else {
        db.execute_batch("CREATE TRIGGER reject_same_artifact_state BEFORE UPDATE ON request_artifact WHEN NEW.object_state=OLD.object_state BEGIN SELECT RAISE(ABORT,'same-value Artifact UPDATE'); END;").await.unwrap();
    }
    let req = request(9810);
    let kind = ArtifactKind::DownstreamRequest;
    assert!(
        Artifacts::verify_state(&db, &req, kind, ArtifactObjectState::Present, 111)
            .await
            .unwrap()
    );
    assert!(
        Artifacts::verify_state(&db, &req, kind, ArtifactObjectState::Present, 112)
            .await
            .unwrap()
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT object_state_updated_at AS value FROM request_artifact WHERE request_record_id=9810 AND artifact_kind='DOWNSTREAM_REQUEST'"
        ),
        105
    );
    assert!(
        Artifacts::transition_state(
            &db,
            &req,
            kind,
            ArtifactObjectState::Present,
            ArtifactObjectState::Missing,
            113
        )
        .await
        .unwrap()
    );
    assert!(
        !Artifacts::verify_state(&db, &req, kind, ArtifactObjectState::Present, 114)
            .await
            .unwrap()
    );
    assert!(
        Artifacts::verify_state(&db, &req, kind, ArtifactObjectState::Missing, 114)
            .await
            .unwrap()
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT object_state_updated_at AS value FROM request_artifact WHERE request_record_id=9810 AND artifact_kind='DOWNSTREAM_REQUEST'"
        ),
        114
    );
    assert!(
        Artifacts::transition_state(
            &db,
            &req,
            kind,
            ArtifactObjectState::Present,
            ArtifactObjectState::Corrupt,
            115
        )
        .await
        .unwrap()
    );
    assert!(
        !Artifacts::verify_state(&db, &req, kind, ArtifactObjectState::Present, 116)
            .await
            .unwrap()
    );
    assert!(
        Artifacts::transition_state(
            &db,
            &req,
            kind,
            ArtifactObjectState::Corrupt,
            ArtifactObjectState::Present,
            117
        )
        .await
        .is_err()
    );
    // Partial objects remain references even while missing or corrupt.
    assert!(
        Artifacts::final_reference_exists(&db, &req, ArtifactKind::UpstreamRequest)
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
    use cyder_database::query::RequestQueryRepository as Query;
    let formal = Query::get_request(&db, request(9820).as_str().into())
        .await
        .unwrap();
    assert_eq!(formal.record.model_version_id, Some(11));
    assert_eq!(formal.record.request_source, "ADMIN_DIAGNOSTIC");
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
    db.runtime().close_and_drain().await;
}

both!(
    sqlite_artifact_metadata_and_missing_stage,
    postgres_artifact_metadata_and_missing_stage,
    metadata
);
both!(
    sqlite_artifact_verification_and_cas_lifecycle,
    postgres_artifact_verification_and_cas_lifecycle,
    lifecycle
);
both!(
    sqlite_formal_source_and_hit_only_summary,
    postgres_formal_source_and_hit_only_summary,
    adjuncts
);
