use super::*;
use cyder_domain::{
    channel::ChannelApiId,
    enums::{
        ActualResponseMode, ProxyErrorCode, RequestOperation, RequestRecordStatus, UpstreamOutcome,
    },
    statistics::quality::{QualityFailureEvidence, classify_quality_failure},
};
use std::sync::{
    Mutex as StdMutex,
    atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering},
};

struct ManualClock {
    wall: AtomicI64,
    elapsed: AtomicU64,
}
impl ManualClock {
    fn new(now: i64) -> Self {
        Self {
            wall: AtomicI64::new(now),
            elapsed: AtomicU64::new(0),
        }
    }
    fn next_tick(&self) {
        self.wall
            .fetch_add(EVALUATION_INTERVAL_MS, Ordering::SeqCst);
    }
}
impl EvaluationClock for ManualClock {
    fn now_ms(&self) -> i64 {
        self.wall.load(Ordering::SeqCst)
    }
    fn elapsed_ms(&self) -> u64 {
        self.elapsed.load(Ordering::SeqCst)
    }
}
struct FakeSource {
    settings: StdMutex<NotificationSettings>,
    facts: StdMutex<Vec<OperationsTerminalFact>>,
    clock: Arc<ManualClock>,
    page_ms: AtomicU64,
    page_after: StdMutex<Vec<Option<OperationsTerminalCursor>>>,
    current_cost: AtomicU64,
    terminal_observation: StdMutex<ObservationState>,
    source_error: AtomicBool,
}
impl FakeSource {
    fn new(clock: Arc<ManualClock>, facts: Vec<OperationsTerminalFact>) -> Self {
        Self {
            settings: StdMutex::new(NotificationSettings::default()),
            facts: StdMutex::new(facts),
            clock,
            page_ms: AtomicU64::new(0),
            page_after: StdMutex::new(vec![]),
            current_cost: AtomicU64::new(0),
            terminal_observation: StdMutex::new(ObservationState::Fresh),
            source_error: AtomicBool::new(false),
        }
    }
}
#[async_trait::async_trait]
impl EvaluationSource for FakeSource {
    async fn settings(
        &self,
        _: OperationsReadBudget,
    ) -> Result<NotificationSettings, PersistenceError> {
        Ok(self.settings.lock().unwrap().clone())
    }
    async fn terminals(
        &self,
        query: OperationsTerminalQuery,
        budget: OperationsReadBudget,
    ) -> Result<OperationsTerminalPage, PersistenceError> {
        if self.source_error.load(Ordering::SeqCst) {
            budget.cancel();
            return Err(PersistenceError::DatabaseFatal(Some(
                "invalid operations dimension".into(),
            )));
        }
        self.page_after.lock().unwrap().push(query.after);
        self.clock
            .elapsed
            .fetch_add(self.page_ms.load(Ordering::SeqCst), Ordering::SeqCst);
        let source = self.facts.lock().unwrap();
        let all = source
            .iter()
            .filter(|fact| {
                fact.completed_at_ms >= query.start_ms && fact.completed_at_ms < query.end_ms
            })
            .collect::<Vec<_>>();
        let facts = all
            .iter()
            .filter(|fact| {
                query.after.is_none_or(|cursor| {
                    (fact.completed_at_ms, fact.cursor.record_id) > (cursor.at_ms, cursor.record_id)
                })
            })
            .take(query.limit)
            .map(|fact| (*fact).clone())
            .collect::<Vec<_>>();
        let next = (facts.len() == query.limit).then(|| facts.last().unwrap().cursor);
        Ok(OperationsTerminalPage {
            facts,
            next,
            observation: *self.terminal_observation.lock().unwrap(),
            coverage: OperationsTerminalCoverage {
                source_count: all.len() as i64,
                max_record_id: all
                    .iter()
                    .map(|fact| fact.cursor.record_id)
                    .max()
                    .unwrap_or(0),
                last_persisted_at_ms: 1,
            },
        })
    }
    async fn cost_page(
        &self,
        _: OperationsCostQuery,
        _: OperationsReadBudget,
    ) -> Result<OperationsCostPage, PersistenceError> {
        Ok(OperationsCostPage {
            facts: vec![],
            next: None,
        })
    }
    async fn cost_snapshot(
        &self,
        category: CostGapKind,
        now_ms: i64,
        _: OperationsReadBudget,
    ) -> Result<OperationsCostSnapshot, PersistenceError> {
        let count = if category == CostGapKind::MissingPrice {
            self.current_cost.load(Ordering::SeqCst)
        } else {
            0
        };
        Ok(OperationsCostSnapshot {
            count,
            oldest_ms: (count > 0).then_some(now_ms - 90 * 86_400_000),
            samples: if count > 0 {
                vec![OperationsCostFact {
                    record_id: 1,
                    request_id: uuid::Uuid::from_u128(1).to_string(),
                    observed_at_ms: now_ms - 90 * 86_400_000,
                }]
            } else {
                vec![]
            },
        })
    }
    async fn quality(&self, _: &mut FactQualityJob, _: OperationsReadBudget) -> Result<bool, ()> {
        Err(())
    }
}
fn key(kind: RuleKind) -> EventKey {
    EventKey {
        rule: kind,
        scope: EventScope::Service {
            provider_id: 1,
            channel_api: ChannelApiId::ChatCompletions,
            operation: RequestOperation::Conversation,
            response_mode: ActualResponseMode::NonStreaming,
        },
    }
}
fn fact(id: i64, time: i64, http: Option<u16>) -> OperationsTerminalFact {
    let status = if http.is_some() {
        RequestRecordStatus::Error
    } else {
        RequestRecordStatus::Success
    };
    let code = http.map(|status| match status {
        401 | 403 => ProxyErrorCode::UpstreamAuthenticationError,
        429 => ProxyErrorCode::UpstreamRateLimitError,
        _ => ProxyErrorCode::UpstreamServiceError,
    });
    OperationsTerminalFact {
        cursor: OperationsTerminalCursor {
            at_ms: time,
            record_id: id,
        },
        received_at_ms: time - 1000,
        completed_at_ms: time,
        request_id: RequestRecordId::parse(uuid::Uuid::from_u128(id as u128).to_string()).unwrap(),
        provider_id: Some(1),
        credential_id: Some(2),
        channel_api: Some(ChannelApiId::ChatCompletions),
        operation: RequestOperation::Conversation,
        response_mode: Some(ActualResponseMode::NonStreaming),
        status,
        dispatched: true,
        total_duration_ms: 1000,
        failure: classify_quality_failure(QualityFailureEvidence {
            status,
            code,
            dispatched: Some(true),
            upstream_outcome: Some(if http.is_some() {
                UpstreamOutcome::Failed
            } else {
                UpstreamOutcome::Succeeded
            }),
            upstream_http_status: http,
            user_known: true,
            primary_model_known: true,
        }),
        upstream_http_status: http,
    }
}
fn service(source: Arc<FakeSource>, clock: Arc<ManualClock>) -> OperationsEvaluationService {
    OperationsEvaluationService {
        source,
        clock,
        state: Mutex::new(Coordinator::default()),
    }
}
fn owners(now: i64) -> OwnerInputs {
    OwnerInputs::fixture(now, vec![])
}

