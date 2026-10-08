use super::{PersistenceError, StatisticsOperationsTotals, decode, integrity};
use cyder_domain::statistics::quality::*;
use diesel::{
    QueryableByName,
    backend::Backend,
    deserialize::{FromSql, Result as SqlResult},
    row::NamedRow,
    sql_types::{BigInt, Nullable, Text},
};
use std::collections::BTreeMap;

pub(super) struct QualityAggregate {
    pub metric: String,
    counts: [[i64; 4]; 3],
    sum: [i64; 8],
    min: Option<i64>,
    max: Option<i64>,
    invalid: i64,
}
impl<DB> QueryableByName<DB> for QualityAggregate
where
    DB: Backend,
    i64: FromSql<BigInt, DB>,
    String: FromSql<Text, DB>,
    Option<i64>: FromSql<Nullable<BigInt>, DB>,
{
    fn build<'a>(row: &impl NamedRow<'a, DB>) -> SqlResult<Self> {
        Ok(Self {
            metric: NamedRow::get::<Text, String>(row, "metric")?,
            counts: [
                decode::raw_limbs(row, "sample_count")?,
                decode::raw_limbs(row, "missing_count")?,
                decode::raw_limbs(row, "na_count")?,
            ],
            sum: decode::raw_limbs(row, "sum_ms")?,
            min: NamedRow::get::<Nullable<BigInt>, Option<i64>>(row, "min_ms")?,
            max: NamedRow::get::<Nullable<BigInt>, Option<i64>>(row, "max_ms")?,
            invalid: NamedRow::get::<BigInt, i64>(row, "invalid_definitions")?,
        })
    }
}
pub(super) fn fields() -> String {
    fields_mode(true)
}
pub(super) fn fields_mode(packed: bool) -> String {
    format!(
        "{},{},MIN(q.min_ms) AS min_ms,MAX(q.max_ms) AS max_ms,CAST(SUM(CASE WHEN q.definition_version=1 AND q.histogram_version=1 THEN 0 ELSE 1 END) AS BIGINT) AS invalid_definitions",
        decode::count_fields_mode("q", &["sample_count", "missing_count", "na_count"], packed),
        decode::wide_fields_mode("q", &["sum_ms"], packed)
    )
}

#[derive(QueryableByName)]
pub(super) struct HistogramAggregate {
    #[diesel(sql_type=Text)]
    pub metric: String,
    #[diesel(sql_type=BigInt)]
    pub bucket_id: i64,
    #[diesel(sql_type=BigInt)]
    sample_count_0: i64,
    #[diesel(sql_type=BigInt)]
    sample_count_1: i64,
    #[diesel(sql_type=BigInt)]
    sample_count_2: i64,
    #[diesel(sql_type=BigInt)]
    sample_count_3: i64,
}
impl HistogramAggregate {
    pub(super) fn value(self) -> Result<(u16, u64), PersistenceError> {
        Ok((
            u16::try_from(self.bucket_id).map_err(integrity)?,
            decode::count([
                self.sample_count_0,
                self.sample_count_1,
                self.sample_count_2,
                self.sample_count_3,
            ])?,
        ))
    }
}
impl QualityAggregate {
    pub(super) fn apply(
        self,
        buckets: BTreeMap<u16, u64>,
        target: &mut StatisticsOperationsTotals,
    ) -> Result<(), PersistenceError> {
        if self.invalid != 0 {
            return Err(integrity("unknown quality/histogram definitions"));
        }
        let convert = |v: Option<i64>| v.map(u64::try_from).transpose().map_err(integrity);
        let metric = QualityMetric {
            histogram: QualityHistogram::try_from_snapshot(QualityHistogramSnapshot {
                version: QUALITY_HISTOGRAM_VERSION,
                buckets,
                count: decode::count(self.counts[0])?,
                sum_ms: decode::wide(self.sum)?,
                min_ms: convert(self.min)?,
                max_ms: convert(self.max)?,
            })
            .map_err(integrity)?,
            missing_samples: decode::count(self.counts[1])?,
            not_applicable_samples: decode::count(self.counts[2])?,
        };
        match self.metric.as_str() {
            "TOTAL_DURATION" => target.quality.total_duration = metric,
            "FIRST_RESPONSE" => target.quality.first_response = metric,
            "TTFT" => target.quality.ttft = metric,
            _ => return Err(integrity("unknown quality metric")),
        };
        Ok(())
    }
}
