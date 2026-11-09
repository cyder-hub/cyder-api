use super::*;
use cyder_database::runtime::{
    DatabaseRuntime,
    observation::{
        DatabaseObservationOutcome, DatabaseObservationPhase, DatabaseObservationScope,
        DatabaseObservationSink, DatabaseObservationSnapshot, DatabaseOperationObservation,
    },
};

#[derive(Clone, Copy, Default)]
struct QueryMetadata {
    span_ms: Option<u64>,
    filters: u32,
    page_size: Option<u32>,
    returned_rows: Option<u64>,
    parent: Option<Uuid>,
    outcome: Option<Outcome>,
}

#[derive(Clone)]
pub(crate) struct TraceContext {
    logger: std::sync::Weak<PerformanceLog>,
    operation: Operation,
    correlation: Uuid,
    database: DatabaseObservationScope,
    metadata: Arc<Mutex<QueryMetadata>>,
}

tokio::task_local! { static TRACE_CONTEXT: Option<TraceContext>; }

struct DatabaseSink {
    logger: std::sync::Weak<PerformanceLog>,
    operation: Operation,
    metadata: Arc<Mutex<QueryMetadata>>,
}
impl DatabaseObservationSink for DatabaseSink {
    fn completed(&self, observation: DatabaseOperationObservation) {
        let Some(logger) = self.logger.upgrade() else {
            return;
        };
        if !observation.caller_finished
            && observation.outcome == DatabaseObservationOutcome::Success
            && observation.sql.sql_errors == 0
            && observation.total_us / 1000 < logger.config().slow_database_ms
        {
            return;
        }
        let metadata = *self.metadata.lock().unwrap();
        let mut event = PerformanceEvent::summary(
            self.operation,
            observation.total_us,
            outcome(observation.outcome),
        );
        event.kind = EventKind::DatabaseCompletion;
        event.correlation_id = Some(observation.correlation_id);
        event.parent_id = metadata.parent;
        event.query_span_ms = metadata.span_ms;
        event.filter_kinds = metadata.filters;
        event.page_size = metadata.page_size;
        event.sql_count = Some(observation.sql.sql_count);
        event.sql_duration_us = Some(observation.sql.sql_us);
        event.max_sql_duration_us = observation.sql.max_sql_us;
        event.sql_error_count = Some(observation.sql.sql_errors);
        event.overlapping_sql = observation.sql.overlapping_sql;
        event.database_operation_id = Some(observation.operation_id);
        event.completed_after_caller = observation.caller_finished;
        event.database_backend = Some(match observation.backend {
            cyder_database::runtime::DatabaseBackendKind::Sqlite => {
                event::ObservedDatabaseBackend::Sqlite
            }
            cyder_database::runtime::DatabaseBackendKind::Postgres => {
                event::ObservedDatabaseBackend::Postgres
            }
        });
        event.stages = vec![
            StageTiming {
                stage: Stage::DatabaseQueue,
                duration_us: observation.queue_us,
                count: 1,
            },
            StageTiming {
                stage: Stage::Connection,
                duration_us: observation.connection_us,
                count: 1,
            },
            StageTiming {
                stage: Stage::Sql,
                duration_us: observation.sql.sql_us,
                count: observation.sql.sql_count,
            },
        ];
        logger.record(event);
    }
}
fn outcome(value: DatabaseObservationOutcome) -> Outcome {
    match value {
        DatabaseObservationOutcome::Success => Outcome::Success,
        DatabaseObservationOutcome::Failure => Outcome::Failure,
        DatabaseObservationOutcome::Timeout => Outcome::Timeout,
        DatabaseObservationOutcome::Busy => Outcome::Busy,
        DatabaseObservationOutcome::Rejected => Outcome::Rejected,
        DatabaseObservationOutcome::Cancelled => Outcome::Cancelled,
    }
}

