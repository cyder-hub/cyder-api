use super::OwnerRuleInput;
use crate::service::{
    app_state::AppState,
    artifact::{ArtifactRuntimeLifecycle, ArtifactRuntimeSnapshot},
    lifecycle::{TaskId, TaskState, TaskSupervisionSnapshot},
};
use cyder_database::runtime::DatabaseRuntimeSnapshot;
use cyder_domain::{
    operations::{EVALUATION_INTERVAL_MS, ObservationState, OperationsOwner},
    request_evidence::EvidenceWriterSnapshot,
};

pub(crate) struct OwnerInputs {
    pub(crate) observed_at_ms: i64,
    values: Vec<(OperationsOwner, OwnerRuleInput)>,
}
impl OwnerInputs {
    #[cfg(test)]
    pub(super) fn fixture(
        observed_at_ms: i64,
        values: Vec<(OperationsOwner, OwnerRuleInput)>,
    ) -> Self {
        Self {
            observed_at_ms,
            values,
        }
    }
    pub(crate) fn get(&self, owner: OperationsOwner) -> OwnerRuleInput {
        self.values
            .iter()
            .find(|(key, _)| *key == owner)
            .map(|(_, input)| *input)
            .unwrap_or_else(unavailable)
    }
}
fn unavailable() -> OwnerRuleInput {
    OwnerRuleInput {
        observation: ObservationState::Unavailable,
        failed: false,
        degraded: false,
        permanent_gap: false,
        last_success_at_ms: None,
        pending: 0,
        capacity: None,
        oldest_pending_ms: None,
    }
}
pub(crate) fn capture_owner_inputs(app: &AppState) -> OwnerInputs {
    let supervision = app.task_supervision_snapshot();
    let evidence = app.evidence_writer().snapshot();
    let artifact = app.artifact_writer().runtime_snapshot();
    let database = app.database().snapshot();
    // Timestamp after collecting: a concurrently completed real operation
    // cannot become an artificial future timestamp relative to tick start.
    let observed_at_ms = chrono::Utc::now().timestamp_millis();
    from_snapshots(supervision, evidence, artifact, database, observed_at_ms)
}
fn from_snapshots(
    supervision: TaskSupervisionSnapshot,
    evidence: EvidenceWriterSnapshot,
    artifact: ArtifactRuntimeSnapshot,
    database: DatabaseRuntimeSnapshot,
    now_ms: i64,
) -> OwnerInputs {
    let fresh = now_ms >= supervision.evaluated_at
        && now_ms - supervision.evaluated_at <= EVALUATION_INTERVAL_MS;
    let mut values = Vec::with_capacity(supervision.tasks.len() + 2);
    for task in &supervision.tasks {
        let owner = match task.task_id {
            TaskId::RequestEvidencePersistence => OperationsOwner::RequestEvidencePersistence,
            TaskId::RequestEvidencePostCommit => OperationsOwner::RequestEvidencePostCommit,
            TaskId::RequestArtifactWriter => OperationsOwner::RequestArtifactWriter,
            TaskId::RequestArtifactReconciler => OperationsOwner::RequestArtifactReconciler,
            TaskId::CatalogMemoryCacheCleanup => OperationsOwner::CatalogMemoryCacheCleanup,
            TaskId::MetricsReconciliation => OperationsOwner::MetricsReconciliation,
            TaskId::CostAnalysisReconciliation => OperationsOwner::CostAnalysisReconciliation,
            TaskId::FxRateRefresh => OperationsOwner::FxRateRefresh,
            TaskId::CreditReplenishment => OperationsOwner::CreditReplenishment,
            TaskId::CreditRuntimeReconciliation => OperationsOwner::CreditRuntimeReconciliation,
            TaskId::ManagerSessionCleanup => OperationsOwner::ManagerSessionCleanup,
            TaskId::OpsEventEvaluation => OperationsOwner::OpsEventEvaluation,
            TaskId::OpsNotificationDelivery => OperationsOwner::OpsNotificationDelivery,
        };
        let mut input = OwnerRuleInput {
            observation: if !fresh {
                ObservationState::Unavailable
            } else {
                match task.state {
                    TaskState::Running | TaskState::Degraded | TaskState::Failed => {
                        ObservationState::Fresh
                    }
                    TaskState::Disabled => ObservationState::NoSamples,
                    _ => ObservationState::Unavailable,
                }
            },
            failed: task.state == TaskState::Failed,
            degraded: task.state == TaskState::Degraded,
            permanent_gap: false,
            last_success_at_ms: task.last_success_at,
            pending: 0,
            capacity: None,
            oldest_pending_ms: None,
        };
        match owner {
            OperationsOwner::RequestEvidencePersistence => {
                input.permanent_gap = evidence.gap_total > 0 || evidence.permanent_failures > 0;
                input.last_success_at_ms = evidence.last_success_at;
                input.pending = evidence.queue_depth as u64;
                input.capacity =
                    (evidence.queue_capacity > 0).then_some(evidence.queue_capacity as u64);
            }
            OperationsOwner::RequestEvidencePostCommit => {
                input.pending = evidence.notification_pending as u64;
            }
            OperationsOwner::RequestArtifactWriter => {
                input.last_success_at_ms = artifact.last_success_at;
                input.pending = artifact.queue_depth as u64;
                input.capacity =
                    (artifact.queue_capacity > 0).then_some(artifact.queue_capacity as u64);
            }
            OperationsOwner::RequestArtifactReconciler => {
                input.permanent_gap =
                    artifact.reconcile_missing > 0 || artifact.reconcile_corrupt > 0;
            }
            _ => {}
        }
        if input
            .last_success_at_ms
            .is_some_and(|time| time < 0 || time > now_ms)
        {
            input.observation = ObservationState::Unavailable;
        }
        values.push((owner, input));
    }
    let database_degraded = database.last_error_at_ms.is_some_and(|error| {
        database
            .last_success_at_ms
            .is_none_or(|success| error >= success)
    });
    values.push((
        OperationsOwner::DatabaseRuntime,
        OwnerRuleInput {
            observation: if fresh && !database.shutting_down {
                ObservationState::Fresh
            } else {
                ObservationState::Unavailable
            },
            degraded: database_degraded,
            last_success_at_ms: database.last_success_at_ms,
            pending: database.waiting as u64,
            ..unavailable()
        },
    ));
    let storage_degraded = artifact.lifecycle == ArtifactRuntimeLifecycle::Degraded
        || artifact
            .disk_free_bytes
            .is_some_and(|free| free < artifact.disk_free_threshold_bytes)
        || artifact.last_error_at.is_some_and(|error| {
            artifact
                .last_success_at
                .is_none_or(|success| error >= success)
        });
    values.push((
        OperationsOwner::ArtifactStorage,
        OwnerRuleInput {
            observation: if fresh
                && matches!(
                    artifact.lifecycle,
                    ArtifactRuntimeLifecycle::Open | ArtifactRuntimeLifecycle::Degraded
                ) {
                ObservationState::Fresh
            } else {
                ObservationState::Unavailable
            },
            degraded: storage_degraded,
            permanent_gap: artifact.reconcile_missing > 0 || artifact.reconcile_corrupt > 0,
            last_success_at_ms: artifact.last_success_at,
            ..unavailable()
        },
    ));
    OwnerInputs {
        observed_at_ms: now_ms,
        values,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_database::runtime::DatabaseBackendKind;
    fn database() -> DatabaseRuntimeSnapshot {
        DatabaseRuntimeSnapshot {
            backend: DatabaseBackendKind::Sqlite,
            active: 0,
            waiting: 3,
            waiting_foreground: 0,
            queue_rejected: 0,
            acquire_timeout: 0,
            operation_deadline_exceeded: 0,
            execution_error: 0,
            last_success_at_ms: Some(2_000),
            last_error_at_ms: None,
            last_recovery_at_ms: None,
            shutting_down: false,
        }
    }
    fn snapshot() -> TaskSupervisionSnapshot {
        let mut value = TaskSupervisionSnapshot::maximum_metric_series_fixture();
        value.evaluated_at = 4_000;
        value
    }
    #[test]
    fn real_owner_counters_and_known_capacity_are_projected_without_inferred_age() {
        let evidence = EvidenceWriterSnapshot {
            queue_capacity: 100,
            queue_depth: 85,
            gap_total: 1,
            last_success_at: Some(3_000),
            notification_pending: 7,
            ..Default::default()
        };
        let artifact = ArtifactRuntimeSnapshot {
            lifecycle: ArtifactRuntimeLifecycle::Open,
            queue_capacity: 50,
            queue_depth: 40,
            last_success_at: Some(3_500),
            ..Default::default()
        };
        let inputs = from_snapshots(snapshot(), evidence, artifact, database(), 4_000);
        let writer = inputs.get(OperationsOwner::RequestEvidencePersistence);
        assert!(writer.permanent_gap);
        assert_eq!(writer.pending, 85);
        assert_eq!(writer.capacity, Some(100));
        assert_eq!(writer.oldest_pending_ms, None);
        assert_eq!(writer.last_success_at_ms, Some(3_000));
        let post_commit = inputs.get(OperationsOwner::RequestEvidencePostCommit);
        assert_eq!(post_commit.pending, 7);
        assert_eq!(post_commit.capacity, None);
        let db = inputs.get(OperationsOwner::DatabaseRuntime);
        assert_eq!(db.pending, 3);
        assert_eq!(db.capacity, None);
        for owner in [
            OperationsOwner::OpsEventEvaluation,
            OperationsOwner::OpsNotificationDelivery,
        ] {
            let input = inputs.get(owner);
            assert_eq!(input.observation, ObservationState::Fresh);
            assert_eq!(input.capacity, None);
            assert_eq!(input.oldest_pending_ms, None);
        }
    }
    #[test]
    fn stale_disabled_starting_and_shutdown_owners_do_not_imply_healthy() {
        let mut supervision = snapshot();
        supervision.task_mut(TaskId::FxRateRefresh).state = TaskState::Disabled;
        supervision.task_mut(TaskId::MetricsReconciliation).state = TaskState::Starting;
        let mut db = database();
        db.shutting_down = true;
        let inputs = from_snapshots(
            supervision,
            Default::default(),
            Default::default(),
            db,
            4_000,
        );
        assert_eq!(
            inputs.get(OperationsOwner::FxRateRefresh).observation,
            ObservationState::NoSamples
        );
        assert_eq!(
            inputs
                .get(OperationsOwner::MetricsReconciliation)
                .observation,
            ObservationState::Unavailable
        );
        assert_eq!(
            inputs.get(OperationsOwner::DatabaseRuntime).observation,
            ObservationState::Unavailable
        );
        let stale = from_snapshots(
            snapshot(),
            Default::default(),
            Default::default(),
            database(),
            34_001,
        );
        assert_eq!(
            stale
                .get(OperationsOwner::RequestEvidencePersistence)
                .observation,
            ObservationState::Unavailable
        );
    }
    #[test]
    fn permanent_artifact_gaps_and_actual_database_errors_remain_visible() {
        let mut db = database();
        db.last_error_at_ms = Some(3_000);
        let artifact = ArtifactRuntimeSnapshot {
            lifecycle: ArtifactRuntimeLifecycle::Open,
            reconcile_missing: 1,
            ..Default::default()
        };
        let inputs = from_snapshots(snapshot(), Default::default(), artifact, db, 4_000);
        assert!(inputs.get(OperationsOwner::DatabaseRuntime).degraded);
        assert!(inputs.get(OperationsOwner::ArtifactStorage).permanent_gap);
        assert!(
            inputs
                .get(OperationsOwner::RequestArtifactReconciler)
                .permanent_gap
        );
    }
    #[test]
    fn equal_millisecond_health_timestamps_require_a_later_real_success() {
        let mut db = database();
        db.last_error_at_ms = db.last_success_at_ms;
        let artifact = ArtifactRuntimeSnapshot {
            lifecycle: ArtifactRuntimeLifecycle::Open,
            last_success_at: Some(2_000),
            last_error_at: Some(2_000),
            ..Default::default()
        };
        let tied = from_snapshots(
            snapshot(),
            Default::default(),
            artifact.clone(),
            db.clone(),
            4_000,
        );
        assert!(tied.get(OperationsOwner::DatabaseRuntime).degraded);
        assert!(tied.get(OperationsOwner::ArtifactStorage).degraded);
        db.last_success_at_ms = Some(2_001);
        let recovered = from_snapshots(
            snapshot(),
            Default::default(),
            ArtifactRuntimeSnapshot {
                last_success_at: Some(2_001),
                ..artifact
            },
            db,
            4_000,
        );
        assert!(!recovered.get(OperationsOwner::DatabaseRuntime).degraded);
        assert!(!recovered.get(OperationsOwner::ArtifactStorage).degraded);
    }
    #[tokio::test]
    async fn actual_app_owner_capture_reads_existing_snapshots_without_database_work() {
        use crate::service::app_state::create_test_app_state;
        use cyder_database::{TestDatabase, startup::StartupDatabaseConnection};
        let db = TestDatabase::new_sqlite_default("operations-owner-input.sqlite").await;
        drop(
            StartupDatabaseConnection::establish_with_id_generator_and_currency(
                db.database_url(),
                std::time::Duration::from_secs(5),
                db.runtime().id_generator(),
                cyder_domain::credit::AccountCurrency::Usd,
            )
            .unwrap(),
        );
        let app = create_test_app_state(db).await;
        let evidence = app.evidence_writer().snapshot();
        let before = app.database().snapshot();
        let inputs = capture_owner_inputs(&app);
        let after = app.database().snapshot();
        assert_eq!(
            inputs.values.len(),
            15,
            "13 real tasks plus database and Artifact storage"
        );
        assert_eq!(
            inputs
                .get(OperationsOwner::RequestEvidencePersistence)
                .pending,
            evidence.queue_depth as u64
        );
        assert_eq!(
            inputs
                .get(OperationsOwner::DatabaseRuntime)
                .last_success_at_ms,
            before.last_success_at_ms
        );
        assert_eq!(
            after.last_success_at_ms, before.last_success_at_ms,
            "capture must not connect or issue SQL"
        );
        assert!(inputs.observed_at_ms > 0);
        app.shutdown_persistence().await;
    }
}
