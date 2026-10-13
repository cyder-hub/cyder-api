//! Single-owner scan composition. Registration and supervised execution belong
//! to the lifecycle task; this service never starts a detached worker.
use super::{
    CostRuleScan, EvaluatedRule, FactQualityJob, OwnerInputs, ServiceRuleScan,
    capture_owner_inputs, owner_observation,
};
use crate::service::app_state::AppState;
use cyder_database::{error::PersistenceError, operations::*, runtime::DatabaseRuntime};
use cyder_domain::{operations::*, request_evidence::RequestRecordId};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::Arc,
    time::Instant,
};
use tokio::sync::Mutex;

#[derive(Debug, thiserror::Error)]
pub(crate) enum EvaluationError {
    #[error("operations evaluation source unavailable")]
    Source(#[from] PersistenceError),
    #[error("operations evaluation input invalid")]
    Domain(#[from] OperationsError),
    #[error("operations evaluation tick budget exhausted")]
    Budget,
}
pub(crate) struct EvaluationBatch {
    pub revision: Option<SettingsRevision>,
    pub rules: Vec<EvaluatedRule>,
    pub closed_by_configuration: Vec<EventKey>,
    pub reset_holds: bool,
    pub delayed: bool,
    pub due: bool,
    /// The active event page was pinned into a newly started scan round.
    pub retained_consumed: bool,
    pub started_at_ms: i64,
    pub evaluated_at_ms: i64,
    /// The consumer shares the remaining tick budget for persistence/cleanup.
    pub budget: OperationsReadBudget,
}
impl EvaluationBatch {
    fn empty(now_ms: i64, budget: OperationsReadBudget) -> Self {
        Self {
            revision: None,
            rules: vec![],
            closed_by_configuration: vec![],
            reset_holds: false,
            delayed: false,
            due: false,
            retained_consumed: false,
            started_at_ms: now_ms,
            evaluated_at_ms: now_ms,
            budget,
        }
    }
}
trait EvaluationClock: Send + Sync {
    fn now_ms(&self) -> i64;
    fn elapsed_ms(&self) -> u64;
}
struct ProcessClock(Instant);
impl EvaluationClock for ProcessClock {
    fn now_ms(&self) -> i64 {
        chrono::Utc::now().timestamp_millis()
    }
    fn elapsed_ms(&self) -> u64 {
        u64::try_from(self.0.elapsed().as_millis()).unwrap_or(u64::MAX)
    }
}
fn exhausted(budget: &OperationsReadBudget, clock: &dyn EvaluationClock, began: u64) -> bool {
    budget.expired() || clock.elapsed_ms().saturating_sub(began) >= EVALUATION_BUDGET_MS as u64
}
#[async_trait::async_trait]
trait EvaluationSource: Send + Sync {
    async fn settings(
        &self,
        budget: OperationsReadBudget,
    ) -> Result<NotificationSettings, PersistenceError>;
    async fn terminals(
        &self,
        query: OperationsTerminalQuery,
        budget: OperationsReadBudget,
    ) -> Result<OperationsTerminalPage, PersistenceError>;
    async fn cost_page(
        &self,
        query: OperationsCostQuery,
        budget: OperationsReadBudget,
    ) -> Result<OperationsCostPage, PersistenceError>;
    async fn cost_snapshot(
        &self,
        category: CostGapKind,
        now_ms: i64,
        budget: OperationsReadBudget,
    ) -> Result<OperationsCostSnapshot, PersistenceError>;
    async fn quality(
        &self,
        job: &mut FactQualityJob,
        budget: OperationsReadBudget,
    ) -> Result<bool, ()>;
}
struct DatabaseSource(Arc<DatabaseRuntime>);
#[async_trait::async_trait]
impl EvaluationSource for DatabaseSource {
    async fn settings(
        &self,
        budget: OperationsReadBudget,
    ) -> Result<NotificationSettings, PersistenceError> {
        OperationsEvidenceRepository::settings_with_budget(&self.0, budget).await
    }
    async fn terminals(
        &self,
        query: OperationsTerminalQuery,
        budget: OperationsReadBudget,
    ) -> Result<OperationsTerminalPage, PersistenceError> {
        OperationsEvidenceRepository::terminals_with_budget(&self.0, query, budget).await
    }
    async fn cost_page(
        &self,
        query: OperationsCostQuery,
        budget: OperationsReadBudget,
    ) -> Result<OperationsCostPage, PersistenceError> {
        OperationsEvidenceRepository::unresolved_cost_with_budget(&self.0, query, budget).await
    }
    async fn cost_snapshot(
        &self,
        category: CostGapKind,
        now_ms: i64,
        budget: OperationsReadBudget,
    ) -> Result<OperationsCostSnapshot, PersistenceError> {
        OperationsEvidenceRepository::cost_snapshot_with_budget(&self.0, category, now_ms, budget)
            .await
    }
    async fn quality(
        &self,
        job: &mut FactQualityJob,
        budget: OperationsReadBudget,
    ) -> Result<bool, ()> {
        job.advance(&self.0, budget).await.map_err(|_| ())
    }
}
#[derive(Default)]
struct AuthenticationProof {
    failure: Option<(i64, i64)>,
    success: Option<(i64, i64)>,
}
impl AuthenticationProof {
    fn anchor(&mut self, scan: &ServiceRuleScan) -> Option<i64> {
        if let Some(failure) = scan.last_failure_position {
            if self.failure.is_none_or(|old| failure > old) {
                self.failure = Some(failure);
                self.success = None;
            }
        }
        if let Some(success) = scan.first_success_position {
            if self.failure.is_none_or(|failure| success.0 > failure.0)
                && self.success.is_none_or(|old| success < old)
            {
                self.success = Some(success);
            }
        }
        self.success.map(|position| position.0)
    }
}
#[derive(Default)]
struct OwnerProof {
    baseline: Option<i64>,
    initialized: bool,
}
impl OwnerProof {
    fn observe(&mut self, input: super::OwnerRuleInput) -> Option<i64> {
        if !self.initialized
            || input.observation != ObservationState::Fresh
            || input.failed
            || input.degraded
            || input.permanent_gap
        {
            self.baseline = input.last_success_at_ms;
            self.initialized = true;
        }
        self.baseline
    }
}
struct IndexedSettings {
    value: NotificationSettings,
    rules_by_key: HashMap<EventKey, RuleConfig>,
}
impl std::ops::Deref for IndexedSettings {
    type Target = NotificationSettings;
    fn deref(&self) -> &Self::Target {
        &self.value
    }
}
impl From<NotificationSettings> for IndexedSettings {
    fn from(value: NotificationSettings) -> Self {
        let rules_by_key = value
            .rules
            .iter()
            .map(|rule| (rule.key(), rule.clone()))
            .collect();
        Self {
            value,
            rules_by_key,
        }
    }
}
struct ServiceRound {
    start_ms: i64,
    end_ms: i64,
    after: Option<OperationsTerminalCursor>,
    coverage: Option<OperationsTerminalCoverage>,
    scans: HashMap<EventKey, ServiceRuleScan>,
    discovered: BTreeMap<String, EventKey>,
    discovery_after: Option<String>,
    overflow: bool,
    complete: bool,
    observation: ObservationState,
}
impl ServiceRound {
    fn new(
        settings: &IndexedSettings,
        retained: &HashSet<EventKey>,
        discovery_after: Option<String>,
        end_ms: i64,
    ) -> Result<Self, OperationsError> {
        let mut scans = HashMap::new();
        let mut window = 300_000;
        for key in retained
            .iter()
            .copied()
            .chain(settings.rules.iter().map(RuleConfig::key))
        {
            if !matches!(
                key.rule,
                RuleKind::UpstreamAvailability
                    | RuleKind::UpstreamRateLimit
                    | RuleKind::CredentialAuthentication
            ) {
                continue;
            }
            let config = effective(settings, key)?;
            if !config.enabled {
                continue;
            }
            let scan = ServiceRuleScan::new(config, end_ms)?;
            window = window.max(end_ms - scan.start_ms);
            scans.insert(key, scan);
        }
        Ok(Self {
            discovered: BTreeMap::new(),
            discovery_after,
            overflow: false,
            start_ms: end_ms.saturating_sub(window).max(0),
            end_ms,
            after: None,
            coverage: None,
            scans,
            complete: false,
            observation: ObservationState::Fresh,
        })
    }
    fn query(&self, verify: bool) -> OperationsTerminalQuery {
        OperationsTerminalQuery {
            start_ms: self.start_ms,
            end_ms: self.end_ms,
            after: if verify { None } else { self.after },
            limit: if verify { 1 } else { SOURCE_PAGE_LIMIT },
        }
    }
    fn accept(
        &mut self,
        page: OperationsTerminalPage,
        settings: &IndexedSettings,
        budget: &OperationsReadBudget,
        clock: &dyn EvaluationClock,
        began: u64,
    ) -> Result<(), OperationsError> {
        if page.facts.len() > SOURCE_PAGE_LIMIT
            || self.coverage.is_some_and(|old| old != page.coverage)
        {
            return Err(OperationsError::InvalidParameters);
        }
        self.coverage = Some(page.coverage);
        if page.observation != ObservationState::Fresh {
            self.observation = page.observation;
        }
        for fact in &page.facts {
            if exhausted(budget, clock, began) {
                self.complete = false;
                return Ok(());
            }
            self.after = Some(fact.cursor);
            if !fact.dispatched {
                continue;
            }
            let mut keys = Vec::with_capacity(3);
            if let (Some(provider_id), Some(channel_api), Some(response_mode)) =
                (fact.provider_id, fact.channel_api, fact.response_mode)
            {
                let scope = EventScope::Service {
                    provider_id,
                    channel_api,
                    operation: fact.operation,
                    response_mode,
                };
                keys.extend(
                    [RuleKind::UpstreamAvailability, RuleKind::UpstreamRateLimit]
                        .into_iter()
                        .map(|rule| EventKey { rule, scope }),
                );
            }
            if let Some(credential_id) = fact.credential_id {
                keys.push(EventKey {
                    rule: RuleKind::CredentialAuthentication,
                    scope: EventScope::Credential { credential_id },
                });
            }
            for key in keys {
                if !self.scans.contains_key(&key) {
                    let config = effective(settings, key)?;
                    if !config.enabled {
                        continue;
                    }
                    let position =
                        serde_json::to_string(&key).map_err(|_| OperationsError::InvalidScope)?;
                    if self
                        .discovery_after
                        .as_ref()
                        .is_some_and(|after| &position <= after)
                    {
                        continue;
                    }
                    if self.discovered.len() == SOURCE_PAGE_LIMIT {
                        self.overflow = true;
                        if self
                            .discovered
                            .last_key_value()
                            .is_some_and(|(last, _)| &position >= last)
                        {
                            continue;
                        }
                        let (_, evicted) = self.discovered.pop_last().unwrap();
                        self.scans.remove(&evicted);
                    }
                    self.discovered.insert(position, key);
                    self.scans
                        .insert(key, ServiceRuleScan::new(config, self.end_ms)?);
                }
                if let Some(scan) = self.scans.get_mut(&key) {
                    if fact.completed_at_ms >= scan.start_ms && fact.completed_at_ms < scan.end_ms {
                        scan.consume(&OperationsTerminalPage {
                            facts: vec![fact.clone()],
                            next: Some(fact.cursor),
                            observation: self.observation,
                            coverage: page.coverage,
                        })?;
                    }
                }
            }
        }
        self.after = page.next;
        self.complete = page.next.is_none();
        Ok(())
    }
    fn results(
        mut self,
        now_ms: i64,
        proofs: &mut HashMap<EventKey, AuthenticationProof>,
        verified: bool,
    ) -> Result<Vec<EvaluatedRule>, OperationsError> {
        // Only this bounded round can contribute fresh authentication evidence.
        // Evicted scopes restart conservatively when rediscovered.
        proofs.retain(|key, _| self.scans.contains_key(key));
        let mut values = Vec::with_capacity(self.scans.len());
        for (key, mut scan) in self.scans.drain() {
            scan.complete = self.complete && verified;
            scan.observation = self.observation;
            let anchor = if key.rule == RuleKind::CredentialAuthentication
                && verified
                && self.observation == ObservationState::Fresh
                && now_ms - self.end_ms <= EVALUATION_INTERVAL_MS
            {
                proofs.entry(key).or_default().anchor(&scan)
            } else {
                proofs.remove(&key);
                None
            };
            let mut result = scan.finish(now_ms, anchor)?;
            if !verified {
                result.evaluation =
                    RuleEvaluation::unknown(if self.observation == ObservationState::Fresh {
                        ObservationState::Unavailable
                    } else {
                        self.observation
                    });
            }
            values.push(result);
        }
        Ok(values)
    }
}
struct CostJob {
    scan: CostRuleScan,
    after: i64,
    complete: bool,
}
struct QualityJob {
    config: RuleConfig,
    job: FactQualityJob,
}
#[derive(Default)]
struct Coordinator {
    settings: Option<IndexedSettings>,
    retained: HashSet<EventKey>,
    discovery_after: Option<String>,
    discovery_delayed: bool,
    service: Option<ServiceRound>,
    cost: VecDeque<CostJob>,
    quality: VecDeque<QualityJob>,
    completed: VecDeque<EvaluatedRule>,
    closed: VecDeque<EventKey>,
    authentication: HashMap<EventKey, AuthenticationProof>,
    owners: HashMap<OperationsOwner, OwnerProof>,
    last_budget: Option<OperationsReadBudget>,
    next_lane: usize,
    round_pending: bool,
}
fn effective(settings: &IndexedSettings, key: EventKey) -> Result<RuleConfig, OperationsError> {
    let mut config = settings
        .rules_by_key
        .get(&key)
        .cloned()
        .map(Ok)
        .unwrap_or_else(|| RuleConfig::default_for(key.rule, key.scope))?;
    if key.is_retired() {
        config.enabled = false;
    }
    Ok(config)
}

const OWNERS: [OperationsOwner; 13] = [
    OperationsOwner::RequestEvidencePersistence,
    OperationsOwner::RequestEvidencePostCommit,
    OperationsOwner::RequestArtifactWriter,
    OperationsOwner::RequestArtifactReconciler,
    OperationsOwner::CatalogMemoryCacheCleanup,
    OperationsOwner::FxRateRefresh,
    OperationsOwner::CreditReplenishment,
    OperationsOwner::CreditRuntimeReconciliation,
    OperationsOwner::ManagerSessionCleanup,
    OperationsOwner::OpsEventEvaluation,
    OperationsOwner::OpsNotificationDelivery,
    OperationsOwner::DatabaseRuntime,
    OperationsOwner::ArtifactStorage,
];
const COSTS: [CostGapKind; 4] = [
    CostGapKind::MissingPrice,
    CostGapKind::UnknownUsage,
    CostGapKind::MissingFx,
    CostGapKind::PendingSettlement,
];
impl Coordinator {
    fn configure(
        &mut self,
        settings: NotificationSettings,
        retained: &[EventKey],
    ) -> Result<bool, OperationsError> {
        settings.validate()?;
        if retained.len() > SOURCE_PAGE_LIMIT {
            return Err(OperationsError::InvalidParameters);
        }
        self.retained.clear();
        for key in retained {
            key.validate()?;
            self.retained.insert(*key);
        }
        let changed = self
            .settings
            .as_ref()
            .is_none_or(|old| old.value != settings);
        let settings = IndexedSettings::from(settings);
        if changed {
            let mut candidates = self.retained.clone();
            candidates.extend(settings.rules_by_key.keys().copied());
            if let Some(old) = &self.settings {
                candidates.extend(old.rules_by_key.keys().copied());
            }
            self.service = None;
            self.cost.clear();
            self.quality.clear();
            self.completed.clear();
            self.closed.clear();
            self.authentication.clear();
            self.owners.clear();
            self.round_pending = false;
            self.discovery_after = None;
            self.discovery_delayed = false;
            for key in candidates {
                if !effective(&settings, key)?.enabled {
                    self.closed.push_back(key);
                }
            }
        }
        for key in retained {
            if !effective(&settings, *key)?.enabled && !self.closed.contains(key) {
                self.closed.push_back(*key);
            }
        }
        self.settings = Some(settings);
        Ok(changed)
    }
    fn start_round(&mut self, now_ms: i64) -> Result<(), OperationsError> {
        let settings = self.settings.as_ref().unwrap();
        self.service = Some(ServiceRound::new(
            settings,
            &self.retained,
            self.discovery_after.clone(),
            now_ms,
        )?);
        for category in COSTS {
            let config = effective(
                settings,
                EventKey {
                    rule: RuleKind::CostCompleteness,
                    scope: EventScope::CostGap { category },
                },
            )?;
            if config.enabled {
                self.cost.push_back(CostJob {
                    scan: CostRuleScan::new(config, now_ms)?,
                    after: 0,
                    complete: false,
                });
            }
        }
        for config in &settings.rules {
            if config.enabled && config.kind == RuleKind::SlowResponse {
                self.quality.push_back(QualityJob {
                    config: config.clone(),
                    job: FactQualityJob::new(config.clone(), now_ms)?,
                });
            }
        }
        self.round_pending = true;
        Ok(())
    }
    fn owner_rules(
        &mut self,
        inputs: &OwnerInputs,
        now_ms: i64,
    ) -> Result<Vec<EvaluatedRule>, OperationsError> {
        let mut results = Vec::new();
        let settings = self.settings.as_ref().unwrap();
        for owner in OWNERS {
            let input = inputs.get(owner);
            let baseline = self.owners.entry(owner).or_default().observe(input);
            for kind in [RuleKind::OwnerFailure, RuleKind::PersistentBacklog] {
                let config = effective(
                    settings,
                    EventKey {
                        rule: kind,
                        scope: EventScope::Owner { owner },
                    },
                )?;
                if !config.enabled {
                    continue;
                }
                let observation = if now_ms < inputs.observed_at_ms
                    || now_ms - inputs.observed_at_ms > EVALUATION_INTERVAL_MS
                {
                    RuleObservation::Unknown(ObservationState::Unavailable)
                } else {
                    owner_observation(kind, input, baseline, now_ms)?
                };
                results.push(EvaluatedRule {
                    evaluation: config.evaluate(observation, now_ms)?,
                    config,
                    evidence: EventEvidence {
                        affected_count: input.pending,
                        window_start_ms: inputs.observed_at_ms.min(now_ms).max(0),
                        window_end_ms: now_ms,
                        sample_requests: vec![],
                    },
                });
            }
        }
        Ok(results)
    }
    async fn advance(
        &mut self,
        source: &dyn EvaluationSource,
        budget: OperationsReadBudget,
        now_ms: i64,
        clock: &dyn EvaluationClock,
        began: u64,
    ) -> Result<bool, EvaluationError> {
        let lane = self.next_lane;
        self.next_lane = (self.next_lane + 1) % 3;
        match lane {
            0 if self.service.is_some() => {
                let round = self.service.as_ref().unwrap();
                if round.start_ms == round.end_ms {
                    let mut round = self.service.take().unwrap();
                    round.complete = true;
                    self.completed
                        .extend(round.results(now_ms, &mut self.authentication, true)?);
                    return Ok(true);
                }
                let verify = round.complete;
                let page = source
                    .terminals(round.query(verify), budget.clone())
                    .await?;
                if exhausted(&budget, clock, began) {
                    budget.cancel();
                    return Err(EvaluationError::Budget);
                }
                let now_ms = clock.now_ms();
                if verify {
                    let mut round = self.service.take().unwrap();
                    let valid = round.coverage == Some(page.coverage);
                    if !valid {
                        round.observation = ObservationState::Unavailable;
                    } else if page.observation != ObservationState::Fresh {
                        round.observation = page.observation;
                    }
                    if valid && round.observation == ObservationState::Fresh {
                        self.discovery_delayed = round.overflow;
                        self.discovery_after = if round.overflow {
                            round
                                .discovered
                                .last_key_value()
                                .map(|(position, _)| position.clone())
                        } else {
                            None
                        };
                    }
                    self.completed.extend(round.results(
                        now_ms,
                        &mut self.authentication,
                        valid,
                    )?);
                } else if self
                    .service
                    .as_mut()
                    .unwrap()
                    .accept(page, self.settings.as_ref().unwrap(), &budget, clock, began)
                    .is_err()
                {
                    let mut round = self.service.take().unwrap();
                    round.observation = ObservationState::Unavailable;
                    self.completed.extend(round.results(
                        now_ms,
                        &mut self.authentication,
                        false,
                    )?);
                }
                Ok(true)
            }
            1 if !self.cost.is_empty() => {
                let job = self.cost.front_mut().unwrap();
                let EventScope::CostGap { category } = job.scan.config.scope else {
                    return Err(OperationsError::InvalidScope.into());
                };
                if job.complete {
                    let current = source
                        .cost_snapshot(category, now_ms, budget.clone())
                        .await?;
                    if exhausted(&budget, clock, began) {
                        budget.cancel();
                        return Err(EvaluationError::Budget);
                    }
                    let now_ms = clock.now_ms();
                    let job = self.cost.pop_front().unwrap();
                    let evidence = EventEvidence {
                        affected_count: current.count,
                        window_start_ms: current.oldest_ms.unwrap_or(now_ms),
                        window_end_ms: now_ms,
                        sample_requests: current
                            .samples
                            .into_iter()
                            .map(|fact| {
                                RequestRecordId::parse(fact.request_id)
                                    .map_err(|_| OperationsError::InvalidIdentity)
                            })
                            .collect::<Result<_, _>>()?,
                    };
                    let evaluation = job.scan.config.evaluate(
                        RuleObservation::Cost {
                            unresolved_requests: current.count,
                            oldest_unresolved_ms: current.oldest_ms,
                            current_scan_complete: true,
                        },
                        now_ms,
                    )?;
                    self.completed.push_back(EvaluatedRule {
                        config: job.scan.config,
                        evaluation,
                        evidence,
                    });
                } else {
                    let page = source
                        .cost_page(
                            OperationsCostQuery {
                                category,
                                after_id: job.after,
                                now_ms: job.scan.started_at_ms,
                                limit: SOURCE_PAGE_LIMIT,
                            },
                            budget.clone(),
                        )
                        .await?;
                    if exhausted(&budget, clock, began) {
                        budget.cancel();
                        return Err(EvaluationError::Budget);
                    }
                    job.scan.consume(&page)?;
                    job.complete = page.next.is_none();
                    if let Some(next) = page.next {
                        job.after = next;
                    }
                    let job = self.cost.pop_front().unwrap();
                    self.cost.push_back(job);
                }
                Ok(true)
            }
            2 if !self.quality.is_empty() => {
                let job = self.quality.front_mut().unwrap();
                let result = source.quality(&mut job.job, budget.clone()).await;
                if exhausted(&budget, clock, began) {
                    budget.cancel();
                    return Err(EvaluationError::Budget);
                }
                match result {
                    Ok(true) => {
                        let job = self.quality.pop_front().unwrap();
                        self.completed.push_back(job.job.finish(clock.now_ms())?);
                    }
                    Ok(false) => {}
                    Err(()) => {
                        let job = self.quality.pop_front().unwrap();
                        self.completed.push_back(EvaluatedRule {
                            config: job.config,
                            evaluation: RuleEvaluation::unknown(ObservationState::Unavailable),
                            evidence: EventEvidence {
                                affected_count: 0,
                                window_start_ms: now_ms,
                                window_end_ms: now_ms,
                                sample_requests: vec![],
                            },
                        });
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }
}
pub(crate) struct OperationsEvaluationService {
    source: Arc<dyn EvaluationSource>,
    clock: Arc<dyn EvaluationClock>,
    state: Mutex<Coordinator>,
}
impl OperationsEvaluationService {
    pub(crate) fn new(database: Arc<DatabaseRuntime>) -> Self {
        Self {
            source: Arc::new(DatabaseSource(database)),
            clock: Arc::new(ProcessClock(Instant::now())),
            state: Mutex::new(Coordinator::default()),
        }
    }
    pub(crate) async fn tick(
        &self,
        app: &AppState,
        retained: &[EventKey],
    ) -> Result<EvaluationBatch, EvaluationError> {
        self.tick_with_budget(app, retained, OperationsReadBudget::default())
            .await
    }
    pub(crate) async fn tick_with_budget(
        &self,
        app: &AppState,
        retained: &[EventKey],
        budget: OperationsReadBudget,
    ) -> Result<EvaluationBatch, EvaluationError> {
        use crate::service::performance_log::{EventKind, Operation, Outcome, trace::TraceSpan};
        let mut trace = TraceSpan::new(
            app.performance_log(),
            app.database(),
            Operation::OperationsEvaluation,
            EventKind::Background,
            None,
        );
        let result = trace
            .run(self.evaluate_with_budget(&capture_owner_inputs(app), retained, budget.clone()))
            .await;
        trace.finish(match &result {
            Ok(batch) if batch.delayed && budget.expired() => Outcome::Timeout,
            Ok(batch) if batch.delayed => Outcome::Busy,
            Ok(_) => Outcome::Success,
            Err(_) => Outcome::Failure,
        });
        result
    }
    async fn evaluate(
        &self,
        owners: &OwnerInputs,
        retained: &[EventKey],
    ) -> Result<EvaluationBatch, EvaluationError> {
        self.evaluate_with_budget(owners, retained, OperationsReadBudget::default())
            .await
    }
    async fn evaluate_with_budget(
        &self,
        owners: &OwnerInputs,
        retained: &[EventKey],
        budget: OperationsReadBudget,
    ) -> Result<EvaluationBatch, EvaluationError> {
        let now_ms = self.clock.now_ms();
        let mut batch = EvaluationBatch::empty(now_ms, budget.clone());
        let Ok(mut state) = self.state.try_lock() else {
            batch.delayed = true;
            return Ok(batch);
        };
        if state
            .last_budget
            .as_ref()
            .is_some_and(OperationsReadBudget::has_active_reads)
        {
            batch.delayed = true;
            return Ok(batch);
        }
        // The supervised owner's Tokio interval schedules every tick. A second
        // wall-time gate here would skip ticks when wakeup/read latency falls.
        // The lock and backend budget retain ownership across overruns.
        state.last_budget = Some(budget.clone());
        batch.due = true;
        let began = self.clock.elapsed_ms();
        let settings = self.source.settings(budget.clone()).await?;
        if budget.expired()
            || self.clock.elapsed_ms().saturating_sub(began) >= EVALUATION_BUDGET_MS as u64
        {
            budget.cancel();
            batch.delayed = true;
            return Ok(batch);
        }
        batch.revision = Some(settings.revision);
        batch.reset_holds = state.configure(settings, retained)?;
        batch.rules = state.owner_rules(owners, now_ms)?;
        if !state.round_pending {
            state.start_round(now_ms)?;
            batch.retained_consumed = true;
        }
        let mut idle = 0;
        while batch.rules.len() < SOURCE_PAGE_LIMIT
            && !budget.expired()
            && self.clock.elapsed_ms().saturating_sub(began) < EVALUATION_BUDGET_MS as u64
        {
            let current = self.clock.now_ms();
            match state
                .advance(&*self.source, budget.clone(), current, &*self.clock, began)
                .await
            {
                Ok(true) => idle = 0,
                Ok(false) => idle += 1,
                Err(error)
                    if matches!(
                        error,
                        EvaluationError::Budget
                            | EvaluationError::Source(
                                PersistenceError::OperationDeadlineExceeded { .. }
                            )
                    ) || budget.deadline_reached()
                        || self.clock.elapsed_ms().saturating_sub(began)
                            >= EVALUATION_BUDGET_MS as u64 =>
                {
                    budget.cancel();
                    break;
                }
                Err(error) => return Err(error),
            }
            while batch.rules.len() < SOURCE_PAGE_LIMIT {
                let Some(mut value) = state.completed.pop_front() else {
                    break;
                };
                if self.clock.now_ms() - value.evidence.window_end_ms > EVALUATION_INTERVAL_MS {
                    value.evaluation = RuleEvaluation::unknown(ObservationState::Unavailable);
                }
                batch.rules.push(value);
            }
            if idle >= 3 {
                break;
            }
        }
        batch.closed_by_configuration = (0..SOURCE_PAGE_LIMIT)
            .filter_map(|_| state.closed.pop_front())
            .collect();
        state.round_pending = state.service.is_some()
            || !state.cost.is_empty()
            || !state.quality.is_empty()
            || !state.completed.is_empty();
        batch.delayed = state.round_pending || state.discovery_delayed || !state.closed.is_empty();
        batch.evaluated_at_ms = self.clock.now_ms();
        if let Some(round) = &state.service {
            for scan in round.scans.values() {
                if batch.rules.len() == SOURCE_PAGE_LIMIT {
                    break;
                }
                batch.rules.push(scan.finish(batch.evaluated_at_ms, None)?);
            }
        }
        for job in &state.cost {
            if batch.rules.len() == SOURCE_PAGE_LIMIT {
                break;
            }
            let mut value = job.scan.finish(batch.evaluated_at_ms, false)?;
            value.evaluation = RuleEvaluation::unknown(ObservationState::Unavailable);
            batch.rules.push(value);
        }
        for job in &state.quality {
            if batch.rules.len() == SOURCE_PAGE_LIMIT {
                break;
            }
            batch.rules.push(job.job.finish(batch.evaluated_at_ms)?);
        }
        if self.clock.elapsed_ms().saturating_sub(began) >= EVALUATION_BUDGET_MS as u64 {
            budget.cancel();
            batch.delayed = true;
        }
        Ok(batch)
    }
}

#[cfg(test)]
mod tests;
