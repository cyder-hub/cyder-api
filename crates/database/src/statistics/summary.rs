//! Fixed-size, checked startup accumulation. This does not replace status reads
//! until the separately reviewed production migration and read activation.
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
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_sources_and_awaiting_membership_are_checked() {
        let mut counts = SummaryAccumulator::default();
        counts.marker(1, "PENDING").unwrap();
        counts.marker(1, "AWAITING_USD").unwrap();
        counts.marker(17, "INGESTED").unwrap();
        counts.money(1, 3).unwrap();
        assert_eq!(
            counts.0[1],
            SummaryCounts {
                pending: 1,
                awaiting_usd: 1,
                ingested: 2,
                usd_mask: 3
            }
        );
        assert!(counts.marker(0, "INGESTED").is_err());
        assert!(counts.marker(1, "unknown").is_err());
        assert!(counts.money(1, 4).is_err());
        counts.0[1].pending = i64::MAX;
        assert!(counts.marker(1, "PENDING").is_err());
    }

    #[test]
    fn snapshot_checks_all_shards_and_keeps_revision_bounded() {
        let rows = (0..16)
            .map(|shard_id| SnapshotRow {
                summary_schema_epoch: 3,
                initialized: true,
                generation: 1,
                rebuild_revision: 0,
                shard_id,
                pending_count: 1,
                awaiting_usd_count: 1,
                ingested_count: 3,
                usd_mask_sum: 2,
                mutation_revision: 0,
            })
            .collect::<Vec<_>>();
        let snapshot = Snapshot::decode(&rows).unwrap();
        assert_eq!(
            snapshot.counts,
            SummaryCounts {
                pending: 16,
                awaiting_usd: 16,
                ingested: 48,
                usd_mask: 32
            }
        );
        let initial = snapshot.revision();
        let mut changed = rows.clone();
        changed[0].mutation_revision = 1;
        assert_ne!(Snapshot::decode(&changed).unwrap().revision(), initial);
        for row in &mut changed {
            row.generation = i64::MAX;
            row.rebuild_revision = i64::MAX;
            row.mutation_revision = i64::MAX;
        }
        assert!(Snapshot::decode(&changed).unwrap().revision().len() <= 448);
        assert!(Snapshot::decode(&rows[..15]).is_err());
        for fault in ["identity", "control", "epoch", "negative", "overflow"] {
            let mut invalid = rows.clone();
            match fault {
                "identity" => invalid[1].shard_id = 0,
                "control" => invalid[1].initialized = false,
                "epoch" => invalid[1].summary_schema_epoch = 2,
                "negative" => invalid[1].mutation_revision = -1,
                "overflow" => invalid[0].pending_count = i64::MAX,
                _ => unreachable!(),
            }
            assert!(Snapshot::decode(&invalid).is_err(), "{fault}");
        }
    }
}

/// Current writers acquire rebuild shared first. Terminal inserts then rely on
/// the trigger's one shard; batches acquire request rows before these shards.
pub(crate) async fn lock_rebuild_shared<C>(
    conn: &mut C,
    postgres: bool,
) -> Result<(), PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: 'static + diesel::backend::DieselReserveSpecialization,
{
    if postgres {
        diesel_async::RunQueryDsl::execute(
            super::StatisticsStatement::new(
                "SELECT id FROM statistics_rebuild_state WHERE id=1 FOR SHARE".into(),
            ),
            &mut *conn,
        )
        .await
        .map_err(PersistenceError::from)?;
    }
    Ok(())
}

