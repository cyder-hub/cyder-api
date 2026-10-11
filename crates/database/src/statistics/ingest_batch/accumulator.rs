//! Transaction-local exact deltas. Sources and marker ownership stay in the
//! connection cores; this layer only merges already validated storage rows.
use super::{Family, check_budget};
use crate::{
    error::PersistenceError,
    statistics::{ingest_budget, operations_projection, wide},
};
use diesel::{
    backend::DieselReserveSpecialization,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Nullable, Text},
};
use diesel_async::AsyncConnection;
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

const PAYLOAD_BUDGET: usize = 4 * 1024 * 1024;
tokio::task_local! {
    static ACTIVE: RefCell<Option<Accumulator>>;
    static FAMILY: Family;
}
fn integrity(message: &str) -> PersistenceError {
    operations_projection::integrity(message)
}
fn exhausted() -> PersistenceError {
    PersistenceError::StatisticsBatchBudgetExceeded
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::statistics) enum Value {
    Integer(i64),
    Text(String),
    OptionalInteger(Option<i64>),
}
impl Value {
    fn bytes(&self) -> usize {
        match self {
            Self::Text(v) => v.len(),
            _ => 8,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::statistics) enum Metadata {
    None,
    Quality {
        min: Option<i64>,
        max: Option<i64>,
    },
    Legacy {
        label: Option<String>,
        created: i64,
        updated: i64,
    },
    Personal {
        currency: String,
        labels: [String; 3],
        stamp: (i64, i64),
        created: i64,
        updated: i64,
    },
    Lifetime {
        updated: i64,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::statistics) struct Row {
    pub table: &'static str,
    pub keys: Vec<(&'static str, Value)>,
    pub counts: Vec<(Cow<'static, str>, i64)>,
    pub wide: Vec<(&'static str, u128)>,
    pub metadata: Metadata,
    subtract: bool,
}
impl Row {
    pub fn new(
        table: &'static str,
        keys: Vec<(&'static str, Value)>,
        counts: Vec<(&'static str, i64)>,
        wide: Vec<(&'static str, u128)>,
        metadata: Metadata,
    ) -> Result<Self, PersistenceError> {
        if counts.iter().any(|(_, value)| *value < 0) {
            return Err(integrity("negative additive contribution"));
        }
        Ok(Self {
            table,
            keys,
            counts: counts
                .into_iter()
                .map(|(name, value)| (Cow::Borrowed(name), value))
                .collect(),
            wide,
            metadata,
            subtract: false,
        })
    }
    pub fn withdrawal(mut self) -> Self {
        self.subtract = true;
        self
    }
    fn merge(&mut self, next: Self) -> Result<(), PersistenceError> {
        if self.subtract != next.subtract
            || self.table != next.table
            || self.keys != next.keys
            || self
                .counts
                .iter()
                .map(|v| &v.0)
                .ne(next.counts.iter().map(|v| &v.0))
            || self
                .wide
                .iter()
                .map(|v| &v.0)
                .ne(next.wide.iter().map(|v| &v.0))
        {
            return Err(integrity(
                "different contribution shapes share a storage key",
            ));
        }
        // Validate everything on a temporary row, including metadata, before
        // replacing the original. Failed arithmetic cannot leave partial sums.
        let mut merged = self.clone();
        for (current, incoming) in merged.counts.iter_mut().zip(next.counts) {
            current.1 = current
                .1
                .checked_add(incoming.1)
                .ok_or_else(|| integrity("signed additive overflow"))?;
        }
        for (current, incoming) in merged.wide.iter_mut().zip(next.wide) {
            current.1 = current
                .1
                .checked_add(incoming.1)
                .ok_or_else(|| integrity("wide additive overflow"))?;
        }
        match (&mut merged.metadata, next.metadata) {
            (Metadata::None, Metadata::None) => {}
            (
                Metadata::Quality { min, max },
                Metadata::Quality {
                    min: bmin,
                    max: bmax,
                },
            ) => {
                *min = min.iter().chain(bmin.iter()).copied().min();
                *max = max.iter().chain(bmax.iter()).copied().max();
            }
            (Metadata::Legacy { updated, .. }, Metadata::Legacy { updated: next, .. })
            | (Metadata::Lifetime { updated }, Metadata::Lifetime { updated: next }) => {
                *updated = next
            }
            (
                Metadata::Personal {
                    currency,
                    labels,
                    stamp,
                    updated,
                    ..
                },
                Metadata::Personal {
                    currency: bcur,
                    labels: blabels,
                    stamp: bstamp,
                    updated: bupdated,
                    ..
                },
            ) => {
                if !bcur.is_empty() {
                    if currency.is_empty() {
                        *currency = bcur;
                    } else if *currency != bcur {
                        *currency = "MIXED".into();
                    }
                }
                if bstamp > *stamp {
                    *stamp = bstamp;
                    *labels = blabels;
                }
                *updated = bupdated;
            }
            _ => return Err(integrity("different contribution metadata")),
        }
        *self = merged;
        Ok(())
    }
    fn bytes(&self) -> usize {
        let numeric = (self.counts.len() + 8 * self.wide.len()) * 8;
        let meta = match &self.metadata {
            Metadata::None => 0,
            Metadata::Quality { .. } => 32,
            Metadata::Legacy { label, .. } => 16 + label.as_ref().map_or(0, String::len),
            Metadata::Personal {
                currency, labels, ..
            } => 32 + currency.len() + labels.iter().map(String::len).sum::<usize>(),
            Metadata::Lifetime { .. } => 8,
        };
        self.table.len()
            + self
                .keys
                .iter()
                .map(|(k, v)| k.len() + v.bytes())
                .sum::<usize>()
            + self.counts.iter().map(|v| v.0.len()).sum::<usize>()
            + self.wide.iter().map(|v| v.0.len() * 8 + 16).sum::<usize>()
            + numeric
            + meta
            + 512
    }
    pub async fn apply<C>(self, conn: &mut C) -> Result<(), PersistenceError>
    where
        C: AsyncConnection + Send,
        C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
        i64: ToSql<BigInt, C::Backend>,
        String: ToSql<Text, C::Backend>,
        Option<i64>: ToSql<Nullable<BigInt>, C::Backend>,
    {
        check_budget()?;
        if stage(&self)? {
            return Ok(());
        }
        self.write(conn).await
    }
    async fn write<C>(&self, conn: &mut C) -> Result<(), PersistenceError>
    where
        C: AsyncConnection + Send,
        C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
        i64: ToSql<BigInt, C::Backend>,
        String: ToSql<Text, C::Backend>,
        Option<i64>: ToSql<Nullable<BigInt>, C::Backend>,
    {
        super::writer::write(conn, std::slice::from_ref(self), true).await
    }
    pub(super) fn encode(&self) -> Result<(String, Vec<(String, Value)>), PersistenceError> {
        check_budget()?;
        let table = &self.table;
        let fields = self.fields();
        let operator = if self.subtract { "-" } else { "+" };
        let mut updates = self
            .counts
            .iter()
            .map(|(name, _)| format!("{name}={table}.{name}{operator}EXCLUDED.{name}"))
            .collect::<Vec<_>>();
        for (prefix, _) in &self.wide {
            let nonzero = (0..8)
                .map(|i| format!("EXCLUDED.{prefix}_{i}<>0"))
                .collect::<Vec<_>>()
                .join(" OR ");
            for assignment in wide::update_columns(table, prefix, self.subtract) {
                let (column, expression) = assignment.split_once('=').expect("wide assignment");
                updates.push(format!(
                    "{column}=CASE WHEN {nonzero} THEN {expression} ELSE {table}.{column} END"
                ));
            }
        }
        match &self.metadata {
            Metadata::Quality { .. } => {
                for (name, comparison) in [("min_ms", "<"), ("max_ms", ">")] {
                    updates.push(format!("{name}=CASE WHEN {table}.{name} IS NULL THEN EXCLUDED.{name} WHEN EXCLUDED.{name} IS NULL THEN {table}.{name} WHEN EXCLUDED.{name}{comparison}{table}.{name} THEN EXCLUDED.{name} ELSE {table}.{name} END"));
                }
            }
            Metadata::Legacy { .. } => updates.push("updated_at=EXCLUDED.updated_at".into()),
            Metadata::Personal { .. } => {
                let latest = format!(
                    "EXCLUDED.label_received_at>{table}.label_received_at OR (EXCLUDED.label_received_at={table}.label_received_at AND EXCLUDED.label_request_record_id>{table}.label_request_record_id)"
                );
                for name in [
                    "primary_label",
                    "logical_label",
                    "key_label",
                    "label_received_at",
                    "label_request_record_id",
                ] {
                    updates.push(format!(
                        "{name}=CASE WHEN {latest} THEN EXCLUDED.{name} ELSE {table}.{name} END"
                    ));
                }
                updates.push(format!("wallet_currency=CASE WHEN {table}.wallet_currency<>'' AND EXCLUDED.wallet_currency<>'' AND {table}.wallet_currency<>EXCLUDED.wallet_currency THEN 'MIXED' WHEN {table}.wallet_currency='' THEN EXCLUDED.wallet_currency ELSE {table}.wallet_currency END"));
                updates.push("updated_at=EXCLUDED.updated_at".into());
            }
            Metadata::None | Metadata::Lifetime { .. } => {}
        }
        let sql = if matches!(self.metadata, Metadata::Lifetime { .. }) {
            let updates = self
                .counts
                .iter()
                .enumerate()
                .map(|(i, (name, _))| format!("{name}={name}+${}", i + 1))
                .chain(std::iter::once(format!(
                    "updated_at=${}",
                    self.counts.len() + 1
                )))
                .collect::<Vec<_>>()
                .join(",");
            format!("UPDATE {table} SET {updates} WHERE id=${}", fields.len())
        } else {
            let columns = fields
                .iter()
                .map(|v| v.0.as_str())
                .collect::<Vec<_>>()
                .join(",");
            let slots = (1..=fields.len())
                .map(|i| format!("${i}"))
                .collect::<Vec<_>>()
                .join(",");
            let conflict = self.keys.iter().map(|v| v.0).collect::<Vec<_>>().join(",");
            let predicate = if self.subtract {
                let keys = self
                    .keys
                    .iter()
                    .enumerate()
                    .map(|(i, (name, _))| format!("{name}=${}", i + 1))
                    .collect::<Vec<_>>()
                    .join(" AND ");
                format!("EXISTS(SELECT 1 FROM {table} WHERE {keys})")
            } else {
                "1=1".into()
            };
            format!(
                "INSERT INTO {table}({columns}) SELECT {slots} WHERE {predicate} ON CONFLICT({conflict}) DO UPDATE SET {}",
                updates.join(",")
            )
        };
        Ok((sql, fields))
    }
    pub(super) fn fields(&self) -> Vec<(String, Value)> {
        let mut fields = self
            .keys
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect::<Vec<_>>();
        fields.extend(
            self.counts
                .iter()
                .map(|(name, v)| (name.as_ref().to_owned(), Value::Integer(*v))),
        );
        for (prefix, v) in &self.wide {
            fields.extend(
                wide::limbs(*v)
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| (format!("{prefix}_{i}"), Value::Integer(v))),
            );
        }
        let mut push = |name: &str, value: Value| fields.push((name.into(), value));
        match &self.metadata {
            Metadata::None => {}
            Metadata::Quality { min, max } => {
                push("definition_version", Value::Integer(1));
                push("histogram_version", Value::Integer(1));
                push("min_ms", Value::OptionalInteger(*min));
                push("max_ms", Value::OptionalInteger(*max));
            }
            Metadata::Legacy {
                label,
                created,
                updated,
            } => {
                if let Some(label) = label {
                    push("scope_label", Value::Text(label.clone()));
                }
                push("created_at", Value::Integer(*created));
                push("updated_at", Value::Integer(*updated));
            }
            Metadata::Personal {
                currency,
                labels,
                stamp,
                created,
                updated,
            } => {
                push("wallet_currency", Value::Text(currency.clone()));
                for (name, label) in ["primary_label", "logical_label", "key_label"]
                    .into_iter()
                    .zip(labels)
                {
                    push(name, Value::Text(label.clone()));
                }
                push("label_received_at", Value::Integer(stamp.0));
                push("label_request_record_id", Value::Integer(stamp.1));
                push("created_at", Value::Integer(*created));
                push("updated_at", Value::Integer(*updated));
            }
            Metadata::Lifetime { updated } => push("updated_at", Value::Integer(*updated)),
        }
        if self.lifetime_row() {
            // SQLite $name binds follow first appearance, so lifetime's WHERE
            // key follows the SET operands on both supported backends.
            fields.rotate_left(self.keys.len());
        }
        fields
    }
    pub(super) fn same_shape(&self, next: &Self) -> bool {
        self.table == next.table
            && self.subtract == next.subtract
            && self
                .keys
                .iter()
                .map(|(n, v)| (n, std::mem::discriminant(v)))
                .eq(next
                    .keys
                    .iter()
                    .map(|(n, v)| (n, std::mem::discriminant(v))))
            && self
                .counts
                .iter()
                .map(|(n, _)| n)
                .eq(next.counts.iter().map(|(n, _)| n))
            && self
                .wide
                .iter()
                .map(|(n, _)| n)
                .eq(next.wide.iter().map(|(n, _)| n))
            && std::mem::discriminant(&self.metadata) == std::mem::discriminant(&next.metadata)
            && match (&self.metadata, &next.metadata) {
                (Metadata::Legacy { label: a, .. }, Metadata::Legacy { label: b, .. }) => {
                    a.is_some() == b.is_some()
                }
                _ => true,
            }
    }
    pub(super) fn subtracts(&self) -> bool {
        self.subtract
    }
    pub(super) fn payload_hint(&self) -> usize {
        self.bytes()
    }
    pub(super) fn lifetime_row(&self) -> bool {
        matches!(self.metadata, Metadata::Lifetime { .. })
    }
}

/// Each label has the stamp at which it became effective. The key's final
/// watermark alone cannot decide whether an earlier non-NULL label may replace
/// an already persisted label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::statistics) struct KeyLabels {
    pub watermark: (i64, i64),
    pub candidates: [Option<(String, (i64, i64))>; 6],
}
impl KeyLabels {
    fn bytes(&self, hash: &str) -> usize {
        hash.len()
            + 128
            + self
                .candidates
                .iter()
                .flatten()
                .map(|v| v.0.len())
                .sum::<usize>()
    }
    pub fn first(labels: &[Option<String>; 6], stamp: (i64, i64)) -> Self {
        Self {
            watermark: stamp,
            candidates: std::array::from_fn(|i| labels[i].as_ref().map(|v| (v.clone(), stamp))),
        }
    }
    pub fn observe(&mut self, labels: &[Option<String>; 6], stamp: (i64, i64)) {
        if stamp > self.watermark {
            for (candidate, value) in self.candidates.iter_mut().zip(labels) {
                if let Some(value) = value {
                    *candidate = Some((value.clone(), stamp));
                }
            }
            self.watermark = stamp;
        }
    }
    pub fn apply_to(&self, labels: &mut [Option<String>; 6], stamp: &mut (i64, i64)) {
        for (label, candidate) in labels.iter_mut().zip(&self.candidates) {
            if let Some((value, at)) = candidate {
                if *at > *stamp {
                    *label = Some(value.clone());
                }
            }
        }
        *stamp = (*stamp).max(self.watermark);
    }
}
#[derive(Clone)]
pub(super) struct KeyContribution {
    pub numbers: [i64; 12],
    pub text: [String; 12],
    pub labels: KeyLabels,
    pub updated: i64,
}
impl KeyContribution {
    fn bytes(&self, hash: &str) -> usize {
        512 + 12 * 8
            + self.text.iter().map(String::len).sum::<usize>()
            + self.labels.bytes(hash)
            + 24
    }
}
#[derive(Default)]
struct Accumulator {
    rows: BTreeMap<(&'static str, Vec<(&'static str, Value)>), Row>,
    withdrawals: BTreeMap<(&'static str, Vec<(&'static str, Value)>), Row>,
    keys: BTreeMap<String, KeyContribution>,
    requests: BTreeSet<i64>,
    expanded_rows: usize,
    payload: usize,
    single: bool,
    row_limit: usize,
    collection: bool,
}
pub(in crate::statistics) async fn scope<T>(
    enabled: bool,
    requests: usize,
    row_limit: usize,
    collection: bool,
    operation: impl std::future::Future<Output = T>,
) -> T {
    ACTIVE
        .scope(
            RefCell::new(enabled.then(|| Accumulator {
                single: requests == 1,
                collection,
                row_limit: if requests == 1 {
                    ingest_budget::MAX_BATCH_EXPANDED_ROWS
                } else {
                    row_limit
                },
                ..Default::default()
            })),
            operation,
        )
        .await
}
pub(super) async fn family<T>(
    family: Family,
    operation: impl std::future::Future<Output = T>,
) -> T {
    FAMILY.scope(family, operation).await
}
fn enabled() -> bool {
    FAMILY.try_with(|_| true).unwrap_or(false)
}
fn stage(row: &Row) -> Result<bool, PersistenceError> {
    if !enabled() {
        return Ok(false);
    }
    ACTIVE
        .try_with(|active| {
            let mut active = active.borrow_mut();
            let Some(acc) = active.as_mut() else {
                return Ok(false);
            };
            let incoming = row.bytes();
            if !acc.single
                && acc
                    .payload
                    .checked_add(incoming)
                    .is_none_or(|n| n > PAYLOAD_BUDGET)
            {
                return Err(exhausted());
            }
            let key = (row.table, row.keys.clone());
            let rows = if row.subtract {
                &mut acc.withdrawals
            } else {
                &mut acc.rows
            };
            let old = rows.get(&key).map_or(0, Row::bytes);
            if let Some(current) = rows.get_mut(&key) {
                current.merge(row.clone())?;
            } else {
                rows.insert(key.clone(), row.clone());
            }
            let size = rows[&key].bytes();
            acc.payload = acc
                .payload
                .checked_sub(old)
                .and_then(|n| n.checked_add(size))
                .ok_or_else(exhausted)?;
            Ok(true)
        })
        .unwrap_or(Ok(false))
}
pub(in crate::statistics) fn stage_key(
    hash: &str,
    numbers: &[i64; 12],
    text: &[String; 12],
    labels: &[Option<String>; 6],
    stamp: (i64, i64),
    updated: i64,
) -> Result<bool, PersistenceError> {
    ACTIVE
        .try_with(|active| {
            let mut active = active.borrow_mut();
            let Some(acc) = active.as_mut() else {
                return Ok(false);
            };
            let incoming = text
                .iter()
                .chain(labels.iter().flatten())
                .try_fold(hash.len() + 768, |n, s| {
                    n.checked_add(s.len()).ok_or_else(exhausted)
                })?;
            if !acc.single
                && acc
                    .payload
                    .checked_add(incoming)
                    .is_none_or(|n| n > PAYLOAD_BUDGET)
            {
                return Err(exhausted());
            }
            let old = acc.keys.get(hash).map_or(0, |key| key.bytes(hash));
            if let Some(current) = acc.keys.get_mut(hash) {
                if &current.numbers != numbers || &current.text != text {
                    return Err(integrity("different dictionary identities share a hash"));
                }
                current.labels.observe(labels, stamp);
                current.updated = updated;
            } else {
                acc.keys.insert(
                    hash.into(),
                    KeyContribution {
                        numbers: *numbers,
                        text: text.clone(),
                        labels: KeyLabels::first(labels, stamp),
                        updated,
                    },
                );
            }
            let size = acc.keys[hash].bytes(hash);
            acc.payload = acc
                .payload
                .checked_sub(old)
                .and_then(|n| n.checked_add(size))
                .ok_or_else(exhausted)?;
            Ok(true)
        })
        .unwrap_or(Ok(false))
}

fn expansion_bound(components: usize, quantities: usize) -> usize {
    let prepared = 2 * (3 + 24 * components);
    let storage = if components <= 1 {
        4
    } else {
        2 + 2 * (1 + 15 * components)
    };
    let metrics = storage * (3 + quantities + 4 * (1 + components)) + 20;
    let legacy = 2 * (1 + 2 * components) + 2 * 3 * components * 5 + 15;
    prepared + metrics + legacy
}

/// Size an obviously oversized multi-request graph before any key/marker
/// write. Only a scalar prefix hint leaves the transaction; every child loads
/// and checks its own sources again. The forecast accounts for wide money rows separately from the
/// narrower quantity rows; source text is measured separately. It is only an
/// early split heuristic, never a replacement for the actual payload guard
/// by stage(), and a legal oversized single always keeps its original path.
pub(super) fn preflight(
    sources: &[operations_projection::OperationsProjectionSource],
) -> Result<Option<usize>, PersistenceError> {
    ACTIVE
        .try_with(|active| {
            let active = active.borrow();
            let Some(acc) = active.as_ref().filter(|acc| !acc.single) else {
                return Ok(None);
            };
            let mut payload = 0usize;
            for (prefix, source) in sources.iter().enumerate() {
                let c = source.request.components().len();
                let q = source
                    .request
                    .components()
                    .iter()
                    .map(|c| c.usage().quantities.len())
                    .sum::<usize>();
                let dimensions = source.request.dimensions();
                let names = [
                    dimensions.user.as_ref().and_then(|v| v.name.as_ref()),
                    dimensions.api_key.as_ref().and_then(|v| v.name.as_ref()),
                    dimensions
                        .logical_model
                        .as_ref()
                        .and_then(|v| v.name.as_ref()),
                ]
                .into_iter()
                .chain(source.request.components().iter().flat_map(|c| {
                    let identity = c.identity();
                    [
                        identity.model.as_ref().and_then(|v| v.name.as_ref()),
                        identity.provider.as_ref().and_then(|v| v.name.as_ref()),
                    ]
                }));
                let text = names.flatten().try_fold(0usize, |sum, value| {
                    sum.checked_add(value.len()).ok_or_else(exhausted)
                })?;
                let storage = if c <= 1 { 4 } else { 2 + 2 * (1 + 15 * c) };
                let per_key = q
                    .checked_mul(512)
                    .and_then(|n| {
                        2usize
                            .checked_mul(1 + c)
                            .and_then(|money| money.checked_mul(1536))
                            .and_then(|money| n.checked_add(money))
                    })
                    .and_then(|n| n.checked_add(2048))
                    .and_then(|n| text.checked_mul(2).and_then(|text| n.checked_add(text)))
                    .ok_or_else(exhausted)?;
                let legacy = 2 * (1 + 2 * c) + 2 * 3 * c * 5 + 15;
                let forecast = storage
                    .checked_mul(per_key)
                    .and_then(|n| {
                        legacy
                            .checked_mul(1024)
                            .and_then(|legacy| n.checked_add(legacy))
                    })
                    .ok_or_else(exhausted)?;
                payload = payload.checked_add(forecast).ok_or_else(exhausted)?;
                if payload > PAYLOAD_BUDGET
                    || acc
                        .payload
                        .checked_add(payload)
                        .is_none_or(|n| n > PAYLOAD_BUDGET)
                {
                    return Ok(Some(prefix.max(1)));
                }
            }
            Ok(None)
        })
        .unwrap_or(Ok(None))
}

pub(in crate::statistics) fn reserve(
    source: &operations_projection::OperationsProjectionSource,
) -> Result<(), PersistenceError> {
    ACTIVE
        .try_with(|active| {
            let mut active = active.borrow_mut();
            let Some(acc) = active.as_mut() else {
                return Ok(());
            };
            let id = source.request.dimensions().request_record_id;
            if acc.requests.contains(&id) {
                return Ok(());
            }
            let c = source.request.components().len();
            let q = source
                .request
                .components()
                .iter()
                .map(|c| c.usage().quantities.len())
                .sum::<usize>();
            let prepared = 2 * (3 + 24 * c);
            let next = acc
                .expanded_rows
                .checked_add(expansion_bound(c, q))
                .ok_or_else(exhausted)?;
            if next > acc.row_limit {
                return Err(exhausted());
            }
            // Measure source strings before any selector or metric graph is built.
            // Actual aggregate row payload is checked before cloning in stage.
            let dimensions = source.request.dimensions();
            let names = [
                dimensions.user.as_ref().and_then(|v| v.name.as_ref()),
                dimensions.api_key.as_ref().and_then(|v| v.name.as_ref()),
                dimensions
                    .logical_model
                    .as_ref()
                    .and_then(|v| v.name.as_ref()),
            ]
            .into_iter()
            .chain(source.request.components().iter().flat_map(|c| {
                let c = c.identity();
                [
                    c.model.as_ref().and_then(|v| v.name.as_ref()),
                    c.provider.as_ref().and_then(|v| v.name.as_ref()),
                ]
            }));
            let label_bytes = names.flatten().try_fold(0usize, |total, name| {
                total.checked_add(name.len()).ok_or_else(exhausted)
            })?;
            let allocation = prepared
                .checked_mul(2 * label_bytes + 256 + q * 128)
                .ok_or_else(exhausted)?;
            if !acc.single
                && acc
                    .payload
                    .checked_add(allocation)
                    .is_none_or(|n| n > PAYLOAD_BUDGET)
            {
                return Err(exhausted());
            }
            acc.expanded_rows = next;
            acc.requests.insert(id);
            Ok(())
        })
        .unwrap_or(Ok(()))
}
pub(in crate::statistics) async fn flush<C>(conn: &mut C) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    Option<i64>: ToSql<Nullable<BigInt>, C::Backend>,
{
    let rows = ACTIVE
        .try_with(|active| active.borrow_mut().take())
        .ok()
        .flatten();
    if let Some(acc) = rows {
        super::writer::write_keys(conn, &acc.keys, acc.collection).await?;
        // Withdrawal and addition maps are never netted. Missing rows and
        // borrow fail before an addition can cover an invalid old contribution.
        let mut withdrawals = acc.withdrawals.into_values().collect::<Vec<_>>();
        withdrawals.sort_by_key(storage_order);
        super::writer::write(conn, &withdrawals, acc.collection).await?;
        let mut rows = acc.rows.into_values().collect::<Vec<_>>();
        // Dictionary rows now precede every numeric/FK projection. Histogram
        // rows continue to follow their quality summary.
        rows.sort_by_key(storage_order);
        super::writer::write(conn, &rows, acc.collection).await?;
    }
    Ok(())
}

fn storage_order(row: &Row) -> u8 {
    match row.table {
        // Every money phase precedes personal/request/usage writes, including
        // calls with additions only. Keep minute/day in the same lock order.
        "statistics_operations_money" => 0,
        "statistics_money_minute" => 1,
        "statistics_money_day" => 2,
        "statistics_operations_quality" => 3,
        "statistics_operations_histogram" => 4,
        "statistics_operations_request" => 5,
        "statistics_operations_usage" => 6,
        "statistics_operations_quantity" => 7,
        "statistics_self_minute" => 8,
        "statistics_self_day" => 9,
        "statistics_request_minute" => 10,
        "statistics_request_day" => 11,
        "statistics_usage_minute" => 12,
        "statistics_usage_day" => 13,
        "statistics_lifetime" => 14,
        _ => 15,
    }
}

pub(in crate::statistics) async fn lifetime<C>(
    conn: &mut C,
    values: [i64; 11],
    now: i64,
) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    Option<i64>: ToSql<Nullable<BigInt>, C::Backend>,
{
    const COLUMNS: [&str; 11] = [
        "request_count",
        "success_count",
        "error_count",
        "cancelled_count",
        "uncached_input_sum",
        "cache_write_input_sum",
        "cache_read_input_sum",
        "output_sum",
        "cache_ratio_read_sum",
        "cache_ratio_input_sum",
        "cache_ratio_valid_count",
    ];
    Row::new(
        "statistics_lifetime",
        vec![("id", Value::Integer(1))],
        COLUMNS.into_iter().zip(values).collect(),
        vec![],
        Metadata::Lifetime { updated: now },
    )?
    .apply(conn)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(count: i64, value: u128) -> Row {
        Row::new(
            "statistics_operations_usage",
            vec![("row_key", Value::Text("same".into()))],
            vec![("known_count", count)],
            vec![("sum", value)],
            Metadata::None,
        )
        .unwrap()
    }
    #[test]
    fn expansion_reservation_preserves_the_derived_single_request_bound() {
        use cyder_domain::usage::v2::{MAX_QUANTITIES_PER_COMPONENT, MAX_USAGE_COMPONENTS};
        assert_eq!(
            expansion_bound(
                MAX_USAGE_COMPONENTS,
                MAX_USAGE_COMPONENTS * MAX_QUANTITIES_PER_COMPONENT
            ),
            ingest_budget::MAX_SINGLE_REQUEST_EXPANDED_ROWS
        );
        for components in 0..=MAX_USAGE_COMPONENTS {
            for quantities in 0..=components * MAX_QUANTITIES_PER_COMPONENT {
                assert!(
                    expansion_bound(components, quantities)
                        <= ingest_budget::MAX_SINGLE_REQUEST_EXPANDED_ROWS
                );
            }
        }
    }
    #[test]
    fn exact_wide_carry_and_signed_failures_do_not_partially_merge() {
        let mut row = sample(1, (1u128 << 100) + 65535);
        row.merge(sample(2, 1)).unwrap();
        assert_eq!(row.counts[0].1, 3);
        assert_eq!(row.wide[0].1, (1u128 << 100) + 65536);
        let mut full = sample(1, u128::MAX);
        let before = full.clone();
        assert!(full.merge(sample(2, 1)).is_err());
        assert_eq!(full, before);
        let mut full = sample(i64::MAX, 0);
        let before = full.clone();
        assert!(full.merge(sample(1, 100)).is_err());
        assert_eq!(full, before);
        assert!(
            Row::new(
                "statistics_operations_usage",
                vec![],
                vec![("known_count", -1)],
                vec![],
                Metadata::None
            )
            .is_err()
        );
    }
    #[tokio::test]
    async fn withdrawals_never_net_against_additions() {
        scope(
            true,
            2,
            ingest_budget::MAX_BATCH_EXPANDED_ROWS,
            true,
            async {
                family(Family::ValuationUsd, async {
                    assert!(stage(&sample(3, u128::MAX).withdrawal()).unwrap());
                    assert!(stage(&sample(5, 1)).unwrap());
                    ACTIVE.with(|active| {
                        let active = active.borrow();
                        let acc = active.as_ref().unwrap();
                        assert_eq!(acc.withdrawals.len(), 1);
                        assert_eq!(acc.rows.len(), 1);
                        assert_eq!(
                            acc.withdrawals.values().next().unwrap().wide[0].1,
                            u128::MAX
                        );
                        assert_eq!(acc.rows.values().next().unwrap().wide[0].1, 1);
                    });
                    let before =
                        ACTIVE.with(|active| active.borrow().as_ref().unwrap().withdrawals.clone());
                    assert!(stage(&sample(1, 1).withdrawal()).is_err());
                    ACTIVE.with(|active| {
                        assert_eq!(active.borrow().as_ref().unwrap().withdrawals, before)
                    });
                })
                .await;
            },
        )
        .await;
    }
    #[test]
    fn quality_extrema_and_missing_samples_stay_separate() {
        let make = |known, missing, na, sum, min, max| {
            Row::new(
                "statistics_operations_quality",
                vec![
                    ("row_key", Value::Text("same".into())),
                    ("metric", Value::Text("TTFT".into())),
                ],
                vec![
                    ("sample_count", known),
                    ("missing_count", missing),
                    ("na_count", na),
                ],
                vec![("sum_ms", sum)],
                Metadata::Quality { min, max },
            )
            .unwrap()
        };
        let mut row = make(0, 1, 1, 0, None, None);
        row.merge(make(2, 0, 0, 25, Some(5), Some(20))).unwrap();
        assert_eq!(
            row.counts.iter().map(|v| v.1).collect::<Vec<_>>(),
            vec![2, 1, 1]
        );
        assert_eq!(row.wide[0].1, 25);
        assert_eq!(
            row.metadata,
            Metadata::Quality {
                min: Some(5),
                max: Some(20)
            }
        );
        let before = row.clone();
        let mut other = make(1, 0, 0, 1, Some(1), Some(1));
        other.keys[1].1 = Value::Text("TOTAL_DURATION".into());
        assert!(row.merge(other).is_err());
        assert_eq!(row, before);
    }
    #[test]
    fn independent_label_candidates_respect_persisted_watermark_and_input_order() {
        let first = [Some("too old".into()), None, None, None, None, None];
        let newer = [
            Some("effective".into()),
            None,
            Some("model".into()),
            None,
            None,
            None,
        ];
        let mut row = KeyLabels::first(&first, (10, 10));
        row.observe(&newer, (20, 20));
        row.observe(&[None, None, None, None, None, None], (21, 21));
        row.observe(&std::array::from_fn(|_| Some("ignored".into())), (19, 99));
        assert_eq!(row.watermark, (21, 21));
        assert_eq!(row.candidates[0], Some(("effective".into(), (20, 20))));
        for baseline in [(0, 0), (15, 99), (20, 20), (21, 21), (25, 25)] {
            let mut actual = std::array::from_fn(|_| Some("stored".into()));
            let mut stamp = baseline;
            row.apply_to(&mut actual, &mut stamp);
            let expected = if baseline < (20, 20) {
                "effective"
            } else {
                "stored"
            };
            assert_eq!(actual[0].as_deref(), Some(expected));
            assert_eq!(actual[1].as_deref(), Some("stored"));
            assert_eq!(stamp, baseline.max((21, 21)));
        }
        // A lower record arriving after a NULL higher record is ignored,
        // even though its non-NULL label would look attractive in an unordered fold.
        let mut row = KeyLabels::first(&[None, None, None, None, None, None], (30, 1));
        row.observe(&newer, (29, 999));
        assert!(row.candidates.iter().all(Option::is_none));
    }
    #[test]
    fn legacy_insert_labels_and_personal_full_replacement_keep_their_rules() {
        let mut legacy = sample(1, 0);
        legacy.metadata = Metadata::Legacy {
            label: Some("first".into()),
            created: 10,
            updated: 10,
        };
        let mut next = sample(2, 0);
        next.metadata = Metadata::Legacy {
            label: Some("later".into()),
            created: 11,
            updated: 9,
        };
        legacy.merge(next).unwrap();
        assert_eq!(
            legacy.metadata,
            Metadata::Legacy {
                label: Some("first".into()),
                created: 10,
                updated: 9
            }
        );
        let mut personal = sample(1, 0);
        personal.metadata = Metadata::Personal {
            currency: "USD".into(),
            labels: ["old".into(), "old".into(), "old".into()],
            stamp: (10, 10),
            created: 1,
            updated: 10,
        };
        let mut next = sample(1, 0);
        next.metadata = Metadata::Personal {
            currency: "EUR".into(),
            labels: ["".into(), "new".into(), "new".into()],
            stamp: (11, 11),
            created: 2,
            updated: 9,
        };
        personal.merge(next).unwrap();
        assert_eq!(
            personal.metadata,
            Metadata::Personal {
                currency: "MIXED".into(),
                labels: ["".into(), "new".into(), "new".into()],
                stamp: (11, 11),
                created: 1,
                updated: 9
            }
        );
    }
}
