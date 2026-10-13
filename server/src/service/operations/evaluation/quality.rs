//! Bounded resumable whole-window quality from immutable terminal facts.
//! One fixed integer histogram and at most three IDs survive a tick.
use super::{EvaluatedRule, ServiceRuleScan};
use cyder_database::{error::PersistenceError, operations::*, runtime::DatabaseRuntime};
use cyder_domain::operations::*;
#[derive(Debug, thiserror::Error)]
pub(crate) enum FactQualityError {
    #[error("quality facts unavailable")]
    Database(#[from] PersistenceError),
    #[error("quality facts invalid")]
    Domain(#[from] OperationsError),
}
enum Stage {
    Read,
    Recheck,
    Complete,
    Invalid,
}
pub(crate) struct FactQualityJob {
    scan: ServiceRuleScan,
    after: Option<OperationsTerminalCursor>,
    coverage: Option<OperationsTerminalCoverage>,
    stage: Stage,
}
impl FactQualityJob {
    pub(crate) fn new(config: RuleConfig, end_ms: i64) -> Result<Self, OperationsError> {
        if config.kind != RuleKind::SlowResponse {
            return Err(OperationsError::InvalidScope);
        }
        Ok(Self {
            scan: ServiceRuleScan::new(config, end_ms)?,
            after: None,
            coverage: None,
            stage: Stage::Read,
        })
    }
    pub(crate) async fn advance(
        &mut self,
        database: &DatabaseRuntime,
        budget: OperationsReadBudget,
    ) -> Result<bool, FactQualityError> {
        budget.check(database.backend())?;
        if matches!(self.stage, Stage::Complete) {
            return Ok(true);
        }
        if matches!(self.stage, Stage::Invalid) {
            return Err(OperationsError::InvalidParameters.into());
        }
        let recheck = matches!(self.stage, Stage::Recheck);
        let page = OperationsEvidenceRepository::received_terminals_for_scope_with_budget(
            database,
            OperationsTerminalQuery {
                start_ms: self.scan.start_ms,
                end_ms: self.scan.end_ms,
                after: if recheck { None } else { self.after },
                limit: if recheck { 1 } else { SOURCE_PAGE_LIMIT },
            },
            self.scan.config.scope,
            budget,
        )
        .await?;
        if page.observation != ObservationState::Fresh
            || self.coverage.is_some_and(|c| c != page.coverage)
        {
            self.stage = Stage::Invalid;
            return Err(OperationsError::InvalidParameters.into());
        }
        self.coverage = Some(page.coverage);
        if recheck {
            self.stage = Stage::Complete;
        } else {
            self.scan.consume(&page)?;
            self.after = page.next;
            if page.next.is_none() {
                self.stage = Stage::Recheck;
            }
        }
        Ok(matches!(self.stage, Stage::Complete))
    }
    pub(crate) fn finish(&self, now_ms: i64) -> Result<EvaluatedRule, OperationsError> {
        if !matches!(self.stage, Stage::Complete) {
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
        self.scan.finish(now_ms, None)
    }
}

#[cfg(test)]
#[path = "quality_tests.rs"]
mod tests;
