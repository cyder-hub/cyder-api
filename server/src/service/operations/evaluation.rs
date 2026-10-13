//! Fixed rule inputs built from bounded, safe evidence pages. Unknown coverage
//! never earns hold time or proves recovery. Runtime ownership is wired later.
use cyder_database::operations::{
    OperationsCostPage, OperationsTerminalFact, OperationsTerminalPage,
};
use cyder_domain::{
    enums::RequestRecordStatus,
    operations::*,
    request_evidence::RequestRecordId,
    statistics::quality::{QualityFailureCategory, QualityHistogram, QualityPercentile},
};

mod coordinator;
mod owners;
mod quality;
pub(crate) use coordinator::{EvaluationBatch, EvaluationError, OperationsEvaluationService};
pub(crate) use owners::{OwnerInputs, capture_owner_inputs};
pub(crate) use quality::FactQualityJob;

#[derive(Clone, Debug)]
pub(crate) struct EvaluatedRule {
    pub config: RuleConfig,
    pub evaluation: RuleEvaluation,
    pub evidence: EventEvidence,
}

/// One configured/discovered real scope, one exact half-open terminal window.
/// Only counters, a fixed sparse histogram and at most three IDs are retained.
pub(crate) struct ServiceRuleScan {
    config: RuleConfig,
    start_ms: i64,
    end_ms: i64,
    observation: ObservationState,
    complete: bool,
    samples: u64,
    failures: u64,
    last_failure_ms: Option<i64>,
    first_success_ms: Option<i64>,
    last_failure_position: Option<(i64, i64)>,
    first_success_position: Option<(i64, i64)>,
    histogram: QualityHistogram,
    sample_requests: Vec<RequestRecordId>,
}
impl ServiceRuleScan {
    pub(crate) fn new(config: RuleConfig, end_ms: i64) -> Result<Self, OperationsError> {
        config.validate()?;
        let window = match config.parameters {
            RuleParameters::Rate { window_ms, .. }
            | RuleParameters::Authentication { window_ms, .. }
            | RuleParameters::Latency { window_ms, .. } => window_ms,
            _ => return Err(OperationsError::InvalidScope),
        };
        if end_ms < 0 {
            return Err(OperationsError::InvalidTime);
        }
        Ok(Self {
            config,
            start_ms: end_ms.saturating_sub(window).max(0),
            end_ms,
            observation: ObservationState::Fresh,
            complete: false,
            samples: 0,
            failures: 0,
            last_failure_ms: None,
            first_success_ms: None,
            last_failure_position: None,
            first_success_position: None,
            histogram: QualityHistogram::default(),
            sample_requests: Vec::new(),
        })
    }
    fn matches(&self, fact: &OperationsTerminalFact) -> bool {
        match self.config.scope {
            EventScope::Service {
                provider_id,
                channel_api,
                operation,
                response_mode,
            } => {
                fact.provider_id == Some(provider_id)
                    && fact.channel_api == Some(channel_api)
                    && fact.operation == operation
                    && fact.response_mode == Some(response_mode)
            }
            EventScope::Credential { credential_id } => fact.credential_id == Some(credential_id),
            _ => false,
        }
    }
    pub(crate) fn consume(&mut self, page: &OperationsTerminalPage) -> Result<(), OperationsError> {
        if self.complete || page.facts.len() > SOURCE_PAGE_LIMIT {
            return Err(OperationsError::InvalidParameters);
        }
        if page.observation != ObservationState::Fresh {
            self.observation = page.observation;
        }
        for fact in &page.facts {
            let time = if self.config.kind == RuleKind::SlowResponse {
                fact.received_at_ms
            } else {
                fact.completed_at_ms
            };
            if time < self.start_ms || time >= self.end_ms {
                return Err(OperationsError::InvalidTime);
            }
            if !fact.dispatched || !self.matches(fact) {
                continue;
            }
            self.samples = self
                .samples
                .checked_add(1)
                .ok_or(OperationsError::Overflow)?;
            let failed = match self.config.kind {
                RuleKind::UpstreamAvailability => fact
                    .failure
                    .is_some_and(|v| v.upstream_availability_failure),
                RuleKind::UpstreamRateLimit => fact.failure.is_some_and(|v| v.upstream_429_proven),
                RuleKind::CredentialAuthentication => {
                    matches!(fact.upstream_http_status, Some(401 | 403))
                        && fact.failure.is_some_and(|v| {
                            v.category == QualityFailureCategory::UpstreamAuthentication
                        })
                }
                RuleKind::SlowResponse => false,
                _ => return Err(OperationsError::InvalidScope),
            };
            if failed {
                self.failures = self
                    .failures
                    .checked_add(1)
                    .ok_or(OperationsError::Overflow)?;
                self.last_failure_ms = Some(
                    self.last_failure_ms
                        .map_or(time, |previous| previous.max(time)),
                );
                self.first_success_ms = None;
                self.last_failure_position = Some((time, fact.cursor.record_id));
                self.first_success_position = None;
                if self.sample_requests.len() < MAX_SAMPLE_REQUESTS {
                    let id = fact.request_id.clone();
                    if !self.sample_requests.contains(&id) {
                        self.sample_requests.push(id);
                    }
                }
            } else if fact.status == RequestRecordStatus::Success {
                if self.last_failure_ms.is_none_or(|failure| time > failure) {
                    self.first_success_ms.get_or_insert(time);
                    self.first_success_position
                        .get_or_insert((time, fact.cursor.record_id));
                }
                self.histogram
                    .add(fact.total_duration_ms)
                    .map_err(|_| OperationsError::Overflow)?;
                if self.config.kind == RuleKind::SlowResponse
                    && self.sample_requests.len() < MAX_SAMPLE_REQUESTS
                {
                    let id = fact.request_id.clone();
                    if !self.sample_requests.contains(&id) {
                        self.sample_requests.push(id);
                    }
                }
            }
        }
        self.complete = page.next.is_none();
        Ok(())
    }
    pub(crate) fn finish(
        &self,
        now_ms: i64,
        authentication_success_anchor: Option<i64>,
    ) -> Result<EvaluatedRule, OperationsError> {
        if now_ms < self.end_ms {
            return Err(OperationsError::InvalidTime);
        }
        let observation = if !self.complete {
            RuleObservation::Unknown(ObservationState::Unavailable)
        } else if now_ms - self.end_ms > EVALUATION_INTERVAL_MS {
            RuleObservation::Unknown(ObservationState::Unavailable)
        } else if self.observation != ObservationState::Fresh {
            RuleObservation::Unknown(self.observation)
        } else if self.samples == 0 {
            RuleObservation::Unknown(ObservationState::NoSamples)
        } else {
            match self.config.kind {
                RuleKind::UpstreamAvailability | RuleKind::UpstreamRateLimit => {
                    RuleObservation::Rate {
                        samples: self.samples,
                        failures: self.failures,
                    }
                }
                RuleKind::CredentialAuthentication => RuleObservation::Authentication {
                    failures: self.failures,
                    // A restart provides no prior success anchor. The caller
                    // retains the first real success after the last failure,
                    // rather than continually restarting it on every success.
                    new_success_at_ms: authentication_success_anchor.or(self.first_success_ms),
                    last_failure_at_ms: self.last_failure_ms,
                },
                RuleKind::SlowResponse => match self.histogram.quantile(QualityPercentile::P95) {
                    Some(p95) => RuleObservation::Latency {
                        samples: p95.sample_count,
                        p95_lower_ms: p95.lower_ms,
                        p95_upper_ms: p95.upper_ms,
                    },
                    None => RuleObservation::Unknown(ObservationState::NoSamples),
                },
                _ => return Err(OperationsError::InvalidScope),
            }
        };
        let evaluation = if self.config.enabled {
            self.config.evaluate(observation, now_ms)?
        } else {
            RuleEvaluation::unknown(ObservationState::NoSamples)
        };
        Ok(EvaluatedRule {
            config: self.config.clone(),
            evaluation,
            evidence: EventEvidence {
                affected_count: if self.config.kind == RuleKind::SlowResponse {
                    self.histogram.snapshot().count
                } else {
                    self.failures
                },
                window_start_ms: self.start_ms,
                window_end_ms: self.end_ms,
                sample_requests: self.sample_requests.clone(),
            },
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct OwnerRuleInput {
    pub observation: ObservationState,
    pub failed: bool,
    pub degraded: bool,
    pub permanent_gap: bool,
    pub last_success_at_ms: Option<i64>,
    pub pending: u64,
    pub capacity: Option<u64>,
    pub oldest_pending_ms: Option<i64>,
}

pub(crate) struct CostRuleScan {
    config: RuleConfig,
    started_at_ms: i64,
    complete: bool,
    count: u64,
    oldest_ms: Option<i64>,
    sample_requests: Vec<RequestRecordId>,
}
impl CostRuleScan {
    pub(crate) fn new(config: RuleConfig, now_ms: i64) -> Result<Self, OperationsError> {
        config.validate()?;
        if config.kind != RuleKind::CostCompleteness || now_ms < 0 {
            return Err(OperationsError::InvalidParameters);
        }
        Ok(Self {
            config,
            started_at_ms: now_ms,
            complete: false,
            count: 0,
            oldest_ms: None,
            sample_requests: vec![],
        })
    }
    pub(crate) fn consume(&mut self, page: &OperationsCostPage) -> Result<(), OperationsError> {
        if self.complete || page.facts.len() > SOURCE_PAGE_LIMIT {
            return Err(OperationsError::InvalidParameters);
        }
        for fact in &page.facts {
            if fact.observed_at_ms < 0 || fact.observed_at_ms > self.started_at_ms {
                return Err(OperationsError::InvalidTime);
            }
            self.count = self.count.checked_add(1).ok_or(OperationsError::Overflow)?;
            self.oldest_ms = Some(
                self.oldest_ms
                    .map_or(fact.observed_at_ms, |old| old.min(fact.observed_at_ms)),
            );
            if self.sample_requests.len() < MAX_SAMPLE_REQUESTS {
                let id = RequestRecordId::parse(fact.request_id.clone())
                    .map_err(|_| OperationsError::InvalidIdentity)?;
                if !self.sample_requests.contains(&id) {
                    self.sample_requests.push(id);
                }
            }
        }
        self.complete = page.next.is_none();
        Ok(())
    }
    /// A full scan alone is insufficient to clear a previously active gap.
    /// The caller rechecks the current category from cursor zero; only a fresh
    /// authoritative empty set is supplied as confirmed_empty=true.
    pub(crate) fn finish(
        &self,
        now_ms: i64,
        confirmed_empty: bool,
    ) -> Result<EvaluatedRule, OperationsError> {
        if now_ms < self.started_at_ms {
            return Err(OperationsError::InvalidTime);
        }
        let observation = if !self.complete || (self.count == 0 && !confirmed_empty) {
            RuleObservation::Unknown(ObservationState::Unavailable)
        } else if now_ms - self.started_at_ms > EVALUATION_INTERVAL_MS {
            RuleObservation::Unknown(ObservationState::Unavailable)
        } else {
            RuleObservation::Cost {
                unresolved_requests: self.count,
                oldest_unresolved_ms: self.oldest_ms,
                current_scan_complete: true,
            }
        };
        Ok(EvaluatedRule {
            config: self.config.clone(),
            evaluation: self.config.evaluate(observation, now_ms)?,
            evidence: EventEvidence {
                affected_count: self.count,
                window_start_ms: self.oldest_ms.unwrap_or(self.started_at_ms),
                window_end_ms: now_ms,
                sample_requests: self.sample_requests.clone(),
            },
        })
    }
}
pub(crate) fn owner_observation(
    kind: RuleKind,
    input: OwnerRuleInput,
    last_seen_success: Option<i64>,
    now_ms: i64,
) -> Result<RuleObservation, OperationsError> {
    if now_ms < 0
        || input
            .last_success_at_ms
            .is_some_and(|t| t < 0 || t > now_ms)
    {
        return Err(OperationsError::InvalidTime);
    }
    if input.observation != ObservationState::Fresh {
        return Ok(RuleObservation::Unknown(input.observation));
    }
    Ok(match kind {
        RuleKind::OwnerFailure => RuleObservation::Owner {
            failed: input.failed,
            degraded: input.degraded,
            permanent_gap: input.permanent_gap,
            new_successful_work: input
                .last_success_at_ms
                .is_some_and(|time| last_seen_success.is_none_or(|previous| time > previous)),
        },
        RuleKind::PersistentBacklog => RuleObservation::Backlog {
            pending: input.pending,
            capacity: input.capacity,
            oldest_pending_ms: input.oldest_pending_ms,
        },
        _ => return Err(OperationsError::InvalidScope),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_database::operations::OperationsTerminalCursor;
    use cyder_domain::{
        channel::ChannelApiId,
        enums::{ActualResponseMode, ProxyErrorCode, RequestOperation, UpstreamOutcome},
        statistics::quality::{QualityFailureEvidence, classify_quality_failure},
    };
    fn rule(kind: RuleKind) -> RuleConfig {
        RuleConfig::default_for(
            kind,
            EventScope::Service {
                provider_id: 1,
                channel_api: ChannelApiId::ChatCompletions,
                operation: RequestOperation::Conversation,
                response_mode: ActualResponseMode::NonStreaming,
            },
        )
        .unwrap()
    }
    fn fact(
        id: i64,
        code: Option<ProxyErrorCode>,
        http: Option<u16>,
        dispatched: bool,
    ) -> OperationsTerminalFact {
        let status = if code.is_some() {
            RequestRecordStatus::Error
        } else {
            RequestRecordStatus::Success
        };
        OperationsTerminalFact {
            received_at_ms: 900_000 + id,
            completed_at_ms: 900_000 + id,
            request_id: RequestRecordId::parse(uuid::Uuid::from_u128(id as u128).to_string())
                .unwrap(),
            cursor: OperationsTerminalCursor {
                at_ms: 900_000 + id,
                record_id: id,
            },
            provider_id: Some(1),
            credential_id: Some(2),
            channel_api: Some(ChannelApiId::ChatCompletions),
            operation: RequestOperation::Conversation,
            response_mode: Some(ActualResponseMode::NonStreaming),
            status,
            dispatched,
            total_duration_ms: 1_000,
            failure: classify_quality_failure(QualityFailureEvidence {
                status,
                code,
                dispatched: Some(dispatched),
                upstream_outcome: Some(if dispatched {
                    if code.is_some() {
                        UpstreamOutcome::Failed
                    } else {
                        UpstreamOutcome::Succeeded
                    }
                } else {
                    UpstreamOutcome::NotDispatched
                }),
                upstream_http_status: http,
                user_known: true,
                primary_model_known: true,
            }),
            upstream_http_status: http,
        }
    }
    fn page(
        facts: Vec<OperationsTerminalFact>,
        observation: ObservationState,
    ) -> OperationsTerminalPage {
        OperationsTerminalPage {
            facts,
            coverage: Default::default(),
            next: None,
            observation,
        }
    }
    #[test]
    fn user_rejections_and_other_service_scopes_never_count_as_upstream_faults() {
        let mut scan =
            ServiceRuleScan::new(rule(RuleKind::UpstreamAvailability), 1_000_000).unwrap();
        let mut values = (1..=10)
            .map(|id| fact(id, None, None, true))
            .collect::<Vec<_>>();
        values.push(fact(
            11,
            Some(ProxyErrorCode::RateLimitError),
            Some(429),
            false,
        ));
        let mut other = fact(12, Some(ProxyErrorCode::UpstreamConnectError), None, true);
        other.provider_id = Some(9);
        values.push(other);
        scan.consume(&page(values, ObservationState::Fresh))
            .unwrap();
        let result = scan.finish(1_000_000, None).unwrap();
        assert_eq!(result.evaluation.verdict, RuleVerdict::Healthy);
        assert_eq!(result.evidence.affected_count, 0);
    }
    #[test]
    fn unknown_coverage_empty_traffic_and_stale_windows_never_prove_recovery() {
        for state in [ObservationState::Building, ObservationState::Unavailable] {
            let mut scan =
                ServiceRuleScan::new(rule(RuleKind::UpstreamAvailability), 1_000_000).unwrap();
            scan.consume(&page(
                (1..=10).map(|id| fact(id, None, None, true)).collect(),
                state,
            ))
            .unwrap();
            assert_eq!(
                scan.finish(1_000_000, None).unwrap().evaluation.verdict,
                RuleVerdict::Observe
            );
        }
        let mut scan =
            ServiceRuleScan::new(rule(RuleKind::UpstreamAvailability), 1_000_000).unwrap();
        assert_eq!(
            scan.finish(1_000_000, None).unwrap().evaluation.observation,
            ObservationState::Unavailable
        );
        scan.consume(&page(vec![], ObservationState::Fresh))
            .unwrap();
        assert_eq!(
            scan.finish(1_000_000, None).unwrap().evaluation.observation,
            ObservationState::NoSamples
        );
        assert_eq!(
            scan.finish(1_030_001, None).unwrap().evaluation.observation,
            ObservationState::Unavailable
        );
    }
    #[test]
    fn credentials_require_real_dispatched_401_403_and_keep_only_three_safe_samples() {
        let config = RuleConfig::default_for(
            RuleKind::CredentialAuthentication,
            EventScope::Credential { credential_id: 2 },
        )
        .unwrap();
        let mut scan = ServiceRuleScan::new(config, 1_000_000).unwrap();
        let mut values = (1..=4)
            .map(|id| {
                fact(
                    id,
                    Some(ProxyErrorCode::UpstreamAuthenticationError),
                    Some(401),
                    true,
                )
            })
            .collect::<Vec<_>>();
        let mut other = fact(
            5,
            Some(ProxyErrorCode::UpstreamAuthenticationError),
            Some(403),
            true,
        );
        other.credential_id = None;
        values.push(other);
        values.push(fact(
            6,
            Some(ProxyErrorCode::AuthenticationError),
            Some(401),
            false,
        ));
        scan.consume(&page(values, ObservationState::Fresh))
            .unwrap();
        let result = scan.finish(1_000_000, None).unwrap();
        assert_eq!(result.evaluation.verdict, RuleVerdict::Fault);
        assert_eq!(result.evidence.affected_count, 4);
        assert_eq!(result.evidence.sample_requests.len(), 3);
    }
    #[test]
    fn permanent_owner_gap_and_no_new_work_cannot_recover_after_restart() {
        let mut input = OwnerRuleInput {
            observation: ObservationState::Fresh,
            failed: false,
            degraded: false,
            permanent_gap: true,
            last_success_at_ms: Some(900_000),
            pending: 0,
            capacity: Some(100),
            oldest_pending_ms: None,
        };
        let rule = RuleConfig::default_for(
            RuleKind::OwnerFailure,
            EventScope::Owner {
                owner: OperationsOwner::DatabaseRuntime,
            },
        )
        .unwrap();
        let result = rule
            .evaluate(
                owner_observation(RuleKind::OwnerFailure, input, Some(900_000), 1_000_000).unwrap(),
                1_000_000,
            )
            .unwrap();
        assert_eq!(result.verdict, RuleVerdict::Fault);
        assert!(result.permanent_gap);
        input.permanent_gap = false;
        assert_eq!(
            rule.evaluate(
                owner_observation(RuleKind::OwnerFailure, input, Some(900_000), 1_000_000).unwrap(),
                1_000_000
            )
            .unwrap()
            .verdict,
            RuleVerdict::Observe
        );
    }
    #[test]
    fn slow_response_defaults_off_and_uses_interval_bounds_for_hysteresis() {
        let mut config = rule(RuleKind::SlowResponse);
        assert!(!config.enabled);
        for (latency, verdict) in [
            (1500, RuleVerdict::Fault),
            (1000, RuleVerdict::Observe),
            (500, RuleVerdict::Healthy),
        ] {
            config.enabled = true;
            if let RuleParameters::Latency {
                p95_threshold_ms, ..
            } = &mut config.parameters
            {
                *p95_threshold_ms = Some(1000);
            }
            let mut scan = ServiceRuleScan::new(config.clone(), 1_000_000).unwrap();
            let facts = (1..=20)
                .map(|id| {
                    let mut value = fact(id, None, None, true);
                    value.total_duration_ms = latency;
                    value
                })
                .collect();
            scan.consume(&page(facts, ObservationState::Fresh)).unwrap();
            let result = scan.finish(1_000_000, None).unwrap();
            assert_eq!(result.evaluation.verdict, verdict);
            assert_eq!(result.evidence.affected_count, 20);
        }
    }
    #[test]
    fn cost_recovery_requires_a_complete_scan_and_current_empty_set() {
        let config = RuleConfig::default_for(
            RuleKind::CostCompleteness,
            EventScope::CostGap {
                category: CostGapKind::MissingPrice,
            },
        )
        .unwrap();
        let mut scan = CostRuleScan::new(config.clone(), 10_000_000).unwrap();
        assert_eq!(
            scan.finish(10_000_000, true)
                .unwrap()
                .evaluation
                .observation,
            ObservationState::Unavailable
        );
        scan.consume(&OperationsCostPage {
            facts: vec![cyder_database::operations::OperationsCostFact {
                record_id: 1,
                request_id: uuid::Uuid::from_u128(1).to_string(),
                observed_at_ms: 1,
            }],
            next: None,
        })
        .unwrap();
        assert_eq!(
            scan.finish(10_000_000, false).unwrap().evaluation.verdict,
            RuleVerdict::Fault,
            "old unresolved requests stay faults"
        );
        let mut empty = CostRuleScan::new(config, 10_000_000).unwrap();
        empty
            .consume(&OperationsCostPage {
                facts: vec![],
                next: None,
            })
            .unwrap();
        assert_eq!(
            empty
                .finish(10_000_000, false)
                .unwrap()
                .evaluation
                .observation,
            ObservationState::Unavailable
        );
        assert_eq!(
            empty.finish(10_000_000, true).unwrap().evaluation.verdict,
            RuleVerdict::Healthy
        );
    }
}
