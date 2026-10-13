use super::*;
use cyder_database::TestDatabase;

#[tokio::test]
async fn current_app_state_builds_from_the_r102_schema() {
    let database = TestDatabase::new_sqlite_default("r102-app-state.sqlite").await;
    let state = create_test_app_state(database).await;
    assert_eq!(
        state.database().backend(),
        cyder_database::runtime::DatabaseBackendKind::Sqlite
    );
    assert!(state.evidence_writer().snapshot().lifecycle.accepting());
    state.evidence_writer().close_and_drain().await;
}

#[tokio::test]
async fn performance_writer_is_instance_owned_supervised_and_drained() {
    use crate::service::{
        bootstrap::TestAppStateBuilder,
        lifecycle::{TaskId, TaskPolicy, TaskState},
        performance_log::{CollectorState, Operation, Outcome, PerformanceEvent},
    };
    let first = TestAppStateBuilder::new(
        TestDatabase::new_sqlite_default("performance-app-first.sqlite").await,
    )
    .performance_log_config(Default::default())
    .build()
    .await;
    let second = TestAppStateBuilder::new(
        TestDatabase::new_sqlite_default("performance-app-second.sqlite").await,
    )
    .performance_log_config(Default::default())
    .build()
    .await;
    let first = Arc::new(first);
    let second = Arc::new(second);
    assert_ne!(
        first.performance_log().root(),
        second.performance_log().root()
    );
    assert_ne!(
        first.performance_log().snapshot().instance_id,
        second.performance_log().snapshot().instance_id
    );
    first.start_background_workers().await.unwrap();
    second.start_background_workers().await.unwrap();
    assert!(first.performance_log().record(PerformanceEvent::summary(
        Operation::Dashboard,
        10,
        Outcome::Success
    )));
    first.shutdown_persistence().await;
    assert_eq!(
        first.performance_log().snapshot().state,
        CollectorState::Stopped
    );
    let task = first.task_supervision_snapshot().tasks[TaskId::PerformanceLogWriter.index()];
    assert_eq!(task.policy, TaskPolicy::Degradable);
    assert_eq!(task.state, TaskState::Stopped);
    assert!(matches!(
        second.performance_log().snapshot().state,
        CollectorState::Starting | CollectorState::Running
    ));
    assert_eq!(first.performance_log().snapshot().flushed, 1);
    assert_eq!(second.performance_log().snapshot().enqueued, 0);
    assert!(second.performance_log().record(PerformanceEvent::summary(
        Operation::Dashboard,
        20,
        Outcome::Success
    )));
    second.shutdown_persistence().await;
    assert_eq!(
        second.performance_log().snapshot().state,
        CollectorState::Stopped
    );
    assert_eq!(second.performance_log().snapshot().flushed, 1);
    assert_eq!(first.performance_log().snapshot().enqueued, 1);
    assert_eq!(first.database().snapshot().active, 0);
    assert_eq!(second.database().snapshot().active, 0);
}
