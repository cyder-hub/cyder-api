use super::persistence::{TerminalPersistOutcome, TerminalPersistenceError};
use super::*;
use crate::service::request_evidence::{
    RequestCompletionCostApplicability, RequestCompletionReceiver,
};
use cyder_database::test_support::{terminal as native_fixture, terminal_read::load_terminal};
use cyder_database::{TestDatabase, terminal::TerminalCommit};
use cyder_domain::{
    cost::{accounting::AccountingMode, rate_card::*, rating::request::*, rating::*},
    request_evidence::{RequestRecordId, facts::*},
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

fn terminal_input(request_id: &str, record_id: i64) -> TerminalRequestInput {
    let value = native_fixture::input(record_id, AccountingMode::CostOnly, Some((300, 0)));
    let mut graph = value.terminal().input().clone();
    graph.record.request_id = RequestRecordId::parse(request_id).unwrap();
    TerminalRequestInput::new(
        TerminalRecord::try_new(graph).unwrap(),
        value.rated().clone(),
        value.pricing().cloned().map(Box::new),
        None,
    )
}
fn committed(input: &TerminalRequestInput, already_persisted: bool) -> TerminalPersistOutcome {
    let record = &input.terminal().input().record;
    TerminalPersistOutcome::Committed {
        commit: TerminalCommit {
            record_id: record.record_id.get(),
            request_id: record.request_id.as_str().into(),
            persisted_at: record.persisted_at,
            wallet: None,
        },
        already_persisted,
    }
}

struct CountingPersister {
    attempts: AtomicUsize,
    fail_first: bool,
}

fn submission_with_receipt(
    sequence: SubmissionSequence,
    input: TerminalRequestInput,
) -> (EvidenceSubmission, RequestCompletionReceiver) {
    submission_with_terminal_receipt(
        sequence,
        input,
        cyder_domain::enums::RequestRecordStatus::Success,
        cyder_domain::enums::ExecutionStage::DownstreamSend,
    )
}

fn submission_with_terminal_receipt(
    sequence: SubmissionSequence,
    input: TerminalRequestInput,
    request_status: cyder_domain::enums::RequestRecordStatus,
    terminal_stage: cyder_domain::enums::ExecutionStage,
) -> (EvidenceSubmission, RequestCompletionReceiver) {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let mut completion = RequestCompletionNotifier::new(
        sender,
        input.terminal().input().record.request_id.clone(),
        request_status,
        terminal_stage,
        true,
    );
    completion.set_terminal(input.terminal());
    (
        EvidenceSubmission::with_resources(sequence, input, Vec::new(), Some(completion)),
        RequestCompletionReceiver::new(receiver),
    )
}

struct FixedPersister(Result<bool, TerminalPersistenceError>);

#[async_trait::async_trait]
impl EvidencePersister for FixedPersister {
    async fn persist(
        &self,
        input: &TerminalRequestInput,
        _stages: &[StageTiming],
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
        self.0.map(|existing| committed(input, existing))
    }
}

struct PanickingPersister;

#[async_trait::async_trait]
impl EvidencePersister for PanickingPersister {
    async fn persist(
        &self,
        _input: &TerminalRequestInput,
        _stages: &[StageTiming],
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
        panic!("scripted persistence panic")
    }
}

struct BlockingPersister {
    started: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
}
#[async_trait::async_trait]
impl EvidencePersister for BlockingPersister {
    async fn persist(
        &self,
        input: &TerminalRequestInput,
        _stages: &[StageTiming],
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
        self.started.notify_one();
        self.release.notified().await;
        Ok(committed(input, false))
    }
}

#[async_trait::async_trait]
impl EvidencePersister for CountingPersister {
    async fn persist(
        &self,
        input: &TerminalRequestInput,
        _stages: &[StageTiming],
    ) -> Result<TerminalPersistOutcome, TerminalPersistenceError> {
        input.verify_first_write().unwrap();
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst);
        if self.fail_first && attempt == 0 {
            return Err(TerminalPersistenceError {
                category: EvidenceErrorCategory::Execution,
                transient: true,
            });
        }
        Ok(committed(input, false))
    }
}

#[test]
fn persistence_concurrency_remains_single_writer_for_sqlite() {
    assert_eq!(persistence_concurrency(DatabaseBackendKind::Sqlite, 32), 1);
    assert_eq!(persistence_concurrency(DatabaseBackendKind::Postgres, 3), 3);
}