pub(crate) async fn prelock_shards<C>(
    conn: &mut C,
    ids: &[i64],
    postgres: bool,
) -> Result<(), PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: 'static
        + diesel::backend::DieselReserveSpecialization
        + diesel::sql_types::HasSqlType<diesel::sql_types::BigInt>,
    i64: diesel::serialize::ToSql<diesel::sql_types::BigInt, C::Backend>,
{
    if postgres {
        for shard in ids
            .iter()
            .map(|id| id % SHARDS as i64)
            .collect::<std::collections::BTreeSet<_>>()
        {
            super::ingest_batch::check_budget()?;
            diesel_async::RunQueryDsl::execute(super::StatisticsStatement::new("SELECT shard_id FROM statistics_projection_summary_shard WHERE shard_id=$1 FOR UPDATE".into())
                .bind::<diesel::sql_types::BigInt,_>(shard),&mut *conn).await.map_err(PersistenceError::from)?;
        }
    }
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct StatisticsSummaryStartupProbe {
    pub source_scan_queries: u64,
    pub control_reads: u64,
    pub shard_reads: u64,
    pub query_errors: u64,
}

/// Each status statement returns exactly sixteen narrow rows. Control values
/// repeat within that one database statement, never across snapshots.
#[derive(Clone, diesel::QueryableByName)]
pub(crate) struct SnapshotRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub summary_schema_epoch: i64,
    #[diesel(sql_type = diesel::sql_types::Bool)]
    pub initialized: bool,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub generation: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub rebuild_revision: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub shard_id: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub pending_count: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub awaiting_usd_count: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub ingested_count: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub usd_mask_sum: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub mutation_revision: i64,
}

pub(crate) struct Snapshot {
    pub counts: SummaryCounts,
    schema_epoch: i64,
    generation: i64,
    rebuild_revision: i64,
    revisions: [i64; SHARDS],
}
impl Snapshot {
    pub fn decode(rows: &[SnapshotRow]) -> Result<Self, PersistenceError> {
        if rows.len() != SHARDS {
            return Err(invalid("expected sixteen status shards"));
        }
        let first = &rows[0];
        let mut snapshot = Self::checked_control(
            first.summary_schema_epoch,
            first.initialized,
            first.generation,
            first.rebuild_revision,
        )?;
        for (id, row) in rows.iter().enumerate() {
            if row.summary_schema_epoch != first.summary_schema_epoch
                || row.initialized != first.initialized
                || row.generation != first.generation
                || row.rebuild_revision != first.rebuild_revision
            {
                return Err(invalid("invalid status shard"));
            }
            snapshot.add_shard(
                id,
                row.shard_id,
                SummaryCounts {
                    pending: row.pending_count,
                    awaiting_usd: row.awaiting_usd_count,
                    ingested: row.ingested_count,
                    usd_mask: row.usd_mask_sum,
                },
                row.mutation_revision,
            )?;
        }
        Ok(snapshot)
    }
    fn checked_control(
        schema_epoch: i64,
        initialized: bool,
        generation: i64,
        rebuild_revision: i64,
    ) -> Result<Self, PersistenceError> {
        if schema_epoch != super::STATISTICS_SCHEMA_EPOCH
            || !initialized
            || generation < 1
            || rebuild_revision < 0
        {
            return Err(invalid("invalid status control"));
        }
        Ok(Self {
            counts: SummaryCounts::default(),
            schema_epoch,
            generation,
            rebuild_revision,
            revisions: [0; SHARDS],
        })
    }
    fn add_shard(
        &mut self,
        expected: usize,
        shard_id: i64,
        counts: SummaryCounts,
        revision: i64,
    ) -> Result<(), PersistenceError> {
        if expected >= SHARDS
            || shard_id != expected as i64
            || revision < 0
            || [
                counts.pending,
                counts.awaiting_usd,
                counts.ingested,
                counts.usd_mask,
            ]
            .iter()
            .any(|v| *v < 0)
        {
            return Err(invalid("invalid status shard"));
        }
        add(&mut self.counts.pending, counts.pending)?;
        add(&mut self.counts.awaiting_usd, counts.awaiting_usd)?;
        add(&mut self.counts.ingested, counts.ingested)?;
        add(&mut self.counts.usd_mask, counts.usd_mask)?;
        self.revisions[expected] = revision;
        Ok(())
    }
    pub fn revision(&self) -> String {
        use std::fmt::Write;
        let mut value = format!(
            "s1:e{}:g{}:b{}",
            self.schema_epoch, self.generation, self.rebuild_revision
        );
        for revision in self.revisions {
            write!(value, ":{revision}").expect("String write");
        }
        debug_assert!(value.len() <= 448);
        value
    }
}

