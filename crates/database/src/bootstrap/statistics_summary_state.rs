//! Frozen step-26 migration accumulation; never a runtime query or writer.
use crate::error::PersistenceError;

pub(crate) const SHARDS: usize = 16;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SummaryCounts {
    pub pending: i64,
    pub awaiting_usd: i64,
    pub ingested: i64,
    pub usd_mask: i64,
}
#[derive(Default)]
pub(crate) struct SummaryAccumulator(pub [SummaryCounts; SHARDS]);
fn invalid(message: &str) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("statistics summary: {message}")))
}
fn add(value: &mut i64, delta: i64) -> Result<(), PersistenceError> {
    *value = value
        .checked_add(delta)
        .filter(|v| *v >= 0)
        .ok_or_else(|| invalid("counter overflow"))?;
    Ok(())
}
impl SummaryAccumulator {
    fn shard(&mut self, request: i64) -> Result<&mut SummaryCounts, PersistenceError> {
        if request <= 0 {
            return Err(invalid("invalid request identity"));
        }
        Ok(&mut self.0[(request % SHARDS as i64) as usize])
    }
    pub fn marker(&mut self, request: i64, status: &str) -> Result<(), PersistenceError> {
        let shard = self.shard(request)?;
        match status {
            "PENDING" => add(&mut shard.pending, 1),
            "INGESTED" => add(&mut shard.ingested, 1),
            "AWAITING_USD" => {
                add(&mut shard.awaiting_usd, 1)?;
                add(&mut shard.ingested, 1)
            }
            _ => Err(invalid("invalid marker status")),
        }
    }
    pub fn money(&mut self, request: i64, mask: i64) -> Result<(), PersistenceError> {
        if !(0..=3).contains(&mask) {
            return Err(invalid("invalid USD mask"));
        }
        add(&mut self.shard(request)?.usd_mask, mask)
    }
}

/// Bounded migration evidence, with index/DDL time separate from page work.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct StatisticsSummaryInitialization {
    pub marker_rows: usize,
    pub money_rows: usize,
    pub marker_pages: usize,
    pub money_pages: usize,
    pub max_page_rows: usize,
    pub ddl_elapsed_us: u64,
    pub initialization_elapsed_us: u64,
}
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug, Default)]
pub struct StatisticsSummaryTestOptions {
    pub fail_after_page: Option<usize>,
    pub budget: Option<std::time::Duration>,
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug, Default)]
pub struct StatisticsSummaryStartupProbe {
    pub source_scan_queries: u64,
    pub control_reads: u64,
    pub shard_reads: u64,
    pub query_errors: u64,
}