#[tokio::test]
async fn pre_dispatch_reservation_rejects_overload_and_drop_returns_both_slots() {
    let database = TestDatabase::new_sqlite_default("reserved-capacity.sqlite").await;
    let writer = EvidenceWriter::with_config(
        database.runtime(),
        EvidenceWriterConfig {
            queue_capacity: 1,
            admission_wait_timeout_ms: 1,
            ..Default::default()
        },
    );
    let slots = Arc::new(Semaphore::new(2));
    let reservation = writer
        .reserve_request(slots.clone().acquire_owned().await.unwrap())
        .await
        .unwrap();
    assert!(matches!(
        writer
            .reserve_request(slots.clone().acquire_owned().await.unwrap())
            .await,
        Err(EvidenceGapReason::AdmissionTimeout)
    ));
    assert_eq!(
        writer.snapshot().gap_total,
        0,
        "pre-dispatch rejection is not lost terminal evidence"
    );
    drop(reservation);
    assert_eq!(slots.available_permits(), 2);
    let reservation = writer
        .reserve_request(slots.clone().acquire_owned().await.unwrap())
        .await
        .unwrap();
    drop(reservation);
    assert!(writer.close_and_drain().await.completed);
}

#[tokio::test]
async fn drain_closes_new_reservations_and_waits_for_the_already_reserved_commit() {
    let database = TestDatabase::new_sqlite_default("reserved-drain.sqlite").await;
    let writer = Arc::new(EvidenceWriter::with_test_dependencies(
        database.runtime(),
        EvidenceWriterConfig::default(),
        Arc::new(CountingPersister {
            attempts: AtomicUsize::new(0),
            fail_first: false,
        }),
        Arc::new(TokioRetrySleeper),
    ));
    let slots = Arc::new(Semaphore::new(2));
    let reservation = writer
        .reserve_request(slots.clone().acquire_owned().await.unwrap())
        .await
        .unwrap();
    let owner = writer.clone();
    let drain = tokio::spawn(async move { owner.close_and_drain().await });
    tokio::time::timeout(Duration::from_secs(1), async {
        while writer.can_dispatch() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!drain.is_finished());
    assert!(matches!(
        writer
            .reserve_request(slots.clone().acquire_owned().await.unwrap())
            .await,
        Err(EvidenceGapReason::WriterNotAccepting)
    ));
    assert!(
        writer
            .admit_submission(
                EvidenceSubmission::new(
                    writer.allocate_submission_sequence(),
                    terminal_input("12000000-0000-4000-8000-000000000083", 1083)
                )
                .with_reservation(Some(reservation))
            )
            .await
            .accepted()
    );
    let report = drain.await.unwrap();
    assert!(report.completed);
    assert_eq!(report.inserted, 1);
    assert_eq!(report.gaps, 0);
    assert_eq!(report.unfinished, 0);
}

#[tokio::test]
async fn reserved_submission_waits_for_bytes_without_losing_its_queue_slot_or_commit_receipt() {
    let database = TestDatabase::new_sqlite_default("reserved-byte-wait.sqlite").await;
    let first = terminal_input("12000000-0000-4000-8000-000000000081", 1081);
    let second = terminal_input("12000000-0000-4000-8000-000000000082", 1082);
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let writer = Arc::new(EvidenceWriter::with_test_dependencies(
        database.runtime(),
        EvidenceWriterConfig {
            queue_capacity: 2,
            admission_wait_timeout_ms: 1,
            max_buffered_bytes: first
                .buffered_size_bytes()
                .unwrap()
                .max(second.buffered_size_bytes().unwrap()),
            ..Default::default()
        },
        Arc::new(BlockingPersister {
            started: started.clone(),
            release: release.clone(),
        }),
        Arc::new(TokioRetrySleeper),
    ));
    let slots = Arc::new(Semaphore::new(2));
    let first_reservation = writer
        .reserve_request(slots.clone().acquire_owned().await.unwrap())
        .await
        .unwrap();
    let second_reservation = writer
        .reserve_request(slots.clone().acquire_owned().await.unwrap())
        .await
        .unwrap();
    let mut completion = second_reservation.subscribe();
    assert!(
        writer
            .admit_submission(
                EvidenceSubmission::new(writer.allocate_submission_sequence(), first)
                    .with_reservation(Some(first_reservation))
            )
            .await
            .accepted()
    );
    started.notified().await;
    let owner = writer.clone();
    let mut admission = tokio::spawn(async move {
        owner
            .admit_submission(
                EvidenceSubmission::new(owner.allocate_submission_sequence(), second)
                    .with_reservation(Some(second_reservation)),
            )
            .await
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(20), &mut admission)
            .await
            .is_err()
    );
    assert_eq!(writer.snapshot().gap_total, 0);
    assert!(completion.borrow().is_none());
    release.notify_one();
    assert!(admission.await.unwrap().accepted());
    started.notified().await;
    assert!(completion.borrow().is_none(), "enqueue is not a commit");
    release.notify_one();
    completion
        .wait_for(|result| result.is_some())
        .await
        .unwrap();
    assert_eq!(
        *completion.borrow(),
        Some(RequestCompletionPersistence::Inserted)
    );
    assert_eq!(writer.flush().await.unwrap().inserted, 2);
    assert_eq!(writer.snapshot().gap_total, 0);
    assert_eq!(writer.snapshot().buffered_bytes, 0);
    assert_eq!(slots.available_permits(), 2);
    assert!(writer.close_and_drain().await.completed);
}

#[tokio::test]
async fn submission_retries_then_flushes_and_drains_under_the_same_owner() {
    let database = TestDatabase::new_sqlite_default("evidence-writer-retry.sqlite").await;
    let persister = Arc::new(CountingPersister {
        attempts: AtomicUsize::new(0),
        fail_first: true,
    });
    let writer = EvidenceWriter::with_test_dependencies(
        database.runtime(),
        EvidenceWriterConfig {
            retry_initial_backoff_ms: 1,
            retry_max_backoff_ms: 1,
            ..EvidenceWriterConfig::default()
        },
        persister.clone(),
        Arc::new(TokioRetrySleeper),
    );
    let sequence = writer.allocate_submission_sequence();
    assert!(
        writer
            .admit_submission(EvidenceSubmission::new(
                sequence,
                terminal_input("12000000-0000-4000-8000-000000000001", 1001,),
            ))
            .await
            .accepted()
    );
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.inserted, 1);
    assert_eq!(flush.retry_attempts, 1);
    assert_eq!(persister.attempts.load(Ordering::SeqCst), 2);
    let drain = writer.close_and_drain().await;
    assert!(drain.completed);
    assert_eq!(drain.inserted, 1);
}