#[derive(diesel::QueryableByName)]
pub(crate) struct PackedSnapshotRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub summary_schema_epoch: i64,
    #[diesel(sql_type = diesel::sql_types::Bool)]
    pub initialized: bool,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub generation: i64,
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    pub rebuild_revision: i64,
    #[diesel(sql_type = diesel::sql_types::Nullable<diesel::sql_types::Text>)]
    pub summary_shards: Option<String>,
}

impl PackedSnapshotRow {
    pub fn decode(&self) -> Result<Snapshot, PersistenceError> {
        let value = self
            .summary_shards
            .as_deref()
            .filter(|value| value.len() <= 2048)
            .ok_or_else(|| invalid("invalid packed status shards"))?;
        if value.split(';').count() != SHARDS {
            return Err(invalid("expected sixteen status shards"));
        }
        // Validate the shared control once and fold each parsed shard directly
        // into the fixed snapshot. No temporary row buffer or control copies.
        let mut snapshot = Snapshot::checked_control(
            self.summary_schema_epoch,
            self.initialized,
            self.generation,
            self.rebuild_revision,
        )?;
        for (id, row) in value.split(';').enumerate() {
            // SQLite's JSON array preserves integer storage exactly and leaves
            // non-integer values unparsable. PostgreSQL retains its CSV form.
            let row = if row.starts_with('[') {
                row.strip_prefix('[')
                    .and_then(|row| row.strip_suffix(']'))
                    .ok_or_else(|| invalid("invalid packed status array"))?
            } else {
                row
            };
            let mut fields = row.split(',');
            let mut next = || {
                fields
                    .next()
                    .and_then(|value| value.parse::<i64>().ok())
                    .ok_or_else(|| invalid("invalid packed status integer"))
            };
            let shard_id = next()?;
            let counts = SummaryCounts {
                pending: next()?,
                awaiting_usd: next()?,
                ingested: next()?,
                usd_mask: next()?,
            };
            let revision = next()?;
            if fields.next().is_some() {
                return Err(invalid("unexpected packed status field"));
            }
            snapshot.add_shard(id, shard_id, counts, revision)?;
        }
        Ok(snapshot)
    }
}

#[cfg(test)]
mod packed_tests {
    use super::*;