pub(crate) struct TraceSpan {
    context: Option<TraceContext>,
    started: Option<Instant>,
    kind: EventKind,
    finished: bool,
}
impl TraceSpan {
    pub(crate) fn new(
        logger: &Arc<PerformanceLog>,
        runtime: &DatabaseRuntime,
        operation: Operation,
        kind: EventKind,
        parent: Option<Uuid>,
    ) -> Self {
        if !logger.config().enabled {
            return Self {
                context: None,
                started: None,
                kind,
                finished: false,
            };
        }
        let correlation = Uuid::new_v4();
        let metadata = Arc::new(Mutex::new(QueryMetadata {
            parent,
            ..Default::default()
        }));
        let database = DatabaseObservationScope::new(
            runtime,
            correlation,
            Arc::new(DatabaseSink {
                logger: Arc::downgrade(logger),
                operation,
                metadata: Arc::clone(&metadata),
            }),
        );
        Self {
            context: Some(TraceContext {
                logger: Arc::downgrade(logger),
                operation,
                correlation,
                database,
                metadata,
            }),
            started: Some(Instant::now()),
            kind,
            finished: false,
        }
    }
    pub(crate) fn correlation_id(&self) -> Option<Uuid> {
        self.context.as_ref().map(|context| context.correlation)
    }
    pub(crate) async fn run<F: std::future::Future>(&self, future: F) -> F::Output {
        propagate(self.context.clone(), future).await
    }
    pub(crate) fn finish(&mut self, outcome: Outcome) {
        self.finish_with_stages(outcome, &[]);
    }

    pub(crate) fn finish_with_stages(
        &mut self,
        outcome: Outcome,
        preceding_stages: &[StageTiming],
    ) {
        if self.finished {
            return;
        }
        self.finished = true;
        let Some(context) = &self.context else {
            return;
        };
        let snapshot = context.database.finish_caller();
        let Some(logger) = context.logger.upgrade() else {
            return;
        };
        let metadata = *context.metadata.lock().unwrap();
        let mut event = PerformanceEvent::summary(
            context.operation,
            self.started.map_or(0, |started| {
                u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX)
            }),
            metadata.outcome.unwrap_or(outcome),
        );
        event.kind = self.kind;
        event.correlation_id = Some(context.correlation);
        event.parent_id = metadata.parent;
        event.query_span_ms = metadata.span_ms;
        event.filter_kinds = metadata.filters;
        event.page_size = metadata.page_size;
        event.returned_rows = metadata.returned_rows;
        event.database_pending_operations = snapshot.pending_operations;
        // A running operation's metrics are incomplete. Do not label an
        // unobserved active SQL prefix as a measured zero.
        if snapshot.pending_operations == 0 {
            event.sql_count = Some(snapshot.sql_count);
            event.sql_duration_us = Some(snapshot.sql_us);
            event.max_sql_duration_us = snapshot.max_sql_us;
            event.sql_error_count = Some(snapshot.sql_errors);
        }
        event.overlapping_sql = snapshot.overlapping_sql;
        event.stages = stages(&snapshot);
        for stage in preceding_stages {
            event.duration_us = event.duration_us.saturating_add(stage.duration_us);
            event.stages.push(*stage);
        }
        logger.record(event);
    }
}
impl Drop for TraceSpan {
    fn drop(&mut self) {
        self.finish(Outcome::Cancelled);
    }
}

