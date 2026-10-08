use super::{PersistenceError, StatisticsOperationsQuery, invalid, scope::Scope};
use cyder_domain::statistics::{buckets::StatisticsBucket, operations::*};

#[derive(Clone, Copy, Debug)]
struct Segment {
    period: i64,
    bucket: i64,
    width: i64,
    start: i64,
    end: i64,
}
#[derive(Clone, Debug, Default)]
pub(super) struct Segments {
    segments: Vec<Segment>,
}

fn ceil(value: i64, width: i64) -> i64 {
    value
        .checked_add(width - 1)
        .map(|v| v.div_euclid(width) * width)
        .unwrap_or(i64::MAX)
}

impl Segments {
    pub(super) fn query(query: &StatisticsOperationsQuery) -> Self {
        let mut result = Self::default();
        result.period(0, &query.plan.current_buckets);
        if query.plan.previous.is_some() {
            result.period(1, &query.plan.previous_buckets);
        }
        result
    }
    pub(super) fn heads(query: &StatisticsOperationsQuery) -> Self {
        let mut result = Self::default();
        result.interval(
            0,
            -1,
            query.plan.current.start_ms,
            query.plan.current.end_ms,
        );
        if let Some(range) = query.plan.previous {
            result.interval(1, -1, range.start_ms, range.end_ms);
        }
        result
    }
    fn period(&mut self, period: i64, buckets: &[StatisticsBucket]) {
        // Trend intervals partition this same range. The caller merges their
        // final exact results into the whole-period total, avoiding a second
        // wide aggregate scan over the same requests.
        for (index, b) in buckets.iter().enumerate() {
            self.interval(period, index as i64, b.start_ms, b.end_ms);
        }
    }
    fn interval(&mut self, period: i64, bucket: i64, start: i64, end: i64) {
        let minute_start = ceil(start, 60_000);
        let minute_end = end.div_euclid(60_000) * 60_000;
        if minute_start >= minute_end {
            return;
        }
        let day_start = ceil(minute_start, 86_400_000);
        let day_end = minute_end.div_euclid(86_400_000) * 86_400_000;
        let mut push = |width, start, end| {
            if start < end {
                self.segments.push(Segment {
                    period,
                    bucket,
                    width,
                    start,
                    end,
                });
            }
        };
        if day_start < day_end {
            push(60_000, minute_start, day_start);
            push(86_400_000, day_start, day_end);
            push(60_000, day_end, minute_end);
        } else {
            push(60_000, minute_start, minute_end);
        }
    }
    pub(super) fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }
    /// Time literals are validated i64 values and the two fixed widths only.
    /// Dimension values stay bound parameters; there is no global params CTE.
    /// Keep the bounded segments outermost on SQLite. An ordinary inner join
    /// may scan all keys in the combined interval and match each key against
    /// every same-width trend segment before applying the segment time bounds.
    pub(super) fn sql(
        &self,
        selection: OperationsSelection,
        groups: bool,
    ) -> Result<(String, Scope), PersistenceError> {
        if self.is_empty() {
            return Err(invalid("empty segment set"));
        }
        let scope = Scope::dimensions(selection, groups)?;
        let values = self
            .segments
            .iter()
            .map(|s| {
                format!(
                    "(CAST({} AS BIGINT),CAST({} AS BIGINT),CAST({} AS BIGINT),CAST({} AS BIGINT),CAST({} AS BIGINT))",
                    s.period, s.bucket, s.width, s.start, s.end
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let start = self.segments.iter().map(|s| s.start).min().unwrap();
        let end = self.segments.iter().map(|s| s.end).max().unwrap();
        Ok((
            format!(
                "WITH segments(period,bucket,width,from_ms,to_ms) AS (VALUES {values}) SELECT {{fields}} FROM segments s CROSS JOIN statistics_operations_key k {{joins}} WHERE k.bucket_width_ms=s.width AND k.bucket_start_ms>=s.from_ms AND k.bucket_start_ms<s.to_ms AND k.bucket_start_ms>={start} AND k.bucket_start_ms<{end} AND ({}) {{extra}} GROUP BY {{group}}",
                scope.predicate
            ),
            scope,
        ))
    }
}
