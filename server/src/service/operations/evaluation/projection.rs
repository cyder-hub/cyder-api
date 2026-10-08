use super::EvaluatedRule;
use cyder_database::{
    error::PersistenceError,
    operations::{
        OperationsEvidenceRepository, OperationsQualityCoverage, OperationsQualityCursor,
        OperationsQualityPage, OperationsQualityQuery, OperationsReadBudget,
        OperationsTerminalCoverage, OperationsTerminalCursor, OperationsTerminalPage,
        OperationsTerminalQuery,
    },
    runtime::DatabaseRuntime,
};
use cyder_domain::{
    enums::RequestRecordStatus,
    operations::*,
    request_evidence::RequestRecordId,
    statistics::quality::{
        QUALITY_HISTOGRAM_VERSION, quality_histogram_bucket, quality_histogram_interval,
    },
};
use std::collections::BTreeMap;

#[derive(Debug, thiserror::Error)]
pub(crate) enum ProjectionReadError {
    #[error("operations quality source unavailable")]
    Database(#[from] PersistenceError),
    #[error("operations quality source inconsistent")]
    Invalid(#[from] OperationsError),
}
enum QualityReadStage {
    Projection(Option<OperationsQualityCursor>),
    Edge {
        range: usize,
        after: Option<OperationsTerminalCursor>,
    },
    RecheckProjection,
    RecheckEdge(usize),
    Complete,
    Invalid,
}

/// One resumable quality scan. The evaluation owner supplies one absolute
/// budget for all its jobs; a failed/cancelled read never advances this cursor.
pub(crate) struct ProjectionQualityJob {
    scan: ProjectionQualityScan,
    stage: QualityReadStage,
    edge_coverage: Vec<Option<OperationsTerminalCoverage>>,
}
impl ProjectionQualityJob {
    pub(crate) fn new(config: RuleConfig, end_ms: i64) -> Result<Self, OperationsError> {
        let scan = ProjectionQualityScan::new(config, end_ms)?;
        let edge_coverage = vec![None; scan.edge_ranges().len()];
        Ok(Self {
            scan,
            stage: QualityReadStage::Projection(None),
            edge_coverage,
        })
    }
    /// Reads at most one page and retains all coverage state across ticks.
    pub(crate) async fn advance(
        &mut self,
        database: &DatabaseRuntime,
        budget: OperationsReadBudget,
    ) -> Result<bool, ProjectionReadError> {
        budget.check(database.backend())?;
        match &self.stage {
            QualityReadStage::Projection(after) => {
                let (start_ms, end_ms) = self.scan.full_minutes();
                let page = if start_ms < end_ms {
                    OperationsEvidenceRepository::quality_with_budget(
                        database,
                        OperationsQualityQuery {
                            scope: self.scan.config.scope,
                            start_ms,
                            end_ms,
                            after: after.clone(),
                            limit: SOURCE_PAGE_LIMIT,
                        },
                        budget,
                    )
                    .await?
                } else {
                    OperationsQualityPage {
                        rows: vec![],
                        next: None,
                        observation: ObservationState::Fresh,
                        coverage: OperationsQualityCoverage::default(),
                    }
                };
                if let Err(error) = self.scan.consume_projection(&page) {
                    self.stage = QualityReadStage::Invalid;
                    return Err(error.into());
                }
                self.stage = match page.next {
                    Some(cursor) => QualityReadStage::Projection(Some(cursor)),
                    None if self.scan.edge_ranges().is_empty() => {
                        QualityReadStage::RecheckProjection
                    }
                    None => QualityReadStage::Edge {
                        range: 0,
                        after: None,
                    },
                };
            }
            QualityReadStage::Edge { range, after } => {
                let range = *range;
                let edges = self.scan.edge_ranges();
                let (start_ms, end_ms) = edges[range];
                let page = OperationsEvidenceRepository::received_terminals_with_budget(
                    database,
                    OperationsTerminalQuery {
                        start_ms,
                        end_ms,
                        after: *after,
                        limit: SOURCE_PAGE_LIMIT,
                    },
                    budget,
                )
                .await?;
                if self.edge_coverage[range].is_some_and(|previous| previous != page.coverage) {
                    self.stage = QualityReadStage::Invalid;
                    return Err(OperationsError::InvalidParameters.into());
                }
                self.edge_coverage[range] = Some(page.coverage);
                if let Err(error) = self.scan.consume_edges(&page) {
                    self.stage = QualityReadStage::Invalid;
                    return Err(error.into());
                }
                self.stage = match page.next {
                    Some(cursor) => QualityReadStage::Edge {
                        range,
                        after: Some(cursor),
                    },
                    None if range + 1 < edges.len() => QualityReadStage::Edge {
                        range: range + 1,
                        after: None,
                    },
                    None if self.scan.full_minutes().0 < self.scan.full_minutes().1 => {
                        QualityReadStage::RecheckProjection
                    }
                    None => QualityReadStage::RecheckEdge(0),
                };
            }
            QualityReadStage::RecheckProjection => {
                let (start_ms, end_ms) = self.scan.full_minutes();
                if start_ms < end_ms {
                    let page = OperationsEvidenceRepository::quality_with_budget(
                        database,
                        OperationsQualityQuery {
                            scope: self.scan.config.scope,
                            start_ms,
                            end_ms,
                            after: None,
                            limit: 1,
                        },
                        budget,
                    )
                    .await?;
                    if self.scan.projection_coverage != Some(page.coverage) {
                        self.stage = QualityReadStage::Invalid;
                        return Err(OperationsError::InvalidParameters.into());
                    }
                    if page.observation != ObservationState::Fresh {
                        self.scan.observation = page.observation;
                    }
                    if page.rows.iter().any(|row| {
                        row.definition_version != Some(1)
                            || row.histogram_version != Some(i64::from(QUALITY_HISTOGRAM_VERSION))
                    }) || (page.rows.is_empty() && page.coverage.scope_success_count > 0)
                    {
                        self.stage = QualityReadStage::Invalid;
                        return Err(OperationsError::InvalidParameters.into());
                    }
                }
                self.stage = if self.edge_coverage.is_empty() {
                    QualityReadStage::Complete
                } else {
                    QualityReadStage::RecheckEdge(0)
                };
            }
            QualityReadStage::RecheckEdge(range) => {
                let range = *range;
                let (start_ms, end_ms) = self.scan.edge_ranges()[range];
                let page = OperationsEvidenceRepository::received_terminals_with_budget(
                    database,
                    OperationsTerminalQuery {
                        start_ms,
                        end_ms,
                        after: None,
                        limit: 1,
                    },
                    budget,
                )
                .await?;
                if self.edge_coverage[range] != Some(page.coverage) {
                    self.stage = QualityReadStage::Invalid;
                    return Err(OperationsError::InvalidParameters.into());
                }
                if page.observation != ObservationState::Fresh {
                    self.scan.observation = page.observation;
                }
                self.stage = if range + 1 < self.edge_coverage.len() {
                    QualityReadStage::RecheckEdge(range + 1)
                } else {
                    QualityReadStage::Complete
                };
            }
            QualityReadStage::Complete => return Ok(true),
            QualityReadStage::Invalid => return Err(OperationsError::InvalidParameters.into()),
        }
        Ok(matches!(self.stage, QualityReadStage::Complete))
    }
    pub(crate) fn finish(&self, now_ms: i64) -> Result<EvaluatedRule, OperationsError> {
        if matches!(self.stage, QualityReadStage::Invalid) {
            return Ok(EvaluatedRule {
                config: self.scan.config.clone(),
                evaluation: RuleEvaluation::unknown(ObservationState::Unavailable),
                evidence: EventEvidence {
                    affected_count: 0,
                    window_start_ms: self.scan.start_ms,
                    window_end_ms: self.scan.end_ms,
                    sample_requests: vec![],
                },
            });
        }
        self.scan
            .finish(now_ms, matches!(self.stage, QualityReadStage::Complete))
    }
}

/// Keeps one projection key's completeness check and the fixed histogram.
/// Metadata and bucket rows may cross pages; each key is validated exactly once.
pub(crate) struct ProjectionQualityScan {
    config: RuleConfig,
    start_ms: i64,
    end_ms: i64,
    observation: ObservationState,
    current_key: Option<(String, u64, u64)>,
    buckets: BTreeMap<u16, u64>,
    samples: u64,
    sample_requests: Vec<RequestRecordId>,
    projection_complete: bool,
    last_row: Option<(String, i64)>,
    last_edge: Option<(i64, i64)>,
    projection_coverage: Option<OperationsQualityCoverage>,
}
impl ProjectionQualityScan {
    pub(crate) fn new(config: RuleConfig, end_ms: i64) -> Result<Self, OperationsError> {
        config.validate()?;
        let RuleParameters::Latency { window_ms, .. } = config.parameters else {
            return Err(OperationsError::InvalidScope);
        };
        if end_ms < 0 {
            return Err(OperationsError::InvalidTime);
        }
        Ok(Self {
            config,
            start_ms: end_ms.saturating_sub(window_ms).max(0),
            end_ms,
            observation: ObservationState::Fresh,
            current_key: None,
            buckets: BTreeMap::new(),
            samples: 0,
            sample_requests: vec![],
            projection_complete: false,
            last_row: None,
            last_edge: None,
            projection_coverage: None,
        })
    }
    pub(crate) fn full_minutes(&self) -> (i64, i64) {
        (
            i64::try_from((i128::from(self.start_ms) + 59_999).div_euclid(60_000) * 60_000)
                .unwrap_or(i64::MAX),
            self.end_ms.div_euclid(60_000) * 60_000,
        )
    }
    pub(crate) fn edge_ranges(&self) -> Vec<(i64, i64)> {
        if self.start_ms >= self.end_ms {
            return vec![];
        }
        let (start, end) = self.full_minutes();
        if start >= end {
            return vec![(self.start_ms, self.end_ms)];
        }
        let mut result = vec![];
        if self.start_ms < start {
            result.push((self.start_ms, start));
        }
        if end < self.end_ms {
            result.push((end, self.end_ms));
        }
        result
    }
    fn close_key(&mut self) -> Result<(), OperationsError> {
        if let Some((_, expected, actual)) = self.current_key.take() {
            if expected != actual {
                return Err(OperationsError::InvalidParameters);
            }
        }
        Ok(())
    }
    fn add(&mut self, bucket: u16, count: u64) -> Result<(), OperationsError> {
        if count == 0 || quality_histogram_interval(bucket).is_none() {
            return Err(OperationsError::InvalidParameters);
        }
        let total = self.buckets.entry(bucket).or_default();
        *total = total.checked_add(count).ok_or(OperationsError::Overflow)?;
        self.samples = self
            .samples
            .checked_add(count)
            .ok_or(OperationsError::Overflow)?;
        Ok(())
    }
    pub(crate) fn consume_projection(
        &mut self,
        page: &OperationsQualityPage,
    ) -> Result<(), OperationsError> {
        if self.projection_complete || page.rows.len() > SOURCE_PAGE_LIMIT {
            return Err(OperationsError::InvalidParameters);
        }
        if page.observation != ObservationState::Fresh {
            self.observation = page.observation;
        }
        if page.coverage.source_count < 0
            || page.coverage.scope_success_count < 0
            || page.coverage.max_record_id < 0
            || page.coverage.last_ingested_at_ms < 0
            || self
                .projection_coverage
                .is_some_and(|previous| previous != page.coverage)
        {
            return Err(OperationsError::InvalidParameters);
        }
        self.projection_coverage = Some(page.coverage);
        for row in &page.rows {
            if row.definition_version != Some(1)
                || row.histogram_version != Some(i64::from(QUALITY_HISTOGRAM_VERSION))
                || row.expected_samples.is_none_or(|count| count < 0)
            {
                return Err(OperationsError::InvalidParameters);
            }
            let order = (row.row_key.clone(), row.bucket_id.unwrap_or(-1));
            if self.last_row.as_ref().is_some_and(|last| &order <= last) {
                return Err(OperationsError::InvalidParameters);
            }
            self.last_row = Some(order);
            let expected_count = row.expected_samples.unwrap() as u64;
            if self
                .current_key
                .as_ref()
                .is_none_or(|(key, _, _)| *key != row.row_key)
            {
                self.close_key()?;
                self.current_key = Some((row.row_key.clone(), expected_count, 0));
            }
            let (key, expected, actual) = self.current_key.as_mut().unwrap();
            if *key != row.row_key || *expected != expected_count {
                return Err(OperationsError::InvalidParameters);
            }
            match (row.bucket_id, row.bucket_samples) {
                (Some(bucket), Some(count)) if count > 0 => {
                    *actual = actual
                        .checked_add(count as u64)
                        .ok_or(OperationsError::Overflow)?;
                    self.add(
                        u16::try_from(bucket).map_err(|_| OperationsError::InvalidParameters)?,
                        count as u64,
                    )?;
                }
                (None, None) if *expected == 0 => {}
                _ => return Err(OperationsError::InvalidParameters),
            }
        }
        if page.next.is_none() {
            self.close_key()?;
            if self.samples != page.coverage.scope_success_count as u64 {
                return Err(OperationsError::InvalidParameters);
            }
            self.projection_complete = true;
        }
        Ok(())
    }
    pub(crate) fn consume_edges(
        &mut self,
        page: &OperationsTerminalPage,
    ) -> Result<(), OperationsError> {
        if page.facts.len() > SOURCE_PAGE_LIMIT {
            return Err(OperationsError::InvalidParameters);
        }
        if page.observation != ObservationState::Fresh {
            self.observation = page.observation;
        }
        let EventScope::Service {
            provider_id,
            channel_api,
            operation,
            response_mode,
        } = self.config.scope
        else {
            return Err(OperationsError::InvalidScope);
        };
        for fact in &page.facts {
            let order = (fact.received_at_ms, fact.cursor.record_id);
            if fact.cursor.at_ms != fact.received_at_ms
                || self.last_edge.is_some_and(|last| order <= last)
            {
                return Err(OperationsError::InvalidParameters);
            }
            self.last_edge = Some(order);
            if fact.received_at_ms < self.start_ms || fact.received_at_ms >= self.end_ms {
                return Err(OperationsError::InvalidTime);
            }
            let (start, end) = self.full_minutes();
            if start < end && fact.received_at_ms >= start && fact.received_at_ms < end {
                return Err(OperationsError::InvalidParameters);
            }
            if fact.status == RequestRecordStatus::Success
                && fact.dispatched
                && fact.provider_id == Some(provider_id)
                && fact.channel_api == Some(channel_api)
                && fact.operation == operation
                && fact.response_mode == Some(response_mode)
            {
                self.add(quality_histogram_bucket(fact.total_duration_ms), 1)?;
                if self.sample_requests.len() < MAX_SAMPLE_REQUESTS
                    && !self.sample_requests.contains(&fact.request_id)
                {
                    self.sample_requests.push(fact.request_id.clone());
                }
            }
        }
        Ok(())
    }
    pub(crate) fn finish(
        &self,
        now_ms: i64,
        edges_complete: bool,
    ) -> Result<EvaluatedRule, OperationsError> {
        if now_ms < self.end_ms {
            return Err(OperationsError::InvalidTime);
        }
        let observation = if !self.projection_complete || !edges_complete {
            RuleObservation::Unknown(ObservationState::Building)
        } else if now_ms - self.end_ms > EVALUATION_INTERVAL_MS {
            RuleObservation::Unknown(ObservationState::Unavailable)
        } else if self.observation != ObservationState::Fresh {
            RuleObservation::Unknown(self.observation)
        } else if self.samples == 0 {
            RuleObservation::Unknown(ObservationState::NoSamples)
        } else {
            let rank = (u128::from(self.samples) * 95).div_ceil(100) as u64;
            let mut cumulative = 0_u64;
            let mut interval = None;
            for (&bucket, &count) in &self.buckets {
                cumulative = cumulative
                    .checked_add(count)
                    .ok_or(OperationsError::Overflow)?;
                if cumulative >= rank {
                    interval = quality_histogram_interval(bucket);
                    break;
                }
            }
            let (lower, upper) = interval.ok_or(OperationsError::InvalidParameters)?;
            RuleObservation::Latency {
                samples: self.samples,
                p95_lower_ms: lower,
                p95_upper_ms: upper,
            }
        };
        Ok(EvaluatedRule {
            config: self.config.clone(),
            evaluation: if self.config.enabled {
                self.config.evaluate(observation, now_ms)?
            } else {
                RuleEvaluation::unknown(ObservationState::NoSamples)
            },
            evidence: EventEvidence {
                affected_count: self.samples,
                window_start_ms: self.start_ms,
                window_end_ms: self.end_ms,
                sample_requests: self.sample_requests.clone(),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_database::operations::{OperationsQualityCursor, OperationsQualityRow};
    use cyder_domain::{
        channel::ChannelApiId,
        enums::{ActualResponseMode, RequestOperation},
    };
    fn config() -> RuleConfig {
        let mut value = RuleConfig::default_for(
            RuleKind::SlowResponse,
            EventScope::Service {
                provider_id: 1,
                channel_api: ChannelApiId::ChatCompletions,
                operation: RequestOperation::Conversation,
                response_mode: ActualResponseMode::NonStreaming,
            },
        )
        .unwrap();
        value.enabled = true;
        if let RuleParameters::Latency {
            p95_threshold_ms, ..
        } = &mut value.parameters
        {
            *p95_threshold_ms = Some(1_000);
        };
        value
    }
    fn page(count: i64, expected: i64, duration_ms: u64, next: bool) -> OperationsQualityPage {
        OperationsQualityPage {
            rows: vec![OperationsQualityRow {
                row_key: "a".repeat(64),
                definition_version: Some(1),
                histogram_version: Some(1),
                expected_samples: Some(expected),
                bucket_id: Some(i64::from(quality_histogram_bucket(duration_ms))),
                bucket_samples: Some(count),
            }],
            next: next.then(|| OperationsQualityCursor {
                row_key: "a".repeat(64),
                bucket_id: i64::from(quality_histogram_bucket(duration_ms)),
            }),
            observation: ObservationState::Fresh,
            coverage: OperationsQualityCoverage {
                source_count: expected,
                scope_success_count: expected,
                max_record_id: 20,
                last_ingested_at_ms: 360_000,
            },
        }
    }
    #[test]
    fn per_key_count_is_validated_across_pages_before_p95_can_trigger() {
        let mut scan = ProjectionQualityScan::new(config(), 360_000).unwrap();
        scan.consume_projection(&page(10, 20, 1_500, true)).unwrap();
        assert_eq!(
            scan.finish(360_000, true).unwrap().evaluation.observation,
            ObservationState::Building
        );
        scan.consume_projection(&page(10, 20, 2_000, false))
            .unwrap();
        assert_eq!(
            scan.finish(360_000, true).unwrap().evaluation.verdict,
            RuleVerdict::Fault
        );
        assert_eq!(
            scan.finish(360_000, true).unwrap().evidence.affected_count,
            20
        );
    }
    #[test]
    fn missing_histogram_rows_and_definition_changes_are_rejected() {
        let mut scan = ProjectionQualityScan::new(config(), 360_000).unwrap();
        assert!(
            scan.consume_projection(&page(10, 20, 1_500, false))
                .is_err()
        );
        let mut scan = ProjectionQualityScan::new(config(), 360_000).unwrap();
        let mut unknown = page(20, 20, 1_500, false);
        unknown.rows[0].definition_version = Some(2);
        assert!(scan.consume_projection(&unknown).is_err());
    }
    #[test]
    fn exact_edges_never_overlap_full_projection_minutes() {
        let scan = ProjectionQualityScan::new(config(), 390_001).unwrap();
        assert_eq!(scan.full_minutes(), (120_000, 360_000));
        assert_eq!(
            scan.edge_ranges(),
            vec![(90_001, 120_000), (360_000, 390_001)]
        );
    }
    #[test]
    fn duplicate_projection_pages_and_missing_metadata_cannot_prove_quality() {
        let mut scan = ProjectionQualityScan::new(config(), 360_000).unwrap();
        scan.consume_projection(&page(10, 20, 1_500, true)).unwrap();
        assert!(
            scan.consume_projection(&page(10, 20, 1_500, false))
                .is_err()
        );
        let mut missing = page(20, 20, 1_500, false);
        missing.rows[0].definition_version = None;
        missing.rows[0].histogram_version = None;
        missing.rows[0].expected_samples = None;
        let mut scan = ProjectionQualityScan::new(config(), 360_000).unwrap();
        assert!(scan.consume_projection(&missing).is_err());
    }
    #[test]
    fn source_changes_between_projection_pages_invalidate_complete_coverage() {
        let mut scan = ProjectionQualityScan::new(config(), 360_000).unwrap();
        scan.consume_projection(&page(10, 20, 1_500, true)).unwrap();
        let mut changed = page(10, 20, 2_000, false);
        changed.coverage.source_count += 1;
        changed.coverage.max_record_id += 1;
        assert!(scan.consume_projection(&changed).is_err());
    }
    #[test]
    fn missing_entire_projection_key_cannot_prove_recovery() {
        let mut scan = ProjectionQualityScan::new(config(), 360_000).unwrap();
        let mut partial = page(20, 20, 10, false);
        partial.coverage.scope_success_count = 21;
        assert!(
            scan.consume_projection(&partial).is_err(),
            "per-key completeness cannot hide an absent key"
        );
    }
    #[test]
    fn disabled_slow_rule_never_requires_or_invents_a_threshold() {
        let mut disabled = config();
        disabled.enabled = false;
        if let RuleParameters::Latency {
            p95_threshold_ms, ..
        } = &mut disabled.parameters
        {
            *p95_threshold_ms = None;
        }
        let mut scan = ProjectionQualityScan::new(disabled, 360_000).unwrap();
        scan.consume_projection(&page(20, 20, 1_500, false))
            .unwrap();
        assert_eq!(
            scan.finish(360_000, true).unwrap().evaluation,
            RuleEvaluation::unknown(ObservationState::NoSamples)
        );
    }
    #[test]
    fn unknown_or_stale_coverage_cannot_recover_a_slow_event() {
        let mut scan = ProjectionQualityScan::new(config(), 360_000).unwrap();
        let mut unavailable = page(20, 20, 10, false);
        unavailable.observation = ObservationState::Unavailable;
        scan.consume_projection(&unavailable).unwrap();
        let result = scan.finish(360_000, true).unwrap();
        assert_eq!(result.evaluation.verdict, RuleVerdict::Observe);
        assert_eq!(result.evaluation.observation, ObservationState::Unavailable);
        assert_eq!(
            scan.finish(390_001, true).unwrap().evaluation,
            RuleEvaluation::unknown(ObservationState::Unavailable)
        );
    }
    fn edge(id: i64, received_at_ms: i64) -> cyder_database::operations::OperationsTerminalFact {
        cyder_database::operations::OperationsTerminalFact {
            cursor: cyder_database::operations::OperationsTerminalCursor {
                at_ms: received_at_ms,
                record_id: id,
            },
            received_at_ms,
            completed_at_ms: received_at_ms + 61_000,
            request_id: RequestRecordId::parse(uuid::Uuid::from_u128(id as u128).to_string())
                .unwrap(),
            provider_id: Some(1),
            credential_id: Some(2),
            channel_api: Some(ChannelApiId::ChatCompletions),
            operation: RequestOperation::Conversation,
            response_mode: Some(ActualResponseMode::NonStreaming),
            status: RequestRecordStatus::Success,
            dispatched: true,
            total_duration_ms: 61_000,
            failure: None,
            upstream_http_status: Some(200),
        }
    }
    #[test]
    fn real_edge_samples_complete_the_same_histogram_once_even_when_completion_crosses_window() {
        let mut scan = ProjectionQualityScan::new(config(), 390_001).unwrap();
        scan.consume_projection(&page(18, 18, 1_500, false))
            .unwrap();
        let edges = OperationsTerminalPage {
            coverage: Default::default(),
            facts: vec![edge(1, 90_001), edge(2, 390_000)],
            next: None,
            observation: ObservationState::Fresh,
        };
        scan.consume_edges(&edges).unwrap();
        assert_eq!(
            scan.finish(390_001, false).unwrap().evaluation.observation,
            ObservationState::Building
        );
        let result = scan.finish(390_001, true).unwrap();
        assert_eq!(result.evidence.affected_count, 20);
        assert_eq!(result.evidence.sample_requests.len(), 2);
        assert_eq!(result.evaluation.verdict, RuleVerdict::Fault);
        assert!(
            scan.consume_edges(&edges).is_err(),
            "overlapping/repeated edge pages must not inflate the denominator"
        );
        let mut scan = ProjectionQualityScan::new(config(), 390_001).unwrap();
        let interior = OperationsTerminalPage {
            coverage: Default::default(),
            facts: vec![edge(3, 120_000)],
            next: None,
            observation: ObservationState::Fresh,
        };
        assert!(
            scan.consume_edges(&interior).is_err(),
            "the full-minute projection already owns this sample"
        );
    }
    #[tokio::test]
    async fn cancelled_quality_page_retains_coverage_for_the_next_tick() {
        use cyder_database::{TestDatabase, startup::StartupDatabaseConnection};
        let db = TestDatabase::new_sqlite_default("operations-quality-cursor.sqlite").await;
        drop(
            StartupDatabaseConnection::establish_with_id_generator_and_currency(
                db.database_url(),
                std::time::Duration::from_secs(5),
                db.runtime().id_generator(),
                cyder_domain::credit::AccountCurrency::Usd,
            )
            .unwrap(),
        );
        db.execute_batch("UPDATE statistics_rebuild_state SET status='COMPLETED' WHERE id=1")
            .await
            .unwrap();
        let mut job = ProjectionQualityJob::new(config(), 390_001).unwrap();
        assert!(
            !job.advance(&db.runtime(), OperationsReadBudget::default())
                .await
                .unwrap()
        );
        assert!(matches!(
            job.stage,
            QualityReadStage::Edge {
                range: 0,
                after: None
            }
        ));
        let cancelled = OperationsReadBudget::default();
        cancelled.cancel();
        assert!(job.advance(&db.runtime(), cancelled).await.is_err());
        assert!(matches!(
            job.stage,
            QualityReadStage::Edge {
                range: 0,
                after: None
            }
        ));
        assert_eq!(
            job.finish(390_001).unwrap().evaluation.observation,
            ObservationState::Building
        );
        assert!(
            !job.advance(&db.runtime(), OperationsReadBudget::default())
                .await
                .unwrap()
        );
        assert!(matches!(
            job.stage,
            QualityReadStage::Edge {
                range: 1,
                after: None
            }
        ));
        for _ in 0..3 {
            assert!(
                !job.advance(&db.runtime(), OperationsReadBudget::default())
                    .await
                    .unwrap()
            );
        }
        assert!(
            job.advance(&db.runtime(), OperationsReadBudget::default())
                .await
                .unwrap()
        );
        assert_eq!(
            job.finish(390_001).unwrap().evaluation,
            RuleEvaluation::unknown(ObservationState::NoSamples)
        );
        db.runtime().close_and_drain().await;
    }
}