pub(crate) fn current() -> Option<TraceContext> {
    TRACE_CONTEXT.try_with(Clone::clone).ok().flatten()
}
pub(crate) async fn propagate<F: std::future::Future>(
    context: Option<TraceContext>,
    future: F,
) -> F::Output {
    match context {
        Some(context) => {
            context
                .database
                .run(TRACE_CONTEXT.scope(Some(context.clone()), future))
                .await
        }
        None => TRACE_CONTEXT.scope(None, future).await,
    }
}
pub(crate) fn describe_query(span_ms: Option<u64>, filters: u32, page_size: Option<u32>) {
    if let Some(context) = current() {
        let mut metadata = context.metadata.lock().unwrap();
        metadata.span_ms = span_ms;
        metadata.filters = filters;
        metadata.page_size = page_size;
    }
}
pub(crate) fn describe_rows(rows: u64) {
    if let Some(context) = current() {
        context.metadata.lock().unwrap().returned_rows = Some(rows);
    }
}
pub(crate) fn mark_outcome(value: Outcome) {
    if let Some(context) = current() {
        context.metadata.lock().unwrap().outcome = Some(value);
    }
}
fn stages(snapshot: &DatabaseObservationSnapshot) -> Vec<StageTiming> {
    let mut stages = if snapshot.operations > 0 || snapshot.pending_operations == 0 {
        vec![
            StageTiming {
                stage: Stage::DatabaseQueue,
                duration_us: snapshot.queue_us,
                count: snapshot.operations,
            },
            StageTiming {
                stage: Stage::Connection,
                duration_us: snapshot.connection_us,
                count: snapshot.operations,
            },
            StageTiming {
                stage: Stage::Sql,
                duration_us: snapshot.sql_us,
                count: snapshot.sql_count,
            },
        ]
    } else {
        Vec::new()
    };
    for (phase, stage) in [
        (DatabaseObservationPhase::Admission, Stage::Admission),
        (DatabaseObservationPhase::Decode, Stage::Decode),
        (DatabaseObservationPhase::Aggregate, Stage::Aggregate),
        (DatabaseObservationPhase::Sort, Stage::Sort),
        (DatabaseObservationPhase::Serialize, Stage::Serialize),
        (
            DatabaseObservationPhase::SourceAssembly,
            Stage::SourceAssembly,
        ),
    ] {
        let value = snapshot.phases[phase as usize];
        if value.count > 0 {
            stages.push(StageTiming {
                stage,
                duration_us: value.duration_us,
                count: value.count,
            });
        }
    }
    stages
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::bootstrap::TestAppStateBuilder;
    use cyder_database::{TestDatabase, query::RequestQueryRepository};

    #[tokio::test]
    async fn caller_timeout_has_one_summary_and_one_linked_actual_completion() {
        use cyder_database::runtime::DatabaseWorkload;
        let app =
            TestAppStateBuilder::new(TestDatabase::new_sqlite_default("trace-late.sqlite").await)
                .performance_log_config(Default::default())
                .build()
                .await;
        let mut trace = TraceSpan::new(
            app.performance_log(),
            app.database(),
            Operation::SelfStatistics,
            EventKind::Request,
            None,
        );
        let id = trace.correlation_id().unwrap().to_string();
        let (entered, wait) = tokio::sync::oneshot::channel();
        let (release, released) = tokio::sync::oneshot::channel();
        let context = trace.context.clone();
        let runtime = app.database().clone();
        let caller = tokio::spawn(async move {
            propagate(
                context,
                runtime.run_test_operation(DatabaseWorkload::Foreground, move || {
                    Box::pin(async move {
                        entered.send(()).unwrap();
                        released.await.unwrap();
                        Ok(())
                    })
                }),
            )
            .await
        });
        wait.await.unwrap();
        trace.finish(Outcome::Timeout);
        caller.abort();
        let _ = caller.await;
        release.send(()).unwrap();
        app.shutdown_persistence().await;
        let events = super::super::tests::events(app.performance_log().root()).await;
        let linked = events
            .iter()
            .filter(|event| event["correlation_id"] == id)
            .collect::<Vec<_>>();
        assert_eq!(linked.len(), 2);
        let request = linked
            .iter()
            .find(|event| event["kind"] == "REQUEST")
            .unwrap();
        assert_eq!(request["outcome"], "TIMEOUT");
        assert_eq!(request["database_pending_operations"], 1);
        assert!(request["sql_count"].is_null());
        let actual = linked
            .iter()
            .find(|event| event["kind"] == "DATABASE_COMPLETION")
            .unwrap();
        assert_eq!(actual["outcome"], "SUCCESS");
        assert_eq!(actual["completed_after_caller"], true);
        assert_eq!(actual["sql_count"], 0);
        assert!(actual["database_operation_id"].is_u64());
    }

    #[tokio::test]
    async fn read_owner_propagates_sql_and_summary_is_emitted_once() {
        let app = TestAppStateBuilder::new(
            TestDatabase::new_sqlite_default("trace-read-owner.sqlite").await,
        )
        .performance_log_config(Default::default())
        .build()
        .await;
        let mut trace = TraceSpan::new(
            app.performance_log(),
            app.database(),
            Operation::SelfStatistics,
            EventKind::Request,
            None,
        );
        let id = trace.correlation_id().unwrap();
        trace
            .run(async {
                describe_query(Some(60_000), 1, Some(10));
                let owner = app.clone();
                app.metrics()
                    .read_statistics(move || async move {
                        RequestQueryRepository::capture_boundary(owner.database())
                            .await
                            .map_err(|_| "safe failure".to_owned())?;
                        describe_rows(0);
                        Ok(serde_json::json!({"items":[]}))
                    })
                    .await
                    .unwrap();
            })
            .await;
        trace.finish(Outcome::Success);
        trace.finish(Outcome::Failure);
        app.performance_log()
            .close_and_drain_until(Deadline::now() + Duration::from_secs(5))
            .await;
        let events = super::super::tests::events(app.performance_log().root()).await;
        let requests = events
            .iter()
            .filter(|event| event["kind"] == "REQUEST" && event["correlation_id"] == id.to_string())
            .collect::<Vec<_>>();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["sql_count"], 1);
        assert_eq!(requests[0]["query_span_ms"], 60_000);
        assert_eq!(requests[0]["page_size"], 10);
        assert_eq!(requests[0]["returned_rows"], 0);
        assert_eq!(requests[0]["outcome"], "SUCCESS");
        app.shutdown_persistence().await;
    }
}
