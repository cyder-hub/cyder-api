use super::*;
use cyder_database::{TestDatabase, startup::StartupDatabaseConnection};
use cyder_domain::{
    credit::AccountCurrency,
    user::{UserRole, Username},
};

fn actor(
    role: UserRole,
    permission: UserOperation,
) -> Result<VerifiedOperationActor, OperationAuditError> {
    VerifiedOperationActor::from_authorized_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: "not copied".into(),
            role,
            session_id: 9,
            session_version: 1,
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        permission,
    )
}

async fn database() -> TestDatabase {
    let db = TestDatabase::new_sqlite_default("operation-audit-service.sqlite").await;
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            db.database_url(),
            std::time::Duration::from_secs(5),
            db.runtime().id_generator(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    db.refresh_statistics_schema_boundary();
    db
}

#[tokio::test]
async fn prepare_binds_the_granted_permission_and_self_target_without_nullable_actors() {
    let db = database().await;
    let service = OperationAuditService::new(db.runtime());
    assert!(actor(UserRole::User, UserOperation::SelfPassword).is_err());
    assert!(actor(UserRole::Manager, UserOperation::UserManagement).is_err());
    let verified = actor(UserRole::Manager, UserOperation::PricingManagement).unwrap();
    assert!(matches!(
        service.prepare(
            &verified,
            OperationKind::ProviderCredentialReveal,
            OperationTarget::ProviderCredential {
                provider_id: 1,
                id: 2
            },
            AuditSummary::Access {},
            None,
            OperationLinks::default()
        ),
        Err(OperationAuditServiceError::Domain(
            OperationAuditError::Forbidden
        ))
    ));
    let verified = actor(UserRole::Manager, UserOperation::SelfPassword).unwrap();
    assert!(
        service
            .prepare(
                &verified,
                OperationKind::SelfPasswordChange,
                OperationTarget::User { id: 8 },
                AuditSummary::Security {
                    password_changed: true,
                    totp_changed: false,
                    sessions_invalidated: true,
                    credential_revision: None,
                },
                None,
                OperationLinks::default()
            )
            .is_err()
    );
    let root = service
        .prepare(
            &verified,
            OperationKind::SelfPasswordChange,
            OperationTarget::User { id: 7 },
            AuditSummary::Security {
                password_changed: true,
                totp_changed: false,
                sessions_invalidated: true,
                credential_revision: None,
            },
            None,
            OperationLinks::default(),
        )
        .unwrap();
    assert_eq!(root.actor().identity().username().as_str(), "operator");
    assert!(root.id().get() > 0);
    assert!(
        service
            .begin(root, OperationPhase::Committed)
            .await
            .is_err(),
        "service cannot manufacture standalone COMMITTED"
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn external_known_and_unknown_results_are_durable_without_reexecuting_the_command() {
    let db = database().await;
    let service = OperationAuditService::new(db.runtime());
    let verified = actor(UserRole::Manager, UserOperation::PricingManagement).unwrap();
    let root = service
        .prepare(
            &verified,
            OperationKind::FxRefresh,
            OperationTarget::Fx {},
            AuditSummary::Execution {},
            None,
            OperationLinks::default(),
        )
        .unwrap();
    let id = root.id();
    let started = service.begin(root, OperationPhase::Started).await.unwrap();
    let unknown = service
        .append_known(
            &started,
            OperationPhase::Unknown,
            OperationResult::Unknown,
            None,
        )
        .await
        .unwrap();
    assert_eq!(unknown.stage().sequence(), 1);
    assert!(
        service
            .append_known(
                &unknown,
                OperationPhase::Started,
                OperationResult::Accepted,
                None
            )
            .await
            .is_err()
    );
    let record = service.get(&verified, id).await.unwrap().unwrap();
    assert_eq!(record.stages.len(), 2);
    assert_eq!(record.stages[1].result(), OperationResult::Unknown);
    assert_eq!(record.operation.actor().role(), UserRole::Manager);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sensitive_start_is_a_durable_barrier_and_never_means_completed_delivery() {
    let db = database().await;
    let service = OperationAuditService::new(db.runtime());
    let verified = actor(UserRole::Manager, UserOperation::SecretReveal).unwrap();
    let root = service
        .prepare(
            &verified,
            OperationKind::ProviderCredentialReveal,
            OperationTarget::ProviderCredential {
                provider_id: 1,
                id: 2,
            },
            AuditSummary::Access {},
            None,
            OperationLinks::default(),
        )
        .unwrap();
    db.execute_batch("CREATE TRIGGER audit_service_failure BEFORE INSERT ON operation_audit_stage BEGIN SELECT RAISE(ABORT,'controlled audit failure'); END;").await.unwrap();
    assert!(
        service
            .begin(root.clone(), OperationPhase::AccessAuthorized)
            .await
            .is_err()
    );
    assert!(service.get(&verified, root.id()).await.unwrap().is_none());
    db.execute_batch("DROP TRIGGER audit_service_failure;")
        .await
        .unwrap();
    let authorized = service
        .begin(root, OperationPhase::AccessAuthorized)
        .await
        .unwrap();
    assert!(
        service
            .append_known(
                &authorized,
                OperationPhase::ReadCompleted,
                OperationResult::Completed,
                None
            )
            .await
            .is_err()
    );
    let started = service
        .append_known(
            &authorized,
            OperationPhase::ReadStarted,
            OperationResult::Accepted,
            None,
        )
        .await
        .unwrap();
    let interrupted = service
        .append_known(
            &started,
            OperationPhase::ReadInterrupted,
            OperationResult::Cancelled,
            None,
        )
        .await
        .unwrap();
    assert_eq!(interrupted.stage().sequence(), 2);
    let record = service
        .get(&verified, interrupted.operation().id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.stages[2].phase(), OperationPhase::ReadInterrupted);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn external_admission_failure_stops_action_and_dropped_result_is_unknown() {
    use super::execution::{ExecutionAudit, ExecutionOutcome};
    let db = database().await;
    let service = Arc::new(OperationAuditService::new(db.runtime()));
    let verified = actor(UserRole::Manager, UserOperation::PricingManagement).unwrap();
    let calls = std::sync::atomic::AtomicUsize::new(0);
    db.execute_batch("CREATE TRIGGER external_start_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.sequence=0 BEGIN SELECT RAISE(ABORT,'controlled external admission failure'); END;").await.unwrap();
    if let Ok(guard) = ExecutionAudit::start(
        Arc::clone(&service),
        &verified,
        OperationKind::FxRefresh,
        OperationTarget::Fx {},
        OperationLinks::default(),
    )
    .await
    {
        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        guard.finish(ExecutionOutcome::Succeeded, None).await;
        panic!("external action must not pass an unavailable admission record");
    }
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    db.execute_batch("DROP TRIGGER external_start_fault;")
        .await
        .unwrap();
    let guard = ExecutionAudit::start(
        Arc::clone(&service),
        &verified,
        OperationKind::FxRefresh,
        OperationTarget::Fx {},
        OperationLinks::default(),
    )
    .await
    .unwrap();
    let id = guard.operation_id();
    calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    drop(guard);
    let record = read_result(&service, &verified, id).await;
    assert_eq!(record.stages[1].phase(), OperationPhase::Unknown);
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "audit never replays an action"
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn external_action_with_failed_terminal_write_has_no_fabricated_success_or_reexecution() {
    use super::execution::{ExecutionAudit, ExecutionOutcome};
    let db = database().await;
    let service = Arc::new(OperationAuditService::new(db.runtime()));
    let verified = actor(UserRole::Manager, UserOperation::PricingManagement).unwrap();
    let guard = ExecutionAudit::start(
        Arc::clone(&service),
        &verified,
        OperationKind::FxRefresh,
        OperationTarget::Fx {},
        OperationLinks::default(),
    )
    .await
    .unwrap();
    let id = guard.operation_id();
    let calls = std::sync::atomic::AtomicUsize::new(1);
    db.execute_batch("CREATE TRIGGER external_terminal_fault BEFORE INSERT ON operation_audit_stage WHEN NEW.sequence>0 BEGIN SELECT RAISE(ABORT,'controlled external result failure'); END;").await.unwrap();
    guard.finish(ExecutionOutcome::Succeeded, None).await;
    let record = service.get(&verified, id).await.unwrap().unwrap();
    assert_eq!(record.stages.len(), 1);
    assert_eq!(record.stages[0].phase(), OperationPhase::Started);
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    db.runtime().close_and_drain().await;
}

async fn read_result(
    service: &OperationAuditService,
    verified: &VerifiedOperationActor,
    id: OperationId,
) -> OperationAuditRecord {
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let record = service.get(verified, id).await.unwrap().unwrap();
            if record.stages.len() == 2 {
                return record;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn sensitive_body_consumption_completion_cancellation_and_short_stream_are_distinct() {
    use axum::{
        body::{Body, to_bytes},
        response::Response,
    };
    use futures::StreamExt;
    let db = database().await;
    let service = Arc::new(OperationAuditService::new(db.runtime()));
    let verified = actor(UserRole::Manager, UserOperation::SecretReveal).unwrap();
    for scenario in ["completed", "unconsumed", "partial", "short"] {
        let guard = service
            .start_sensitive_access(
                &verified,
                OperationKind::ProviderCredentialReveal,
                OperationTarget::ProviderCredential {
                    provider_id: 1,
                    id: 2,
                },
                None,
                OperationLinks::default(),
            )
            .await
            .unwrap();
        let id = guard.operation_id();
        let start = service.get(&verified, id).await.unwrap().unwrap();
        assert_eq!(start.stages.len(), 1);
        assert_eq!(start.stages[0].phase(), OperationPhase::ReadStarted);
        let mut response = Response::new(Body::from_stream(futures::stream::iter([
            Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"first")),
            Ok(bytes::Bytes::from_static(b"second")),
        ])));
        response.headers_mut().insert(
            axum::http::header::CONTENT_LENGTH,
            if scenario == "short" { "12" } else { "11" }
                .parse()
                .unwrap(),
        );
        let response = guard.protect(response);
        match scenario {
            "completed" | "short" => {
                assert_eq!(
                    to_bytes(response.into_body(), 100).await.unwrap(),
                    "firstsecond"
                );
            }
            "partial" => {
                let mut stream = response.into_body().into_data_stream();
                assert_eq!(stream.next().await.unwrap().unwrap(), "first");
                drop(stream);
            }
            _ => drop(response),
        }
        let record = read_result(&service, &verified, id).await;
        assert_eq!(
            record.stages[1].phase(),
            if scenario == "completed" {
                OperationPhase::ReadCompleted
            } else {
                OperationPhase::ReadInterrupted
            }
        );
        assert_eq!(
            record.stages[1].result(),
            match scenario {
                "completed" => OperationResult::Completed,
                "short" => OperationResult::TransportFailed,
                _ => OperationResult::Cancelled,
            }
        );
        let persisted = serde_json::to_string(&record.operation).unwrap();
        assert!(!persisted.contains("first") && !persisted.contains("second"));
    }
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sensitive_exact_length_without_verified_artifact_or_result_write_never_completes() {
    use axum::{
        body::{Body, to_bytes},
        response::Response,
    };
    let db = database().await;
    let service = Arc::new(OperationAuditService::new(db.runtime()));
    let verified = actor(UserRole::Manager, UserOperation::SecretReveal).unwrap();
    let guard = service
        .start_sensitive_access(
            &verified,
            OperationKind::ProviderCredentialReveal,
            OperationTarget::ProviderCredential {
                provider_id: 1,
                id: 2,
            },
            None,
            OperationLinks::default(),
        )
        .await
        .unwrap();
    let id = guard.operation_id();
    let response = guard.protect_verified(
        Response::new(Body::from("exact")),
        Arc::new(std::sync::atomic::AtomicBool::new(false)),
    );
    assert_eq!(to_bytes(response.into_body(), 100).await.unwrap(), "exact");
    assert_eq!(
        read_result(&service, &verified, id).await.stages[1].phase(),
        OperationPhase::ReadInterrupted
    );

    let guard = service
        .start_sensitive_access(
            &verified,
            OperationKind::ProviderCredentialReveal,
            OperationTarget::ProviderCredential {
                provider_id: 1,
                id: 2,
            },
            None,
            OperationLinks::default(),
        )
        .await
        .unwrap();
    let id = guard.operation_id();
    db.execute_batch("CREATE TRIGGER audit_sensitive_result_failure BEFORE INSERT ON operation_audit_stage WHEN NEW.sequence>0 BEGIN SELECT RAISE(ABORT,'controlled result failure'); END;").await.unwrap();
    guard.interrupt(OperationResult::TransportFailed).await;
    let record = service.get(&verified, id).await.unwrap().unwrap();
    assert_eq!(record.stages.len(), 1);
    assert_eq!(record.stages[0].phase(), OperationPhase::ReadStarted);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn committed_progress_cannot_append_a_runtime_phase_before_the_business_commit_exists() {
    let db = database().await;
    let service = OperationAuditService::new(db.runtime());
    let verified = actor(UserRole::Manager, UserOperation::ProviderManagement).unwrap();
    let root = service
        .prepare(
            &verified,
            OperationKind::ProviderUpdate,
            OperationTarget::Provider { id: 1 },
            AuditSummary::Provider {
                is_enabled: Some(true),
                channel: None,
                credential_changed: false,
                balance_config_changed: false,
            },
            Some(1),
            OperationLinks::default(),
        )
        .unwrap();
    let stage = OperationStage::first(
        &root,
        OperationPhase::Committed,
        OperationResult::Committed,
        chrono::Utc::now().timestamp_millis(),
        None,
    )
    .unwrap();
    let progress = OperationProgress::committed(root, stage).unwrap();
    assert!(
        service
            .append_known(
                &progress,
                OperationPhase::RuntimeSynchronized,
                OperationResult::Completed,
                None
            )
            .await
            .is_err()
    );
    assert!(
        service
            .get(&verified, progress.operation().id())
            .await
            .unwrap()
            .is_none()
    );
    db.runtime().close_and_drain().await;
}