#[tokio::test]
async fn completion_receipt_distinguishes_existing_failure_and_worker_panic_without_rerating() {
    for (suffix, persister, expected) in [
        (
            "existing",
            Arc::new(FixedPersister(Ok(true))) as Arc<dyn EvidencePersister>,
            RequestCompletionPersistence::AlreadyPersisted,
        ),
        (
            "failure",
            Arc::new(FixedPersister(Err(TerminalPersistenceError {
                category: EvidenceErrorCategory::Invariant,
                transient: false,
            }))) as Arc<dyn EvidencePersister>,
            RequestCompletionPersistence::Failed {
                reason: EvidenceGapReason::PermanentPersistenceError,
                error_category: Some(EvidenceErrorCategory::Invariant),
            },
        ),
        (
            "panic",
            Arc::new(PanickingPersister) as Arc<dyn EvidencePersister>,
            RequestCompletionPersistence::Failed {
                reason: EvidenceGapReason::WorkerPanicked,
                error_category: Some(EvidenceErrorCategory::Invariant),
            },
        ),
    ] {
        let database_name = format!("evidence-completion-receipt-{suffix}.sqlite");
        let database = TestDatabase::new_sqlite_default(&database_name).await;
        let writer = EvidenceWriter::with_test_dependencies(
            database.runtime(),
            EvidenceWriterConfig {
                max_persist_attempts: 1,
                ..EvidenceWriterConfig::default()
            },
            persister,
            Arc::new(TokioRetrySleeper),
        );
        let sequence = writer.allocate_submission_sequence();
        let (submission, receiver) = submission_with_receipt(
            sequence,
            terminal_input("12000000-0000-4000-8000-000000000020", 1020),
        );
        assert!(writer.admit_submission(submission).await.accepted());
        let receipt = receiver
            .wait_until(tokio::time::Instant::now() + std::time::Duration::from_secs(2))
            .await
            .unwrap();
        assert_eq!(receipt.persistence, expected);
        assert_eq!(
            receipt.cost.applicability,
            RequestCompletionCostApplicability::Applicable
        );
        assert_eq!(receipt.cost.currency.as_ref().unwrap().as_str(), "USD");
        assert_eq!(receipt.cost.amount_picos.unwrap().get(), 0);
        assert_eq!(
            receipt.cost.completeness,
            cyder_domain::model_diagnostics::CostCompleteness::Complete
        );
        assert_eq!(receipt.cost.component_count, 1);
        assert_eq!(receipt.cost.unknown_component_count, 0);
        assert_eq!(receipt.cost.incomplete_component_count, 0);
        assert_eq!(receipt.cost.settlement_status, None);
        assert!(writer.close_and_drain().await.completed);
        database.runtime().close_and_drain().await;
    }
}

