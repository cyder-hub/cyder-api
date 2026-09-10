use super::*;

async fn assert_artifact_lifecycle_repository_contract(
    database: &TestDatabase,
    request_id_value: &str,
) {
    let runtime = database.runtime();
    let envelope = full_diagnostic_envelope(models_list_record_fixture(
        request_id_value,
        1_700_000_000_000,
    ));
    RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
        .await
        .expect("Artifact lifecycle fixture should persist");
    let request_id = RequestRecordId::parse(request_id_value).unwrap();
    let initial = RequestRecordRepository::get_artifact_by_request_and_kind(
        runtime.as_ref(),
        &request_id,
        ArtifactKindV4::DownstreamRequest,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(initial.object_state, ArtifactObjectStateV4::Present);
    assert_eq!(initial.last_verified_at, None);
    assert!(
        RequestRecordRepository::final_artifact_reference_exists(
            runtime.as_ref(),
            &request_id,
            ArtifactKindV4::DownstreamRequest,
        )
        .await
        .unwrap()
    );
    assert!(
        !RequestRecordRepository::final_artifact_reference_exists(
            runtime.as_ref(),
            &request_id,
            ArtifactKindV4::UpstreamRequest,
        )
        .await
        .unwrap()
    );

    let batch = RequestRecordRepository::list_present_artifacts(runtime.as_ref(), None, 1)
        .await
        .unwrap();
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].request_id, request_id);
    let cursor = ArtifactLifecycleCursor {
        request_record_id: batch[0].artifact.request_record_id,
        artifact_kind: batch[0].artifact.initial_manifest.artifact_kind(),
    };
    assert!(
        RequestRecordRepository::list_present_artifacts(runtime.as_ref(), Some(cursor), 1)
            .await
            .unwrap()
            .is_empty()
    );

    assert!(
        RequestRecordRepository::transition_artifact_state(
            runtime.as_ref(),
            &request_id,
            ArtifactKindV4::DownstreamRequest,
            ArtifactObjectStateV4::Present,
            ArtifactObjectStateV4::Missing,
            1_700_000_000_100,
        )
        .await
        .unwrap()
    );
    assert!(
        !RequestRecordRepository::transition_artifact_state(
            runtime.as_ref(),
            &request_id,
            ArtifactKindV4::DownstreamRequest,
            ArtifactObjectStateV4::Present,
            ArtifactObjectStateV4::Corrupt,
            1_700_000_000_101,
        )
        .await
        .unwrap(),
        "stale expected state must not overwrite a newer lifecycle state"
    );
    assert!(
        RequestRecordRepository::verify_artifact_state(
            runtime.as_ref(),
            &request_id,
            ArtifactKindV4::DownstreamRequest,
            ArtifactObjectStateV4::Missing,
            1_700_000_000_200,
        )
        .await
        .unwrap()
    );
    assert!(
        RequestRecordRepository::verify_artifact_state(
            runtime.as_ref(),
            &request_id,
            ArtifactKindV4::DownstreamRequest,
            ArtifactObjectStateV4::Present,
            1_700_000_000_300,
        )
        .await
        .unwrap()
    );
    assert!(
        !RequestRecordRepository::verify_artifact_state(
            runtime.as_ref(),
            &request_id,
            ArtifactKindV4::DownstreamRequest,
            ArtifactObjectStateV4::Present,
            1_700_000_000_250,
        )
        .await
        .unwrap(),
        "an older concurrent verification must become a no-op"
    );
    let verified = RequestRecordRepository::get_artifact_by_request_and_kind(
        runtime.as_ref(),
        &request_id,
        ArtifactKindV4::DownstreamRequest,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(verified.object_state, ArtifactObjectStateV4::Present);
    assert_eq!(verified.object_state_updated_at, 1_700_000_000_200);
    assert_eq!(verified.last_verified_at, Some(1_700_000_000_300));
    assert_eq!(verified.initial_manifest, initial.initial_manifest);

    assert!(
        RequestRecordRepository::transition_artifact_state(
            runtime.as_ref(),
            &request_id,
            ArtifactKindV4::DownstreamRequest,
            ArtifactObjectStateV4::Present,
            ArtifactObjectStateV4::Corrupt,
            1_700_000_000_400,
        )
        .await
        .unwrap()
    );
    let corrupt = RequestRecordRepository::get_artifact_by_request_and_kind(
        runtime.as_ref(),
        &request_id,
        ArtifactKindV4::DownstreamRequest,
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(corrupt.object_state, ArtifactObjectStateV4::Corrupt);
    assert_eq!(corrupt.initial_manifest, initial.initial_manifest);
}

#[tokio::test]
async fn sqlite_artifact_lifecycle_repository_is_typed_monotonic_and_cursor_bounded() {
    let database = TestDatabase::new_sqlite_default("artifact-lifecycle-repository.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    assert_artifact_lifecycle_repository_contract(
        &database,
        "0f1cc9e5-12f7-45eb-a020-71a0b742fef0",
    )
    .await;
}

#[tokio::test]
async fn sqlite_artifact_backend_guard_rejects_only_a_different_selected_backend() {
    let database = TestDatabase::new_sqlite_default("artifact-backend-guard.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let envelope = full_diagnostic_envelope(models_list_record_fixture(
        "1f1cc9e5-12f7-45eb-a020-71a0b742fef1",
        1_700_000_000_000,
    ));
    RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
        .await
        .unwrap();

    assert!(
        !RequestRecordRepository::artifact_backend_mismatch_exists(
            runtime.as_ref(),
            ArtifactStorageBackendV4::Local,
        )
        .await
        .unwrap()
    );
    assert!(
        RequestRecordRepository::artifact_backend_mismatch_exists(
            runtime.as_ref(),
            ArtifactStorageBackendV4::S3,
        )
        .await
        .unwrap()
    );
}

#[tokio::test]
#[ignore = "requires the dedicated R4.6 PostgreSQL 17 database"]
async fn postgres_artifact_lifecycle_repository_matches_sqlite_contract() {
    const DATABASE_URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
    const DATABASE_NAME: &str = "cyder_r1_migration_smoke";
    let database_url = std::env::var(DATABASE_URL_ENV).unwrap_or_else(|_| {
        panic!("{DATABASE_URL_ENV} must point to the dedicated R4.6 PostgreSQL 17 database")
    });
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, DATABASE_NAME, "postgres");
    let database = TestDatabase::new_postgres(&database_url).await;
    database.seed_terminal_evidence_identity_fixture().await;
    assert_artifact_lifecycle_repository_contract(
        &database,
        "0f1cc9e5-12f7-45eb-a020-71a0b742fef0",
    )
    .await;
}
