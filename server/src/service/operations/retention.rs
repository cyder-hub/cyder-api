//! One bounded cleanup batch owned by the existing evaluation task. Its SQL
//! budget shares the evaluation deadline, and cancellation keeps backend
//! ownership until transaction rollback and connection cleanup finish.
use cyder_database::{
    operations::{
        CleanupResult, OperationsReadBudget, OperationsRepository, OperationsRepositoryError,
    },
    runtime::DatabaseRuntime,
};
use tokio::{sync::Mutex, time::Instant};

#[derive(Default)]
pub(crate) struct OperationsRetention {
    state: Mutex<RetentionState>,
}
#[derive(Default)]
struct RetentionState {
    last_budget: Option<OperationsReadBudget>,
    last_result: Option<CleanupResult>,
}
#[derive(Debug, Default)]
pub(crate) struct RetentionTickReceipt {
    pub delayed: bool,
    pub result: CleanupResult,
}
impl OperationsRetention {
    pub(crate) async fn has_pending_backend(&self) -> bool {
        self.state.try_lock().map_or(true, |state| {
            state
                .last_budget
                .as_ref()
                .is_some_and(OperationsReadBudget::has_active_reads)
        })
    }
    pub(crate) async fn tick(
        &self,
        database: &DatabaseRuntime,
        budget: OperationsReadBudget,
        now: i64,
    ) -> Result<RetentionTickReceipt, OperationsRepositoryError> {
        let Ok(mut state) = self.state.try_lock() else {
            return Ok(RetentionTickReceipt {
                delayed: true,
                ..Default::default()
            });
        };
        if budget.expired()
            || budget.has_active_reads()
            || state
                .last_budget
                .as_ref()
                .is_some_and(OperationsReadBudget::has_active_reads)
        {
            return Ok(RetentionTickReceipt {
                delayed: true,
                ..Default::default()
            });
        }
        state.last_budget = Some(budget.clone());
        let started = Instant::now();
        match OperationsRepository::cleanup_with_budget(
            database,
            now,
            cyder_domain::operations::SOURCE_PAGE_LIMIT,
            budget,
        )
        .await
        {
            Ok(result) => {
                state.last_result = Some(result);
                let elapsed_ms = started.elapsed().as_millis() as u64;
                if result.deleted_rows > 0 {
                    crate::info_event!(
                        "operations.retention_batch_completed",
                        deleted_rows = result.deleted_rows,
                        attempt_details = result.attempt_details,
                        terminal_jobs = result.terminal_jobs,
                        terminal_events = result.terminal_events,
                        cursor = format!("{:?}", result.last_cursor),
                        elapsed_ms = elapsed_ms
                    );
                } else {
                    crate::debug_event!(
                        "operations.retention_batch_completed",
                        deleted_rows = 0,
                        elapsed_ms = elapsed_ms
                    );
                }
                Ok(RetentionTickReceipt {
                    delayed: false,
                    result,
                })
            }
            Err(error) => {
                crate::warn_event!(
                    "operations.retention_batch_failed",
                    error_category = "storage_or_deadline",
                    elapsed_ms = started.elapsed().as_millis() as u64
                );
                Err(error)
            }
        }
    }
    pub(crate) async fn drain_until(&self, deadline: Instant) -> bool {
        let Ok(state) = tokio::time::timeout_at(deadline, self.state.lock()).await else {
            return false;
        };
        while state
            .last_budget
            .as_ref()
            .is_some_and(OperationsReadBudget::has_active_reads)
        {
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep_until(
                (Instant::now() + std::time::Duration::from_millis(5)).min(deadline),
            )
            .await;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::operations::tests::{database, postgres_database};
    use cyder_database::TestDatabase;
    use cyder_domain::operations::*;
    use std::sync::{Arc, atomic::AtomicBool};

    async fn fixture(db: TestDatabase) {
        let retention = OperationsRetention::default();
        let stop = Arc::new(AtomicBool::new(false));
        // Terminal parent plus both lifecycle stages consumes three physical rows.
        let mut event = OperationsEvent::active(
            EventId::new(100).unwrap(),
            EventKey {
                rule: RuleKind::CredentialAuthentication,
                scope: EventScope::Credential { credential_id: 200 },
            },
            EventEvidence {
                affected_count: 1,
                window_start_ms: 0,
                window_end_ms: 0,
                sample_requests: vec![],
            },
            false,
            0,
        )
        .unwrap();
        OperationsRepository::apply_event(&db.runtime(), event.clone(), None, vec![], None, 0)
            .await
            .unwrap();
        event.close_by_configuration(0).unwrap();
        OperationsRepository::apply_event(&db.runtime(), event, Some(1), vec![], None, 0)
            .await
            .unwrap();
        let now = EVENT_RETENTION_MS;
        stop.store(true, std::sync::atomic::Ordering::Release);
        assert!(
            retention
                .tick(
                    &db.runtime(),
                    OperationsReadBudget::default().with_stop_flag(stop.clone()),
                    now
                )
                .await
                .unwrap()
                .delayed
        );
        assert!(
            OperationsRepository::event(&db.runtime(), EventId::new(100).unwrap())
                .await
                .is_ok()
        );
        stop.store(false, std::sync::atomic::Ordering::Release);
        assert!(
            retention
                .tick(
                    &db.runtime(),
                    OperationsReadBudget::new(std::time::Duration::ZERO),
                    now
                )
                .await
                .unwrap()
                .delayed
        );
        assert!(
            OperationsRepository::event(&db.runtime(), EventId::new(100).unwrap())
                .await
                .is_ok()
        );
        for early in [0, EVENT_RETENTION_MS - 1] {
            assert_eq!(
                retention
                    .tick(
                        &db.runtime(),
                        OperationsReadBudget::default().with_stop_flag(stop.clone()),
                        early
                    )
                    .await
                    .unwrap()
                    .result
                    .deleted_rows,
                0,
                "signed cutoff must preserve timestamps at epoch zero until the full retention age"
            );
        }
        let receipt = retention
            .tick(
                &db.runtime(),
                OperationsReadBudget::default().with_stop_flag(stop.clone()),
                now,
            )
            .await
            .unwrap();
        assert!(!receipt.delayed);
        assert_eq!(receipt.result.terminal_events, 1);
        assert_eq!(receipt.result.deleted_rows, 3);
        assert!(receipt.result.last_cursor.is_some());
        let empty = retention
            .tick(
                &db.runtime(),
                OperationsReadBudget::default().with_stop_flag(stop),
                now,
            )
            .await
            .unwrap();
        assert_eq!(empty.result.deleted_rows, 0);
        assert!(
            retention
                .drain_until(Instant::now() + std::time::Duration::from_secs(1))
                .await
        );
        db.runtime().close_and_drain().await;
    }
    #[tokio::test]
    async fn sqlite_retention_step_stops_during_draining_and_cleans_current_batch() {
        fixture(database("retention_step").await).await;
    }
    #[tokio::test]
    #[ignore = "explicit dedicated loopback PostgreSQL 17 cyder_pre1_operations_notifications_test"]
    async fn postgres17_retention_step_stops_during_draining_and_cleans_current_batch() {
        fixture(postgres_database().await).await;
    }
}