#[tokio::test]
async fn dropping_completion_receiver_does_not_cancel_writer_or_duplicate_persistence() {
    let database =
        TestDatabase::new_sqlite_default("evidence-completion-receiver-dropped.sqlite").await;
    let persister = Arc::new(CountingPersister {
        attempts: AtomicUsize::new(0),
        fail_first: false,
    });
    let writer = EvidenceWriter::with_test_dependencies(
        database.runtime(),
        EvidenceWriterConfig::default(),
        persister.clone(),
        Arc::new(TokioRetrySleeper),
    );
    let sequence = writer.allocate_submission_sequence();
    let (submission, receiver) = submission_with_receipt(
        sequence,
        terminal_input("12000000-0000-4000-8000-000000000021", 1021),
    );
    drop(receiver);
    assert!(writer.admit_submission(submission).await.accepted());
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.inserted, 1);
    assert_eq!(persister.attempts.load(Ordering::SeqCst), 1);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn committed_upstream_failure_receipt_keeps_the_request_terminal_outcome() {
    let database =
        TestDatabase::new_sqlite_default("evidence-completion-upstream-failure.sqlite").await;
    let writer = EvidenceWriter::with_test_dependencies(
        database.runtime(),
        EvidenceWriterConfig::default(),
        Arc::new(FixedPersister(Ok(false))),
        Arc::new(TokioRetrySleeper),
    );
    let sequence = writer.allocate_submission_sequence();
    let (submission, receiver) = submission_with_terminal_receipt(
        sequence,
        terminal_input("12000000-0000-4000-8000-000000000022", 1022),
        cyder_domain::enums::RequestRecordStatus::Error,
        cyder_domain::enums::ExecutionStage::UpstreamResponse,
    );
    assert!(writer.admit_submission(submission).await.accepted());
    let receipt = receiver
        .wait_until(tokio::time::Instant::now() + std::time::Duration::from_secs(2))
        .await
        .unwrap();
    assert_eq!(
        receipt.request_status,
        cyder_domain::enums::RequestRecordStatus::Error
    );
    assert_eq!(
        receipt.terminal_stage,
        cyder_domain::enums::ExecutionStage::UpstreamResponse
    );
    assert_eq!(receipt.persistence, RequestCompletionPersistence::Inserted);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn inserted_receipt_and_sequence_barrier_wait_for_the_owned_commit_result() {
    let database = TestDatabase::new_sqlite_default("native-writer-commit-barrier.sqlite").await;
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let writer = Arc::new(EvidenceWriter::with_test_dependencies(
        database.runtime(),
        Default::default(),
        Arc::new(BlockingPersister {
            started: started.clone(),
            release: release.clone(),
        }),
        Arc::new(TokioRetrySleeper),
    ));
    let sequence = writer.allocate_submission_sequence();
    let (submission, receiver) = submission_with_receipt(
        sequence,
        terminal_input("12000000-0000-4000-8000-000000000023", 1023),
    );
    assert!(writer.admit_submission(submission).await.accepted());
    tokio::time::timeout(Duration::from_secs(2), started.notified())
        .await
        .unwrap();
    let receipt =
        tokio::spawn(receiver.wait_until(tokio::time::Instant::now() + Duration::from_secs(2)));
    let barrier = tokio::spawn({
        let writer = writer.clone();
        async move { writer.flush().await }
    });
    assert!(!receipt.is_finished());
    assert!(!barrier.is_finished());
    assert_eq!(writer.snapshot().inserted, 0);
    release.notify_one();
    assert_eq!(
        receipt.await.unwrap().unwrap().persistence,
        RequestCompletionPersistence::Inserted
    );
    let flushed = barrier.await.unwrap().unwrap();
    assert_eq!(flushed.completed_sequence, Some(sequence));
    assert_eq!(flushed.inserted, 1);
    assert_eq!(flushed.gaps, 0);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn writer_rejects_new_submission_after_owner_drain() {
    let database = TestDatabase::new_sqlite_default("evidence-writer-closed.sqlite").await;
    let writer = EvidenceWriter::with_test_dependencies(
        database.runtime(),
        EvidenceWriterConfig::default(),
        Arc::new(CountingPersister {
            attempts: AtomicUsize::new(0),
            fail_first: false,
        }),
        Arc::new(TokioRetrySleeper),
    );
    assert!(writer.close_and_drain().await.completed);
    let outcome = writer
        .admit_submission(EvidenceSubmission::new(
            writer.allocate_submission_sequence(),
            terminal_input("12000000-0000-4000-8000-000000000002", 1002),
        ))
        .await;
    assert!(matches!(outcome, EvidenceAdmissionResult::Gap { .. }));
}

#[tokio::test]
async fn repository_writer_persists_native_graph_visible_to_manager_queries() {
    let database = TestDatabase::new_sqlite_default("native-writer-repository.sqlite").await;
    native_fixture::seed(&database, AccountingMode::CostOnly, false).await;
    let existing = native_fixture::input(23000, AccountingMode::CostOnly, None);
    assert!(matches!(
        cyder_database::terminal::TerminalStore::persist(&database, existing.clone())
            .await
            .unwrap(),
        cyder_database::terminal::TerminalPersistOutcome::Inserted(_)
    ));
    let restarted = EvidenceWriter::new(database.runtime());
    assert!(restarted.admit_input(existing).await.accepted());
    let restart_flush = restarted.flush().await.unwrap();
    assert_eq!(restart_flush.inserted, 0, "{restart_flush:?}");
    assert_eq!(restart_flush.already_persisted, 1, "{restart_flush:?}");
    assert!(restarted.close_and_drain().await.completed);

    let writer = EvidenceWriter::new(database.runtime());
    let next = native_fixture::input(23001, AccountingMode::CostOnly, None);
    let request_id = next
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    assert!(writer.admit_input(next).await.accepted());
    let flush = writer.flush().await.unwrap();
    assert_eq!(flush.inserted, 1, "{flush:?}");
    let committed = load_terminal(&database, &request_id).await.unwrap();
    assert_eq!(committed.input().data.primary_amount_picos.get(), 10);

    let row = committed.input();
    assert_eq!(
        row.record.status,
        cyder_domain::enums::RequestRecordStatus::Success
    );
    assert_eq!(
        serde_json::to_value(row.data.detail_json.terminal_stage).unwrap(),
        "DOWNSTREAM_DELIVERY"
    );
    assert_eq!(
        row.data.primary_usage_flags.request_status(),
        Some(cyder_domain::request_evidence::facts::UsageStatus::FinalComplete)
    );
    assert_eq!(row.record.model_id.map(|id| id.get()), Some(10));
    assert!(row.tools.is_empty());
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn repository_performance_trace_preserves_write_retry_and_parent_link() {
    use crate::service::{bootstrap::TestAppStateBuilder, performance_log::tests::events};
    let database = TestDatabase::new_sqlite_default("writer-performance.sqlite").await;
    native_fixture::seed(&database, AccountingMode::CostOnly, false).await;
    let input = native_fixture::input(23000, AccountingMode::CostOnly, None);
    let parent = input
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    let app = TestAppStateBuilder::new(database.clone())
        .performance_log_config(Default::default())
        .build()
        .await;
    assert!(
        app.evidence_writer()
            .admit_input(input.clone())
            .await
            .accepted()
    );
    assert_eq!(app.evidence_writer().flush().await.unwrap().inserted, 1);
    assert!(app.evidence_writer().admit_input(input).await.accepted());
    let retry = app.evidence_writer().flush().await.unwrap();
    assert_eq!(retry.inserted, 1);
    assert_eq!(retry.already_persisted, 1);
    app.shutdown_persistence().await;
    let events = events(app.performance_log().root()).await;
    let writes = events
        .iter()
        .filter(|event| {
            event["operation"] == "TERMINAL_PERSISTENCE"
                && event["kind"] == "BACKGROUND"
                && event["sql_count"].is_number()
        })
        .collect::<Vec<_>>();
    assert_eq!(writes.len(), 2);
    assert!(writes.iter().all(|event| event["parent_id"] == parent
        && event["outcome"] == "SUCCESS"
        && event["sql_count"].as_u64().unwrap() > 0));
    assert_ne!(writes[0]["correlation_id"], writes[1]["correlation_id"]);
    assert_eq!(
        events
            .iter()
            .filter(|event| event["operation"] == "TERMINAL_PERSISTENCE"
                && event["kind"] == "BACKGROUND")
            .count(),
        2,
        "phase timing must not add per-request log events"
    );
    let queue = events
        .iter()
        .filter(|event| {
            event["stages"]
                .as_array()
                .is_some_and(|stages| stages.iter().any(|stage| stage["stage"] == "WRITER_QUEUE"))
        })
        .collect::<Vec<_>>();
    assert_eq!(queue.len(), 2);
    assert!(queue.iter().all(|event| {
        event["parent_id"] == parent
            && event["stages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|stage| stage["stage"] == "WRITER_QUEUE")
                .unwrap()["count"]
                == 1
    }));
}

#[tokio::test]
async fn repository_writer_persists_native_graph_and_preserves_idempotency() {
    let database = TestDatabase::new_sqlite_default("native-writer-idempotency.sqlite").await;
    native_fixture::seed(&database, AccountingMode::CostOnly, false).await;
    let input = native_fixture::input(23000, AccountingMode::CostOnly, None);
    let request_id = input
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    let writer = EvidenceWriter::new(database.runtime());
    assert!(writer.admit_input(input.clone()).await.accepted());
    assert_eq!(writer.flush().await.unwrap().inserted, 1);
    let original = load_terminal(&database, &request_id).await.unwrap();
    assert!(writer.admit_input(input).await.accepted());
    let retry = writer.flush().await.unwrap();
    assert_eq!(retry.inserted, 1);
    assert_eq!(retry.already_persisted, 1);
    let stored = load_terminal(&database, &request_id).await.unwrap();
    assert_eq!(stored, original);
    assert_eq!(stored.input().data.primary_amount_picos.get(), 10);
    assert!(stored.input().tools.is_empty());
    assert_eq!(
        stored
            .input()
            .data
            .billing_json
            .billing_profile_version_id
            .unwrap()
            .get(),
        31
    );
    assert!(stored.input().data.billing_json.schedule.is_none());
    assert_eq!(stored.input().data.primary_wallet_amount_picos.get(), 0);
    assert!(
        cyder_database::credit_account::WalletRepository::get(&database, 7)
            .await
            .is_err()
    );
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}

fn price_payload(amount: i64) -> ValidatedPricingPayload {
    ValidatedPricingPayload::try_new(cyder_domain::model::BillingScene::Conversation, None,
        serde_json::from_value(serde_json::json!({"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":amount},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null})).unwrap()).unwrap()
}
async fn assert_saved_price(name: &str, periodic: Option<bool>, expected: i64) {
    use cyder_database::{
        catalog::rate_card::RateCardPricingRepository as Cards,
        credit_account::WalletRepository as Wallets,
        pricing_schedule::PricingScheduleRepository as Calendars,
    };
    use cyder_domain::cost::pricing_schedule::*;
    let db = TestDatabase::new_sqlite_default(name).await;
    let pricing = price_payload(expected);
    native_fixture::seed_with_pricing(&db, AccountingMode::WalletAndCost, true, pricing.clone())
        .await;
    let mut selected = pricing;
    let mut calendar = None;
    let mut version_id = 101;
    if let Some(matched) = periodic {
        let payload = ValidatedPricingSchedule::try_new(serde_json::from_value(serde_json::json!({"timezone":"UTC","rules":[{"rule_key":"window","name":"Window","day_kind":"EVERY_DAY","intervals":[{"start_minute":if matched {0} else {1},"end_minute":if matched {1} else {2}}]}],"include_dates":[],"exclude_dates":[]})).unwrap()).unwrap();
        let version = PricingScheduleVersion {
            id: 1201,
            schedule_id: 1200,
            effective_from: 1,
            created_at: 1,
            cancelled_at: None,
            cancellation_reason: None,
            canonical_payload: payload.canonical().into(),
        };
        Calendars::insert_with_initial_version(
            &db,
            PricingScheduleAggregate {
                root: PricingScheduleRoot {
                    id: 1200,
                    name: "Window".into(),
                    description: None,
                    revision: 0,
                    created_at: 1,
                    updated_at: 1,
                    archived_at: None,
                },
                versions: vec![version.clone()],
            },
            1,
        )
        .await
        .unwrap();
        selected = ValidatedPricingPayload::try_new(
            cyder_domain::model::BillingScene::Conversation,
            Some(1200),
            PricingPayload {
                standard: None,
                scheduled: Some(ScheduledPricing {
                    default_profile: price_payload(40).payload().standard.clone().unwrap(),
                    alternate_profile: price_payload(30).payload().standard.clone().unwrap(),
                }),
            },
        )
        .unwrap();
        let aggregate = Cards::get(&db, 100, 2).await.unwrap();
        let plan = aggregate
            .plan_version(0, 102, 100, selected.clone(), 2)
            .unwrap();
        Cards::commit_version(&db, 100, plan, 2).await.unwrap();
        version_id = 102;
        calendar = Some(version);
    }
    let base = native_fixture::input(1025, AccountingMode::WalletAndCost, None);
    let original = base.pricing().unwrap();
    let mut owner = original.primary().draft().clone();
    owner.card = Some(
        FrozenRateCard::try_new(
            FactId::try_new(version_id).unwrap(),
            MoneyCurrency::Usd,
            selected,
            1,
            calendar.as_ref(),
            100,
        )
        .unwrap(),
    );
    let pricing = FrozenRequestPricing::try_new(
        100,
        FrozenOwnerPricing::try_new(owner).unwrap(),
        Default::default(),
        Some(MoneyCurrency::Usd),
        original.fx(),
    )
    .unwrap();
    let value = native_fixture::rated_input(
        base.terminal().input().clone(),
        native_fixture::normalized_usage(0, 0),
        Some(pricing),
    );
    let request_id = value
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    let writer = EvidenceWriter::new(db.runtime());
    assert!(writer.admit_input(value.clone()).await.accepted());
    assert_eq!(writer.flush().await.unwrap().inserted, 1);
    assert!(writer.admit_input(value).await.accepted());
    assert_eq!(writer.flush().await.unwrap().already_persisted, 1);
    let stored = load_terminal(&db, &request_id).await.unwrap();
    let data = &stored.input().data;
    assert_eq!(data.primary_amount_picos.get(), expected);
    assert_eq!(data.primary_usd_amount_picos.get(), expected);
    assert_eq!(data.primary_wallet_amount_picos.get(), expected);
    assert_eq!(
        data.billing_json.rate_card_version_id.unwrap().get(),
        version_id
    );
    assert_eq!(
        data.billing_json
            .schedule
            .as_ref()
            .map(|s| (s.schedule_version_id.get(), s.matched)),
        periodic.map(|m| (1201, m))
    );
    let wallet = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(wallet.amounts().available(), 5 - expected);
    assert_eq!(wallet.amounts().consumed(), expected);
    assert_eq!(wallet.revision(), 1);
    assert!(writer.close_and_drain().await.completed);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn periodic_writer_saves_selected_calendar_and_single_user_debit() {
    assert_saved_price("writer-periodic-alternate.sqlite", Some(true), 30).await;
}
#[tokio::test]
async fn standard_writer_saves_price_without_a_calendar_reference() {
    assert_saved_price("writer-standard-price.sqlite", None, 15).await;
}
#[tokio::test]
async fn periodic_writer_saves_default_price_with_its_real_calendar_reference() {
    assert_saved_price("writer-periodic-default.sqlite", Some(false), 40).await;
}

#[tokio::test]
async fn diagnostic_event_bytes_are_reserved_by_writer_admission() {
    let db = TestDatabase::new_sqlite_default("writer-diagnostic-byte-budget.sqlite").await;
    let base = native_fixture::input(1009, AccountingMode::CostOnly, None);
    let base_bytes = base.buffered_size_bytes().unwrap();
    let diagnostic: Diagnostic=serde_json::from_value(serde_json::json!({"request":{"events":[{"phase":"REQUEST_DECODE","semantic_object":"REQUEST_ENVELOPE","action":"DROP","reason_code":"UNSUPPORTED_CONTENT","impact":"SEMANTIC_LOSS","occurrence_count":1,"parameters":{}}]},"response":{"events":[]}})).unwrap();
    let input = native_fixture::extend_observations(
        base,
        RequestSource::AdminDiagnostic,
        TransformStatus::Lossy,
        TransformStatus::Passthrough,
        Some(diagnostic),
    );
    assert!(input.buffered_size_bytes().unwrap() > base_bytes);
    let persister = Arc::new(CountingPersister {
        attempts: AtomicUsize::new(0),
        fail_first: false,
    });
    let writer = EvidenceWriter::with_test_dependencies(
        db.runtime(),
        EvidenceWriterConfig {
            max_buffered_bytes: base_bytes,
            ..Default::default()
        },
        persister.clone(),
        Arc::new(TokioRetrySleeper),
    );
    assert!(matches!(
        writer.admit_input(input).await,
        EvidenceAdmissionResult::Gap {
            reason: EvidenceGapReason::EnvelopeExceedsBufferBudget,
            ..
        }
    ));
    assert_eq!(persister.attempts.load(Ordering::SeqCst), 0);
    assert_eq!(writer.snapshot().buffered_bytes, 0);
    assert!(writer.close_and_drain().await.completed);
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sensitive_content_writer_reserves_summary_rolls_back_faults_and_debits_once() {
    use cyder_database::{
        credit_account::WalletRepository as Wallets, terminal::TerminalRequestInput,
    };
    let database = TestDatabase::new_sqlite_default("native-writer-user-wallet.sqlite").await;
    native_fixture::seed(&database, AccountingMode::WalletAndCost, true).await;
    let input = native_fixture::input(23000, AccountingMode::WalletAndCost, None);
    let request_id = input
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    let absent = TerminalRequestInput::new(
        input.terminal().clone(),
        input.rated().clone(),
        input.pricing().cloned().map(Box::new),
        None,
    );
    let base_bytes = absent.buffered_size_bytes().unwrap();
    let exact_bytes = input.buffered_size_bytes().unwrap();
    assert!(exact_bytes > base_bytes);
    let summary = native_fixture::sensitive(23000).validate().unwrap();
    let budget_writer = EvidenceWriter::with_config(
        database.runtime(),
        EvidenceWriterConfig {
            max_buffered_bytes: base_bytes,
            ..Default::default()
        },
    );
    assert!(matches!(
        budget_writer.admit_input(input).await,
        EvidenceAdmissionResult::Gap {
            reason: EvidenceGapReason::EnvelopeExceedsBufferBudget,
            ..
        }
    ));
    assert_eq!(budget_writer.snapshot().buffered_bytes, 0);
    assert!(budget_writer.close_and_drain().await.completed);
    let input = native_fixture::input(23000, AccountingMode::WalletAndCost, None);
    let before = Wallets::get(&database, 7).await.unwrap();
    database.execute_batch("CREATE TRIGGER test_writer_sensitive_summary_failure BEFORE INSERT ON request_sensitive_content_summary BEGIN SELECT RAISE(ABORT,'synthetic writer summary failure'); END;").await.unwrap();
    let failed_writer = EvidenceWriter::with_config(database.runtime(), Default::default());
    assert!(failed_writer.admit_input(input.clone()).await.accepted());
    let fault = failed_writer.flush().await.unwrap();
    assert_eq!(fault.gaps, 1);
    assert_eq!(failed_writer.snapshot().permanent_failures, 1);
    assert_eq!(failed_writer.snapshot().buffered_bytes, 0);
    assert_eq!(Wallets::get(&database, 7).await.unwrap(), before);
    assert!(matches!(
        load_terminal(&database, &request_id).await,
        Err(cyder_database::terminal::TerminalStoreError::Database(
            diesel::result::Error::NotFound
        ))
    ));
    assert!(
        cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
            &database,
            request_id.clone()
        )
        .await
        .unwrap()
        .is_none()
    );
    #[derive(diesel::QueryableByName)]
    struct RetiredTableCount {
        #[diesel(sql_type = diesel::sql_types::BigInt)]
        count: i64,
    }
    let retired = cyder_database::test_support::SqliteFixtureConnection::connect(database.database_url()).unwrap()
        .get_result::<RetiredTableCount>("SELECT COUNT(*) AS count FROM sqlite_master WHERE type='table' AND name IN ('request_diagnostic_context','request_transform_issue_projection','request_transform_segment_projection')")
        .unwrap();
    assert_eq!(retired.count, 0);
    assert!(failed_writer.close_and_drain().await.completed);
    database
        .execute_batch("DROP TRIGGER test_writer_sensitive_summary_failure")
        .await
        .unwrap();
    let writer = EvidenceWriter::with_config(
        database.runtime(),
        EvidenceWriterConfig {
            max_buffered_bytes: exact_bytes,
            ..Default::default()
        },
    );
    assert!(writer.admit_input(input.clone()).await.accepted());
    assert_eq!(writer.flush().await.unwrap().inserted, 1);
    assert!(writer.admit_input(input.clone()).await.accepted());
    let replay = writer.flush().await.unwrap();
    assert_eq!(replay.inserted, 1);
    assert_eq!(replay.already_persisted, 1);
    // A same-pair retry returns the committed result before examining its body.
    assert!(writer.admit_input(absent).await.accepted());
    let retry = writer.flush().await.unwrap();
    assert_eq!(retry.already_persisted, 2);
    assert_eq!(retry.conflicts, 0);
    // A reused UUID paired with a different record id remains a conflict.
    let other = native_fixture::input(23001, AccountingMode::WalletAndCost, None);
    let mut graph = other.terminal().input().clone();
    graph.record.request_id = RequestRecordId::parse(&request_id).unwrap();
    let conflict = TerminalRequestInput::new(
        cyder_domain::request_evidence::facts::TerminalRecord::try_new(graph).unwrap(),
        other.rated().clone(),
        other.pricing().cloned().map(Box::new),
        Some(native_fixture::sensitive(23001)),
    );
    assert!(writer.admit_input(conflict).await.accepted());
    assert_eq!(writer.flush().await.unwrap().conflicts, 1);
    assert_eq!(writer.snapshot().buffered_bytes, 0);
    assert_eq!(
        cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
            &database, request_id
        )
        .await
        .unwrap(),
        Some(summary)
    );
    let wallet = Wallets::get(&database, 7).await.unwrap();
    assert_eq!(wallet.revision(), 1);
    assert_eq!(wallet.amounts().available(), -5);
    assert_eq!(wallet.amounts().consumed(), 10);
    assert!(writer.close_and_drain().await.completed);
    database.runtime().close_and_drain().await;
}