#[tokio::test]
async fn default_scopes_are_discovered_without_enabling_latency_or_averaging_providers() {
    let now = 10_000_000_000;
    let clock = Arc::new(ManualClock::new(now));
    let mut facts = (1..=10)
        .map(|id| fact(id, now - 1000 + id, Some(500)))
        .collect::<Vec<_>>();
    let mut other = fact(11, now - 900, None);
    other.provider_id = Some(3);
    facts.push(other);
    let source = Arc::new(FakeSource::new(Arc::clone(&clock), facts));
    let app = service(source, clock);
    let batch = app.evaluate(&owners(now), &[]).await.unwrap();
    let failed = batch
        .rules
        .iter()
        .find(|rule| rule.config.key() == key(RuleKind::UpstreamAvailability))
        .unwrap();
    assert_eq!(failed.evaluation.verdict, RuleVerdict::Fault);
    assert_eq!(failed.evidence.affected_count, 10);
    assert_eq!(failed.evidence.sample_requests.len(), 3);
    assert!(
        !batch
            .rules
            .iter()
            .any(|rule| rule.config.kind == RuleKind::SlowResponse)
    );
}
#[tokio::test]
async fn simulated_five_second_tick_discards_late_page_and_resumes_same_cursor_after_thirty_seconds()
 {
    let now = 10_000_000_000;
    let clock = Arc::new(ManualClock::new(now));
    let source = Arc::new(FakeSource::new(
        Arc::clone(&clock),
        (1..=10)
            .map(|id| fact(id, now - 1000 + id, Some(500)))
            .collect(),
    ));
    source.page_ms.store(5_000, Ordering::SeqCst);
    let app = service(Arc::clone(&source), Arc::clone(&clock));
    let first = app
        .evaluate(&owners(now), &[key(RuleKind::UpstreamAvailability)])
        .await
        .unwrap();
    assert!(first.delayed);
    assert!(
        first
            .rules
            .iter()
            .filter(|rule| matches!(rule.config.scope, EventScope::Service { .. }))
            .all(|rule| rule.evaluation.observation == ObservationState::Unavailable)
    );
    assert_eq!(app.state.lock().await.service.as_ref().unwrap().after, None);
    clock.next_tick();
    source.page_ms.store(0, Ordering::SeqCst);
    let resumed = app.evaluate(&owners(clock.now_ms()), &[]).await.unwrap();
    assert!(resumed.due);
    assert_eq!(source.page_after.lock().unwrap()[..2], [None, None]);
}
#[tokio::test]
async fn disabling_then_reenabling_resets_proofs_and_closes_configuration_without_recovery() {
    let now = 10_000_000_000;
    let clock = Arc::new(ManualClock::new(now));
    let source = Arc::new(FakeSource::new(Arc::clone(&clock), vec![]));
    let app = service(Arc::clone(&source), Arc::clone(&clock));
    app.evaluate(&owners(now), &[key(RuleKind::UpstreamAvailability)])
        .await
        .unwrap();
    let mut config = RuleConfig::default_for(
        key(RuleKind::UpstreamAvailability).rule,
        key(RuleKind::UpstreamAvailability).scope,
    )
    .unwrap();
    config.enabled = false;
    {
        let mut settings = source.settings.lock().unwrap();
        settings.revision = SettingsRevision::new(2).unwrap();
        settings.rules = vec![config.clone()];
    }
    clock.next_tick();
    let disabled = app.evaluate(&owners(clock.now_ms()), &[]).await.unwrap();
    assert!(disabled.reset_holds);
    assert!(disabled.closed_by_configuration.contains(&config.key()));
    assert!(
        !disabled
            .rules
            .iter()
            .any(|rule| rule.config.key() == config.key())
    );
    {
        let mut settings = source.settings.lock().unwrap();
        settings.revision = SettingsRevision::new(3).unwrap();
        settings.rules[0].enabled = true;
    }
    clock.next_tick();
    let enabled = app.evaluate(&owners(clock.now_ms()), &[]).await.unwrap();
    assert!(enabled.reset_holds);
    assert!(!enabled.closed_by_configuration.contains(&config.key()));
    assert_eq!(
        enabled
            .rules
            .iter()
            .find(|rule| rule.config.key() == config.key())
            .unwrap()
            .evaluation
            .observation,
        ObservationState::NoSamples
    );
}
#[tokio::test]
async fn old_scan_empty_cannot_recover_when_current_unresolved_set_is_nonempty() {
    let now = 10_000_000_000;
    let clock = Arc::new(ManualClock::new(now));
    let source = Arc::new(FakeSource::new(Arc::clone(&clock), vec![]));
    source.current_cost.store(1, Ordering::SeqCst);
    let app = service(Arc::clone(&source), Arc::clone(&clock));
    let batch = app.evaluate(&owners(now), &[]).await.unwrap();
    let gap = batch
        .rules
        .iter()
        .find(|rule| {
            rule.config.scope
                == EventScope::CostGap {
                    category: CostGapKind::MissingPrice,
                }
        })
        .unwrap();
    assert_eq!(gap.evaluation.verdict, RuleVerdict::Fault);
    assert_eq!(gap.evidence.affected_count, 1);
    source.current_cost.store(0, Ordering::SeqCst);
    clock.next_tick();
    let cleared = app.evaluate(&owners(clock.now_ms()), &[]).await.unwrap();
    let gap = cleared
        .rules
        .iter()
        .find(|rule| {
            rule.config.scope
                == EventScope::CostGap {
                    category: CostGapKind::MissingPrice,
                }
        })
        .unwrap();
    assert_eq!(gap.evaluation.verdict, RuleVerdict::Healthy);
}
#[test]
fn recovery_proof_retains_first_success_and_requires_new_owner_work_after_fault() {
    let config = RuleConfig::default_for(
        RuleKind::CredentialAuthentication,
        EventScope::Credential { credential_id: 2 },
    )
    .unwrap();
    let mut scan = ServiceRuleScan::new(config, 1_000_000).unwrap();
    scan.last_failure_position = Some((800_000, 1));
    scan.first_success_position = Some((800_001, 2));
    let mut proof = AuthenticationProof::default();
    assert_eq!(proof.anchor(&scan), Some(800_001));
    scan.first_success_position = Some((810_000, 3));
    assert_eq!(proof.anchor(&scan), Some(800_001));
    scan.last_failure_position = Some((820_000, 4));
    scan.first_success_position = None;
    assert_eq!(proof.anchor(&scan), None);
    let input = super::super::OwnerRuleInput {
        observation: ObservationState::Fresh,
        failed: false,
        degraded: true,
        permanent_gap: false,
        last_success_at_ms: Some(100),
        pending: 0,
        capacity: None,
        oldest_pending_ms: None,
    };
    let mut owner = OwnerProof::default();
    assert_eq!(owner.observe(input), Some(100));
    let healthy = super::super::OwnerRuleInput {
        degraded: false,
        last_success_at_ms: Some(101),
        ..input
    };
    let baseline = owner.observe(healthy);
    assert_eq!(baseline, Some(100));
    assert_eq!(owner.observe(healthy), Some(100));
    assert!(matches!(
        owner_observation(RuleKind::OwnerFailure, healthy, baseline, 200).unwrap(),
        RuleObservation::Owner {
            new_successful_work: true,
            ..
        }
    ));
}
#[tokio::test]
async fn an_accepted_page_keeps_its_real_cursor_when_the_next_page_uses_up_the_tick() {
    let now = 10_000_000_000;
    let clock = Arc::new(ManualClock::new(now));
    let source = Arc::new(FakeSource::new(
        Arc::clone(&clock),
        (1..=800)
            .map(|id| fact(id, now - 10_000 + id, Some(500)))
            .collect(),
    ));
    source.page_ms.store(3_000, Ordering::SeqCst);
    let app = service(Arc::clone(&source), Arc::clone(&clock));
    let first = app.evaluate(&owners(now), &[]).await.unwrap();
    assert!(first.delayed);
    assert!(first.retained_consumed);
    let after = app
        .state
        .lock()
        .await
        .service
        .as_ref()
        .unwrap()
        .after
        .unwrap();
    assert_eq!(after.record_id, 500);
    clock.next_tick();
    source.page_ms.store(0, Ordering::SeqCst);
    let resumed = app.evaluate(&owners(clock.now_ms()), &[]).await.unwrap();
    assert!(
        !resumed.retained_consumed,
        "do not advance active pages while resuming the prior round"
    );
    let rule = resumed
        .rules
        .iter()
        .find(|rule| rule.config.key() == key(RuleKind::UpstreamAvailability))
        .unwrap();
    assert_eq!(
        rule.evidence.affected_count, 800,
        "the retained page is neither lost nor counted twice"
    );
    assert_eq!(rule.evaluation.verdict, RuleVerdict::Fault);
    assert_eq!(source.page_after.lock().unwrap()[2], Some(after));
}
#[tokio::test]
async fn building_sources_and_queued_stale_results_cannot_recover_events() {
    let now = 10_000_000_000;
    let clock = Arc::new(ManualClock::new(now));
    let source = Arc::new(FakeSource::new(
        Arc::clone(&clock),
        (1..=10).map(|id| fact(id, now - 1000 + id, None)).collect(),
    ));
    *source.terminal_observation.lock().unwrap() = ObservationState::Building;
    let app = service(Arc::clone(&source), Arc::clone(&clock));
    let building = app.evaluate(&owners(now), &[]).await.unwrap();
    assert_eq!(
        building
            .rules
            .iter()
            .find(|rule| rule.config.key() == key(RuleKind::UpstreamAvailability))
            .unwrap()
            .evaluation
            .observation,
        ObservationState::Building
    );
    let app = service(source, clock);
    {
        let mut state = app.state.lock().await;
        state.settings = Some(NotificationSettings::default().into());
        state.round_pending = true;
        let config = effective(
            state.settings.as_ref().unwrap(),
            key(RuleKind::UpstreamAvailability),
        )
        .unwrap();
        state.completed.push_back(EvaluatedRule {
            config,
            evaluation: RuleEvaluation {
                observation: ObservationState::Fresh,
                verdict: RuleVerdict::Healthy,
                trigger_hold_ms: 120_000,
                recovery_hold_ms: 120_000,
                permanent_gap: false,
            },
            evidence: EventEvidence {
                affected_count: 0,
                window_start_ms: now - 300_000,
                window_end_ms: now - 30_001,
                sample_requests: vec![],
            },
        });
    }
    let late = app.evaluate(&owners(now), &[]).await.unwrap();
    assert_eq!(
        late.rules
            .iter()
            .find(|rule| rule.config.key() == key(RuleKind::UpstreamAvailability))
            .unwrap()
            .evaluation
            .observation,
        ObservationState::Unavailable
    );
}
async fn real_database(name: &str) -> cyder_database::TestDatabase {
    let db = cyder_database::TestDatabase::new_sqlite_default(name).await;
    drop(cyder_database::startup::StartupDatabaseConnection::establish_with_id_generator_and_currency(db.database_url(),std::time::Duration::from_secs(5),db.runtime().id_generator(),cyder_domain::credit::AccountCurrency::Usd).unwrap());
    db
}
#[tokio::test]
async fn actual_abandoned_transaction_blocks_a_new_tick_until_backend_cleanup() {
    let db = real_database("operations-coordinator-owner.sqlite").await;
    let budget = OperationsReadBudget::default();
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let runtime = db.runtime();
    let current = budget.clone();
    let open = Arc::clone(&started);
    let close = Arc::clone(&release);
    let caller = tokio::spawn(async move {
        OperationsEvidenceRepository::read_ownership_probe(&runtime, current, open, close).await
    });
    tokio::time::timeout(std::time::Duration::from_secs(1), started.notified())
        .await
        .unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    budget.cancel();
    assert!(budget.has_active_reads());
    let now = 10_000_000_000;
    let clock = Arc::new(ManualClock::new(now));
    let source = Arc::new(FakeSource::new(Arc::clone(&clock), vec![]));
    let app = service(Arc::clone(&source), clock);
    app.state.lock().await.last_budget = Some(budget.clone());
    let blocked = app.evaluate(&owners(now), &[]).await.unwrap();
    assert!(blocked.delayed);
    assert!(!blocked.due);
    assert!(source.page_after.lock().unwrap().is_empty());
    release.notify_one();
    tokio::time::timeout(std::time::Duration::from_secs(1), async {
        while budget.has_active_reads() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(app.evaluate(&owners(now), &[]).await.unwrap().due);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn actual_app_composition_reads_current_sources_without_registering_a_new_owner() {
    use crate::service::app_state::create_test_app_state;
    let db = real_database("operations-coordinator-app.sqlite").await;
    // Current schema has no rebuild state; the empty raw source yields NoSamples.
    let app = create_test_app_state(db).await;
    let before = app.task_supervision_snapshot().tasks.len();
    let batch = app
        .operations_evaluation()
        .tick(&app, &[key(RuleKind::UpstreamAvailability)])
        .await
        .unwrap();
    assert!(batch.due);
    assert_eq!(batch.revision, Some(SettingsRevision::new(1).unwrap()));
    let rule = batch
        .rules
        .iter()
        .find(|rule| rule.config.key() == key(RuleKind::UpstreamAvailability))
        .unwrap();
    assert_eq!(rule.evaluation.observation, ObservationState::NoSamples);
    assert_eq!(app.task_supervision_snapshot().tasks.len(), before);
    assert_eq!(before, crate::service::lifecycle::TASK_COUNT);
    app.shutdown_persistence().await;
}
#[tokio::test]
async fn authentication_recovery_uses_the_first_real_success_and_five_minutes_of_current_evidence()
{
    let now = 10_000_000_000;
    let clock = Arc::new(ManualClock::new(now));
    let source = Arc::new(FakeSource::new(
        Arc::clone(&clock),
        (1..=3)
            .map(|id| fact(id, now - 1000 + id, Some(401)))
            .collect(),
    ));
    let app = service(Arc::clone(&source), Arc::clone(&clock));
    let credential = EventKey {
        rule: RuleKind::CredentialAuthentication,
        scope: EventScope::Credential { credential_id: 2 },
    };
    let failed = app.evaluate(&owners(now), &[]).await.unwrap();
    assert_eq!(
        failed
            .rules
            .iter()
            .find(|rule| rule.config.key() == credential)
            .unwrap()
            .evaluation
            .verdict,
        RuleVerdict::Fault
    );
    source.facts.lock().unwrap().push(fact(4, now + 1, None));
    clock.next_tick();
    app.evaluate(&owners(clock.now_ms()), &[credential])
        .await
        .unwrap();
    clock.wall.store(now + 300_000, Ordering::SeqCst);
    let too_soon = app
        .evaluate(&owners(clock.now_ms()), &[credential])
        .await
        .unwrap();
    assert_eq!(
        too_soon
            .rules
            .iter()
            .find(|rule| rule.config.key() == credential)
            .unwrap()
            .evaluation
            .verdict,
        RuleVerdict::Observe
    );
    source
        .facts
        .lock()
        .unwrap()
        .push(fact(5, now + 329_000, None));
    clock.wall.store(now + 330_000, Ordering::SeqCst);
    let recovered = app
        .evaluate(&owners(clock.now_ms()), &[credential])
        .await
        .unwrap();
    assert_eq!(
        recovered
            .rules
            .iter()
            .find(|rule| rule.config.key() == credential)
            .unwrap()
            .evaluation
            .verdict,
        RuleVerdict::Healthy
    );
    source
        .facts
        .lock()
        .unwrap()
        .push(fact(6, now + 359_000, Some(403)));
    clock.next_tick();
    let new_failure = app
        .evaluate(&owners(clock.now_ms()), &[credential])
        .await
        .unwrap();
    assert_ne!(
        new_failure
            .rules
            .iter()
            .find(|rule| rule.config.key() == credential)
            .unwrap()
            .evaluation
            .verdict,
        RuleVerdict::Healthy
    );
}
#[tokio::test]
async fn owner_recovery_keeps_new_work_credit_across_idle_healthy_ticks_but_not_restart() {
    let now = 10_000_000_000;
    let clock = Arc::new(ManualClock::new(now));
    let source = Arc::new(FakeSource::new(Arc::clone(&clock), vec![]));
    let app = service(source, Arc::clone(&clock));
    let owner = OperationsOwner::DatabaseRuntime;
    let key = EventKey {
        rule: RuleKind::OwnerFailure,
        scope: EventScope::Owner { owner },
    };
    let failed = super::super::OwnerRuleInput {
        observation: ObservationState::Fresh,
        failed: false,
        degraded: true,
        permanent_gap: false,
        last_success_at_ms: Some(now - 1),
        pending: 0,
        capacity: None,
        oldest_pending_ms: None,
    };
    app.evaluate(&OwnerInputs::fixture(now, vec![(owner, failed)]), &[key])
        .await
        .unwrap();
    clock.next_tick();
    let healthy = super::super::OwnerRuleInput {
        degraded: false,
        last_success_at_ms: Some(now + 1),
        ..failed
    };
    let first = app
        .evaluate(
            &OwnerInputs::fixture(clock.now_ms(), vec![(owner, healthy)]),
            &[key],
        )
        .await
        .unwrap();
    assert_eq!(
        first
            .rules
            .iter()
            .find(|rule| rule.config.key() == key)
            .unwrap()
            .evaluation
            .verdict,
        RuleVerdict::Healthy
    );
    clock.next_tick();
    let idle = app
        .evaluate(
            &OwnerInputs::fixture(clock.now_ms(), vec![(owner, healthy)]),
            &[key],
        )
        .await
        .unwrap();
    assert_eq!(
        idle.rules
            .iter()
            .find(|rule| rule.config.key() == key)
            .unwrap()
            .evaluation
            .verdict,
        RuleVerdict::Healthy
    );
    let source = Arc::new(FakeSource::new(Arc::clone(&clock), vec![]));
    let restarted = service(source, Arc::clone(&clock));
    let after_restart = restarted
        .evaluate(
            &OwnerInputs::fixture(clock.now_ms(), vec![(owner, healthy)]),
            &[key],
        )
        .await
        .unwrap();
    assert_eq!(
        after_restart
            .rules
            .iter()
            .find(|rule| rule.config.key() == key)
            .unwrap()
            .evaluation
            .verdict,
        RuleVerdict::Observe
    );
}
#[tokio::test(start_paused = true)]
async fn periodic_ticks_with_read_latency_jitter_preserve_activation_and_recovery_holds() {
    let now = 10_000_000_000;
    let clock = Arc::new(ManualClock::new(now));
    let source = Arc::new(FakeSource::new(Arc::clone(&clock), vec![]));
    let app = service(source, Arc::clone(&clock));
    let owner = OperationsOwner::DatabaseRuntime;
    let key = EventKey {
        rule: RuleKind::OwnerFailure,
        scope: EventScope::Owner { owner },
    };
    let mut tracker = RuleTracker::default();
    let mut active = false;
    let mut transitions = Vec::new();
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(
        EVALUATION_INTERVAL_MS as u64,
    ));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let started = tokio::time::Instant::now();
    for tick in 0..40 {
        interval.tick().await;
        // Vary the latency of the active-event read before evaluation begins.
        // A decreasing latency makes adjacent wall times less than 30s apart.
        tokio::time::sleep(std::time::Duration::from_millis(10 - tick % 10)).await;
        let current = now + started.elapsed().as_millis() as i64;
        clock.wall.store(current, Ordering::SeqCst);
        let recovering = tick >= 20;
        let input = super::super::OwnerRuleInput {
            observation: ObservationState::Fresh,
            failed: false,
            degraded: !recovering,
            permanent_gap: false,
            last_success_at_ms: Some(if recovering { now + 600_000 } else { now - 1 }),
            pending: 0,
            capacity: None,
            oldest_pending_ms: None,
        };
        let batch = app
            .evaluate(&OwnerInputs::fixture(current, vec![(owner, input)]), &[key])
            .await
            .unwrap();
        assert!(batch.due, "scheduled tick {tick} must evaluate");
        let evaluation = batch
            .rules
            .iter()
            .find(|rule| rule.config.key() == key)
            .unwrap()
            .evaluation;
        match tracker
            .advance(evaluation, active, batch.evaluated_at_ms)
            .unwrap()
        {
            RuleTransition::Activate => {
                active = true;
                transitions.push((tick, RuleTransition::Activate));
            }
            RuleTransition::Recover => {
                active = false;
                transitions.push((tick, RuleTransition::Recover));
            }
            RuleTransition::None => {}
        }
    }
    assert_eq!(
        transitions,
        [(5, RuleTransition::Activate), (30, RuleTransition::Recover)]
    );
    assert!(!active);
}
#[tokio::test]
async fn source_corruption_is_an_error_and_a_busy_owner_does_not_start_another_scan() {
    let now = 10_000_000_000;
    let clock = Arc::new(ManualClock::new(now));
    let source = Arc::new(FakeSource::new(Arc::clone(&clock), vec![]));
    let app = service(Arc::clone(&source), clock);
    let owned = app.state.lock().await;
    let busy = app.evaluate(&owners(now), &[]).await.unwrap();
    assert!(busy.delayed);
    assert!(!busy.due);
    assert!(source.page_after.lock().unwrap().is_empty());
    drop(owned);
    source.source_error.store(true, Ordering::SeqCst);
    assert!(matches!(
        app.evaluate(&owners(now), &[]).await,
        Err(EvaluationError::Source(PersistenceError::DatabaseFatal(_)))
    ));
}

#[test]
fn service_discovery_is_bounded_fair_and_keeps_active_and_configured_scopes() {
    let clock = ManualClock::new(600_000);
    let mut settings = NotificationSettings::default();
    let pinned = EventKey {
        rule: RuleKind::CredentialAuthentication,
        scope: EventScope::Credential {
            credential_id: 9999,
        },
    };
    let configured = EventKey {
        rule: RuleKind::CredentialAuthentication,
        scope: EventScope::Credential {
            credential_id: 9998,
        },
    };
    settings
        .rules
        .push(RuleConfig::default_for(configured.rule, configured.scope).unwrap());
    let settings: IndexedSettings = settings.into();
    let retained = HashSet::from([pinned]);
    let mut facts = (1..=751)
        .map(|id| {
            let mut value = fact(id, 599_000, Some(401));
            value.provider_id = None;
            value.credential_id = Some(id);
            value
        })
        .collect::<Vec<_>>();
    facts.reverse(); // selection and counts must not depend on encounter order.
    let coverage = OperationsTerminalCoverage {
        source_count: 751,
        max_record_id: 751,
        last_persisted_at_ms: 1,
    };
    let mut seen = HashSet::new();
    let mut after = None;
    let mut proofs = HashMap::new();
    for pass in 0..2 {
        let mut round = ServiceRound::new(&settings, &retained, after, 600_000).unwrap();
        for chunk in facts.chunks(SOURCE_PAGE_LIMIT) {
            round
                .accept(
                    OperationsTerminalPage {
                        facts: chunk.to_vec(),
                        next: chunk.last().map(|f| f.cursor),
                        observation: ObservationState::Fresh,
                        coverage,
                    },
                    &settings,
                    &OperationsReadBudget::default(),
                    &clock,
                    0,
                )
                .unwrap();
            assert!(round.scans.len() <= SOURCE_PAGE_LIMIT + 2);
        }
        assert!(round.scans.contains_key(&pinned));
        assert!(round.scans.contains_key(&configured));
        assert_eq!(round.discovered.len(), if pass == 0 { 500 } else { 251 });
        seen.extend(round.discovered.values().copied());
        after = if round.overflow {
            round
                .discovered
                .last_key_value()
                .map(|(position, _)| position.clone())
        } else {
            None
        };
        round.complete = true;
        round.results(600_000, &mut proofs, true).unwrap();
        assert!(proofs.len() <= SOURCE_PAGE_LIMIT + 2);
    }
    assert_eq!(seen.len(), 751);
    assert!(after.is_none(), "wrap after reaching the end of discovery");
    let mut coordinator = Coordinator::default();
    coordinator
        .configure(NotificationSettings::default(), &[pinned])
        .unwrap();
    coordinator
        .configure(NotificationSettings::default(), &[configured])
        .unwrap();
    assert_eq!(
        coordinator.retained,
        HashSet::from([configured]),
        "no historical accumulation"
    );
}

#[tokio::test]
async fn unchanged_settings_close_retired_keys_across_new_retained_pages_and_restart() {
    let now = 10_000_000_000;
    let clock = Arc::new(ManualClock::new(now));
    let source = Arc::new(FakeSource::new(Arc::clone(&clock), vec![]));
    let mut keys = vec![];
    for owner in [
        OperationsOwner::MetricsReconciliation,
        OperationsOwner::CostAnalysisReconciliation,
    ] {
        for rule in [RuleKind::OwnerFailure, RuleKind::PersistentBacklog] {
            keys.push(EventKey {
                rule,
                scope: EventScope::Owner { owner },
            });
        }
    }
    keys.push(EventKey {
        rule: RuleKind::CostCompleteness,
        scope: EventScope::CostGap {
            category: CostGapKind::PendingProjection,
        },
    });
    source.settings.lock().unwrap().rules = keys
        .iter()
        .map(|k| RuleConfig::default_for(k.rule, k.scope).unwrap())
        .collect();
    let app = service(Arc::clone(&source), Arc::clone(&clock));
    for page in keys.chunks(2) {
        let batch = app.evaluate(&owners(clock.now_ms()), page).await.unwrap();
        assert!(
            page.iter()
                .all(|key| batch.closed_by_configuration.contains(key))
        );
        assert!(batch.rules.iter().all(|r| !r.config.key().is_retired()));
        clock.next_tick();
    }
    let restarted = service(Arc::clone(&source), Arc::clone(&clock));
    let batch = restarted
        .evaluate(&owners(clock.now_ms()), &keys[4..])
        .await
        .unwrap();
    assert!(batch.closed_by_configuration.contains(&keys[4]));
    assert!(
        source
            .settings
            .lock()
            .unwrap()
            .rules
            .iter()
            .all(|r| r.enabled)
    );
}