    fn rows() -> Vec<SnapshotRow> {
        (0..SHARDS)
            .map(|id| SnapshotRow {
                summary_schema_epoch: 3,
                initialized: true,
                generation: 1,
                rebuild_revision: 2,
                shard_id: id as i64,
                pending_count: id as i64,
                awaiting_usd_count: 1,
                ingested_count: 2,
                usd_mask_sum: 3,
                mutation_revision: id as i64,
            })
            .collect()
    }
    fn wire(rows: &[SnapshotRow]) -> PackedSnapshotRow {
        PackedSnapshotRow {
            summary_schema_epoch: 3,
            initialized: true,
            generation: 1,
            rebuild_revision: 2,
            summary_shards: Some(
                rows.iter()
                    .map(|r| {
                        format!(
                            "{},{},{},{},{},{}",
                            r.shard_id,
                            r.pending_count,
                            r.awaiting_usd_count,
                            r.ingested_count,
                            r.usd_mask_sum,
                            r.mutation_revision
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(";"),
            ),
        }
    }
    #[test]
    fn packed_status_preserves_checked_counts_and_revision() {
        let rows = rows();
        let expected = Snapshot::decode(&rows).unwrap();
        let decoded = wire(&rows).decode().unwrap();
        assert_eq!(decoded.counts, expected.counts);
        assert_eq!(decoded.revision(), expected.revision());
        let mut arrays = wire(&rows);
        arrays.summary_shards = arrays.summary_shards.map(|value| {
            value
                .split(';')
                .map(|row| format!("[{row}]"))
                .collect::<Vec<_>>()
                .join(";")
        });
        let decoded = arrays.decode().unwrap();
        assert_eq!(decoded.counts, expected.counts);
        assert_eq!(decoded.revision(), expected.revision());
        for first in [
            "[0,0,1,2,3,0",
            "[[0,0,1,2,3,0]]",
            "[0,0.5,1,2,3,0]",
            "[0,\"0\",1,2,3,0]",
            "[0,null,1,2,3,0]",
        ] {
            let mut broken = wire(&rows);
            broken.summary_shards = broken.summary_shards.map(|value| {
                let (_, tail) = value.split_once(';').unwrap();
                format!("{first};{tail}")
            });
            assert!(broken.decode().is_err(), "{first}");
        }
        let mut maximum = rows;
        for row in &mut maximum {
            row.generation = i64::MAX;
            row.rebuild_revision = i64::MAX;
            row.mutation_revision = i64::MAX;
            row.pending_count = 0;
        }
        maximum[0].pending_count = i64::MAX;
        let mut packed = wire(&maximum);
        packed.generation = i64::MAX;
        packed.rebuild_revision = i64::MAX;
        let expected = Snapshot::decode(&maximum).unwrap();
        let actual = packed.decode().unwrap();
        assert_eq!(actual.counts, expected.counts);
        assert_eq!(actual.revision(), expected.revision());
        assert!(actual.revision().len() <= 448);
        assert!(packed.summary_shards.as_ref().unwrap().len() <= 2048);
    }
    #[test]
    fn packed_status_rejects_incomplete_malformed_or_inconsistent_data() {
        let rows = rows();
        for invalid_value in [
            None,
            Some(String::new()),
            Some("0".repeat(2049)),
            Some("0,0,0,0,0,0".to_owned()),
        ] {
            let mut packed = wire(&rows);
            packed.summary_shards = invalid_value;
            assert!(packed.decode().is_err());
        }
        for fault in [
            "missing",
            "extra",
            "identity",
            "last_identity",
            "negative",
            "awaiting_negative",
            "ingested_negative",
            "mask_negative",
            "revision_negative",
            "overflow",
            "awaiting_overflow",
            "ingested_overflow",
            "mask_overflow",
            "field",
            "integer",
            "epoch",
            "initialized",
            "generation",
            "rebuild",
        ] {
            let mut altered = rows.clone();
            match fault {
                "missing" => {
                    altered.pop();
                }
                "extra" => altered.push(altered[15].clone()),
                "identity" => altered[1].shard_id = 0,
                "last_identity" => altered[15].shard_id = 0,
                "negative" => altered[0].pending_count = -1,
                "awaiting_negative" => altered[0].awaiting_usd_count = -1,
                "ingested_negative" => altered[0].ingested_count = -1,
                "mask_negative" => altered[0].usd_mask_sum = -1,
                "revision_negative" => altered[0].mutation_revision = -1,
                "overflow" => altered[0].pending_count = i64::MAX,
                "awaiting_overflow" => altered[0].awaiting_usd_count = i64::MAX,
                "ingested_overflow" => altered[0].ingested_count = i64::MAX,
                "mask_overflow" => altered[0].usd_mask_sum = i64::MAX,
                _ => (),
            }
            let mut packed = wire(&altered);
            match fault {
                "field" => packed.summary_shards = packed.summary_shards.map(|v| format!("{v},0")),
                "integer" => {
                    packed.summary_shards = packed
                        .summary_shards
                        .map(|v| v.replacen("0,0,1", "0,9223372036854775808,1", 1))
                }
                "epoch" => packed.summary_schema_epoch = 2,
                "initialized" => packed.initialized = false,
                "generation" => packed.generation = 0,
                "rebuild" => packed.rebuild_revision = -1,
                _ => (),
            }
            assert!(packed.decode().is_err(), "{fault}");
        }
    }
}
