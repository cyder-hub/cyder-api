use super::contract::assert_insert_and_idempotent;
use super::*;
use std::sync::Arc;

async fn exercise_terminal_persistence(database: &TestDatabase) {
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let request_id = "1d1cc9e5-12f7-45eb-a020-71a0b742fef1";
    let mut record = success_record(request_id, 1_700_100_000_000);
    record.logical_model =
        Some(LogicalModelSnapshot::try_new(601, 602, "public-model".to_string(), 7).unwrap());
    let envelope = envelope_v12(record);
    let request_record_id =
        match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("terminal Envelope should persist")
        {
            PersistOutcome::Inserted {
                request_record_id,
                credit_account: None,
            } => request_record_id,
            other => panic!("unexpected persistence outcome: {other:?}"),
        };
    assert_eq!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .expect("exact Envelope should be idempotent"),
        PersistOutcome::AlreadyPersisted { request_record_id }
    );

    let stored = RequestRecordRepository::get_by_request_id(runtime.as_ref(), request_id)
        .await
        .expect("terminal RequestRecord should load");
    let logical = stored.logical_model.as_ref().unwrap();
    assert_eq!(logical.id, 601);
    assert_eq!(logical.version_id, 602);
    assert_eq!(logical.public_name, "public-model");
    assert_eq!(logical.version_no, 7);

    let mut changed = envelope.request_record().clone();
    changed.client_ip = Some("192.0.2.44".to_string());
    let conflict = envelope_v12(changed);
    assert!(matches!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), &conflict)
            .await
            .unwrap(),
        PersistOutcome::Conflict {
            existing_request_record_id,
            conflict_kind: EvidenceConflictKind::ConflictingTerminal,
        } if existing_request_record_id == request_record_id
    ));
}

#[tokio::test]
async fn sqlite_terminal_persistence_is_idempotent_and_first_writer_wins() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-idempotency.sqlite").await;
    exercise_terminal_persistence(&database).await;
}

#[tokio::test]
async fn versioned_v11_and_v12_envelopes_coexist() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-versions.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let v11 = envelope(success_record(
        "2d1cc9e5-12f7-45eb-a020-71a0b742fef1",
        1_700_100_000_100,
    ));
    let v12 = envelope_v12(success_record(
        "2d1cc9e5-12f7-45eb-a020-71a0b742fef2",
        1_700_100_000_101,
    ));
    for value in [
        VersionedEvidenceEnvelope::from(v11.clone()),
        VersionedEvidenceEnvelope::from(v12.clone()),
    ] {
        assert!(matches!(
            RequestRecordRepository::persist_envelope(runtime.as_ref(), &value)
                .await
                .unwrap(),
            PersistOutcome::Inserted { .. }
        ));
    }
    assert_eq!(
        RequestRecordRepository::evidence_schema_version_for_test(
            runtime.as_ref(),
            v11.request_id().as_str(),
        )
        .await
        .unwrap(),
        11
    );
    assert_eq!(
        RequestRecordRepository::evidence_schema_version_for_test(
            runtime.as_ref(),
            v12.request_id().as_str(),
        )
        .await
        .unwrap(),
        12
    );
}

#[tokio::test]
async fn usage_fact_and_artifacts_commit_atomically_with_terminal_record() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-children.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let record = success_record("3d1cc9e5-12f7-45eb-a020-71a0b742fef1", 1_700_100_000_200);
    let expected_usage = usage_fact();
    let artifacts = artifact_manifests(&record.request_id);
    let envelope = EvidenceEnvelopeV11::try_new_with_usage_fact(
        record.request_id.clone(),
        record,
        Some(expected_usage.clone()),
        Vec::new(),
        artifacts,
    )
    .unwrap();
    let request_record_id =
        match RequestRecordRepository::persist_envelope(runtime.as_ref(), &envelope)
            .await
            .unwrap()
        {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => request_record_id,
            other => panic!("unexpected persistence outcome: {other:?}"),
        };
    assert_eq!(
        crate::usage_fact::UsageFactRepository::load_for_request_record(
            runtime.as_ref(),
            request_record_id,
        )
        .await
        .unwrap(),
        Some(expected_usage)
    );
    assert_eq!(
        RequestRecordRepository::get_artifacts_by_request_id(
            runtime.as_ref(),
            envelope.request_id().as_str(),
        )
        .await
        .unwrap()
        .len(),
        2
    );
}

#[tokio::test]
async fn failpoints_roll_back_parent_detail_and_children() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-rollback.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    for (ordinal, failpoint) in [
        PersistEnvelopeFailpoint::AfterRequestRecordInsert,
        PersistEnvelopeFailpoint::AfterRequestDetailInsert,
        PersistEnvelopeFailpoint::AfterDiagnosticInsert,
        PersistEnvelopeFailpoint::AfterArtifactInsert,
    ]
    .into_iter()
    .enumerate()
    {
        let request_id = format!("4d1cc9e5-12f7-45eb-a020-{ordinal:012x}");
        let envelope = full_diagnostic_envelope(success_record(
            &request_id,
            1_700_100_000_300 + i64::try_from(ordinal).unwrap(),
        ));
        assert!(
            RequestRecordRepository::persist_envelope_with_failpoint(
                runtime.as_ref(),
                &envelope,
                failpoint,
            )
            .await
            .is_err()
        );
        assert!(matches!(
            RequestRecordRepository::get_by_request_id(runtime.as_ref(), &request_id).await,
            Err(PersistenceError::NotFound(_))
        ));
        assert!(matches!(
            RequestRecordRepository::get_artifacts_by_request_id(runtime.as_ref(), &request_id)
                .await,
            Err(PersistenceError::NotFound(_))
        ));
    }
}

#[tokio::test]
async fn concurrent_exact_envelopes_create_one_terminal_graph() {
    let database = TestDatabase::new_sqlite_default("terminal-evidence-race.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let runtime = database.runtime();
    let envelope = Arc::new(envelope(success_record(
        "5d1cc9e5-12f7-45eb-a020-71a0b742fef1",
        1_700_100_000_400,
    )));
    let (left, right) = tokio::join!(
        RequestRecordRepository::persist_envelope(runtime.as_ref(), envelope.as_ref()),
        RequestRecordRepository::persist_envelope(runtime.as_ref(), envelope.as_ref()),
    );
    let outcomes = [left.unwrap(), right.unwrap()];
    let inserted_id = outcomes
        .iter()
        .find_map(|outcome| match outcome {
            PersistOutcome::Inserted {
                request_record_id, ..
            } => Some(*request_record_id),
            _ => None,
        })
        .expect("one writer should insert");
    assert_insert_and_idempotent(&outcomes, inserted_id);
}

#[tokio::test]
#[ignore = "requires a dedicated PostgreSQL 17 database"]
async fn postgres_terminal_persistence_matches_sqlite_contract() {
    const URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
    const DATABASE: &str = "cyder_r1_migration_smoke";
    let database_url = std::env::var(URL_ENV)
        .unwrap_or_else(|_| panic!("{URL_ENV} must point to the dedicated PostgreSQL database"));
    TestDatabase::reset_dedicated_postgres17_schema(&database_url, DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&database_url).await;
    exercise_terminal_persistence(&database).await;
}
