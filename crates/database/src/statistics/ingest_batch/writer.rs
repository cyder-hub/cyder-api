//! Collection SQL is bounded by its actual text/typed bind payload. Power-of-two
//! widths keep dynamic prepared identities finite; values never enter SQL.
use super::{
    accumulator::{KeyContribution, Row, Value},
    check_budget,
};
use crate::{
    error::PersistenceError,
    statistics::operations_projection::{integrity, statement::Statement},
};
use diesel::{
    backend::DieselReserveSpecialization,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Nullable, Text},
};
use diesel_async::{AsyncConnection, RunQueryDsl};
use std::collections::{BTreeMap, BTreeSet};
const MAX_BINDS: usize = 900;
const MAX_ROWS: usize = 256;
const MAX_PAYLOAD: usize = 256 * 1024;
fn bind_bytes(value: &Value) -> usize {
    // Typed metadata and length/null framing are included. Text is actual UTF-8.
    8 + match value {
        Value::Integer(_) => 8,
        Value::OptionalInteger(_) => 9,
        Value::Text(s) => 4 + s.len(),
    }
}
fn width(limit: usize) -> usize {
    1usize << (usize::BITS - 1 - limit.max(1).leading_zeros())
}
fn sql_for(
    row: &Row,
    template: &str,
    fields: usize,
    count: usize,
) -> Result<String, PersistenceError> {
    if count == 1 {
        return Ok(template.into());
    }
    let (prefix, _) = template
        .split_once(" SELECT ")
        .ok_or_else(|| integrity("collection requires insert/select"))?;
    let tail = template
        .rsplit_once(" ON CONFLICT")
        .ok_or_else(|| integrity("collection conflict clause missing"))?
        .1;
    let mut selects = Vec::with_capacity(count);
    for index in 0..count {
        let offset = index * fields;
        let slots = (1..=fields)
            .map(|i| format!("${}", offset + i))
            .collect::<Vec<_>>()
            .join(",");
        let predicate = if row.subtracts() {
            let keys = row
                .keys
                .iter()
                .enumerate()
                .map(|(i, (name, _))| format!("{name}=${}", offset + i + 1))
                .collect::<Vec<_>>()
                .join(" AND ");
            format!("EXISTS(SELECT 1 FROM {} WHERE {keys})", row.table)
        } else {
            "1=1".into()
        };
        selects.push(format!("SELECT {slots} WHERE {predicate}"));
    }
    Ok(format!(
        "{prefix} {} ON CONFLICT{tail}",
        selects.join(" UNION ALL ")
    ))
}
pub(super) async fn write<C>(
    conn: &mut C,
    rows: &[Row],
    collection: bool,
) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    Option<i64>: ToSql<Nullable<BigInt>, C::Backend>,
{
    let mut seen = BTreeSet::new();
    for row in rows {
        if !seen.insert((&row.table, &row.keys)) {
            return Err(integrity("duplicate collection conflict key"));
        }
    }
    let mut offset = 0;
    while offset < rows.len() {
        check_budget()?;
        let row = &rows[offset];
        let (template, first_fields) = row.encode()?;
        let fields = first_fields.len();
        drop(first_fields);
        if fields == 0 || fields > MAX_BINDS {
            return Err(integrity("single contribution bind limit"));
        }
        let limit = if collection && !row.lifetime_row() {
            (MAX_BINDS / fields).min(MAX_ROWS)
        } else {
            1
        };
        let mut available = 1;
        let mut hint = template.len().saturating_add(row.payload_hint());
        while available < limit && offset + available < rows.len() {
            let next = &rows[offset + available];
            if next.table != row.table || next.lifetime_row() {
                break;
            }
            let estimate = hint
                .checked_add(next.payload_hint())
                .ok_or_else(|| integrity("collection payload overflow"))?;
            if estimate > MAX_PAYLOAD {
                break;
            }
            if !row.same_shape(next) {
                break;
            }
            hint = estimate;
            available += 1;
        }
        let mut count = width(available);
        let (sql, binds) = loop {
            let sql = sql_for(row, &template, fields, count)?;
            let mut binds = Vec::with_capacity(fields * count);
            for next in &rows[offset..offset + count] {
                binds.extend(next.fields().into_iter().map(|(_, v)| v));
            }
            let bytes = binds
                .iter()
                .try_fold(sql.len(), |n, v| n.checked_add(bind_bytes(v)))
                .ok_or_else(|| integrity("encoded statement payload overflow"))?;
            if bytes <= MAX_PAYLOAD || count == 1 {
                break (sql, binds);
            }
            count /= 2;
        };
        #[cfg(any(test, feature = "test-support"))]
        crate::runtime::measurement::measure_collection(
            count,
            binds.len(),
            sql.len() + binds.iter().map(bind_bytes).sum::<usize>(),
            false,
        );
        let mut statement = Statement::<C::Backend>::new(sql);
        for value in binds {
            statement = match value {
                Value::Integer(v) => statement.bind::<BigInt, _>(v),
                Value::Text(v) => statement.bind::<Text, _>(v),
                Value::OptionalInteger(v) => statement.bind::<Nullable<BigInt>, _>(v),
            };
        }
        let changed = statement
            .execute(conn)
            .await
            .map_err(PersistenceError::from)?;
        if !row.lifetime_row() && changed != count {
            return Err(integrity("prior family contribution is missing"));
        }
        offset += count;
    }
    Ok(())
}
fn key_sql(count: usize) -> String {
    use crate::statistics::operations_projection::storage::{KEY_NUMERIC, KEY_TEXT, LABELS};
    let target = ["row_key"]
        .into_iter()
        .chain(KEY_NUMERIC)
        .chain(KEY_TEXT)
        .chain(LABELS)
        .chain(["label_received_at", "label_record_id", "updated_at"])
        .collect::<Vec<_>>();
    let candidate_columns = (0..6)
        .flat_map(|i| [format!("candidate_time_{i}"), format!("candidate_id_{i}")])
        .collect::<Vec<_>>();
    let incoming = target
        .iter()
        .map(|s| s.to_string())
        .chain(candidate_columns)
        .collect::<Vec<_>>();
    let values = (0..count)
        .map(|row| {
            format!(
                "({})",
                (1..=46)
                    .map(|i| format!("${}", row * 46 + i))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let table = "statistics_operations_key";
    let latest = format!(
        "EXCLUDED.label_received_at>{table}.label_received_at OR (EXCLUDED.label_received_at={table}.label_received_at AND EXCLUDED.label_record_id>{table}.label_record_id)"
    );
    let mut updates=LABELS.iter().enumerate().map(|(i,name)| {
        let time=format!("(SELECT candidate_time_{i} FROM incoming WHERE row_key=EXCLUDED.row_key)");
        let id=format!("(SELECT candidate_id_{i} FROM incoming WHERE row_key=EXCLUDED.row_key)");
        format!("{name}=CASE WHEN {time}>{table}.label_received_at OR ({time}={table}.label_received_at AND {id}>{table}.label_record_id) THEN EXCLUDED.{name} ELSE {table}.{name} END")
    }).collect::<Vec<_>>();
    for name in ["label_received_at", "label_record_id"] {
        updates.push(format!(
            "{name}=CASE WHEN {latest} THEN EXCLUDED.{name} ELSE {table}.{name} END"
        ));
    }
    updates.push("updated_at=EXCLUDED.updated_at".into());
    format!(
        "WITH incoming({}) AS (VALUES {values}) INSERT INTO {table}({}) SELECT {} FROM incoming WHERE 1=1 ON CONFLICT(row_key) DO UPDATE SET {} WHERE ({latest}) OR EXCLUDED.updated_at<>{table}.updated_at",
        incoming.join(","),
        target.join(","),
        target.join(","),
        updates.join(",")
    )
}
fn key_bytes(hash: &str, row: &KeyContribution) -> usize {
    46 * 17
        + hash.len()
        + row.text.iter().map(String::len).sum::<usize>()
        + row
            .labels
            .candidates
            .iter()
            .flatten()
            .map(|(s, _)| s.len())
            .sum::<usize>()
}
pub(super) async fn write_keys<C>(
    conn: &mut C,
    keys: &BTreeMap<String, KeyContribution>,
    collection: bool,
) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    Option<i64>: ToSql<Nullable<BigInt>, C::Backend>,
    Option<String>: ToSql<Nullable<Text>, C::Backend>,
{
    let rows = keys.iter().collect::<Vec<_>>();
    let mut offset = 0;
    while offset < rows.len() {
        check_budget()?;
        let limit = if collection {
            (MAX_BINDS / 46).min(MAX_ROWS)
        } else {
            1
        };
        let mut available = 1;
        let mut bytes = key_sql(1).len() + key_bytes(rows[offset].0, rows[offset].1);
        while available < limit && offset + available < rows.len() {
            let next = key_bytes(rows[offset + available].0, rows[offset + available].1);
            if bytes
                .checked_add(next + 1024)
                .is_none_or(|n| n > MAX_PAYLOAD)
            {
                break;
            }
            bytes += next + 1024;
            available += 1;
        }
        let mut count = width(available);
        let (sql, _payload) = loop {
            let sql = key_sql(count);
            let payload = rows[offset..offset + count]
                .iter()
                .try_fold(sql.len(), |n, (hash, row)| {
                    n.checked_add(key_bytes(hash, row))
                })
                .ok_or_else(|| integrity("dictionary payload overflow"))?;
            if payload <= MAX_PAYLOAD || count == 1 {
                break (sql, payload);
            }
            count /= 2;
        };
        #[cfg(any(test, feature = "test-support"))]
        crate::runtime::measurement::measure_collection(count, 46 * count, _payload, true);
        let mut query = Statement::<C::Backend>::new(sql);
        for (hash, row) in &rows[offset..offset + count] {
            query = query.bind::<Text, _>((*hash).clone());
            for number in row.numbers {
                query = query.bind::<BigInt, _>(number);
            }
            for value in &row.text {
                query = query.bind::<Text, _>(value.clone());
            }
            for candidate in &row.labels.candidates {
                query = query.bind::<Nullable<Text>, _>(candidate.as_ref().map(|(s, _)| s.clone()));
            }
            for number in [row.labels.watermark.0, row.labels.watermark.1, row.updated] {
                query = query.bind::<BigInt, _>(number);
            }
            for candidate in &row.labels.candidates {
                query =
                    query.bind::<Nullable<BigInt>, _>(candidate.as_ref().map(|(_, stamp)| stamp.0));
                query =
                    query.bind::<Nullable<BigInt>, _>(candidate.as_ref().map(|(_, stamp)| stamp.1));
            }
        }
        query.execute(conn).await.map_err(PersistenceError::from)?;
        offset += count;
    }
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
impl crate::statistics::StatisticsRepository {
    /// Exercise real SQL against isolated test-owned storage shapes. No source,
    /// financial or product projection rows are changed by this adapter.
    pub async fn test_collection_storage_boundary(
        database: &crate::runtime::DatabaseRuntime,
        case: &'static str,
    ) -> Result<(), PersistenceError> {
        use super::accumulator::Metadata;
        use crate::runtime::db_execute as async_db_execute;
        let (table, numeric, labels, count) = match case {
            "rows" => ("optimization_collection_rows", 1, None, 257),
            "binds" => ("optimization_collection_binds", 449, None, 3),
            "too_many_binds" => ("optimization_collection_too_many", 900, None, 1),
            "payload" => (
                "optimization_collection_payload",
                1,
                Some(vec![
                    "汉".repeat(45_000),
                    "汉".repeat(45_000),
                    "x".repeat(350_000),
                ]),
                3,
            ),
            "duplicate" => ("optimization_collection_duplicate", 1, None, 2),
            _ => return Err(integrity("unknown collection storage probe")),
        };
        let names = (0..numeric)
            .map(|i| format!("amount_{i}"))
            .collect::<Vec<_>>();
        let extra = if labels.is_some() {
            ",scope_label TEXT NOT NULL,created_at BIGINT NOT NULL,updated_at BIGINT NOT NULL"
        } else {
            ""
        };
        let ddl = format!(
            "CREATE TABLE {table}(id BIGINT PRIMARY KEY,{}{extra})",
            names
                .iter()
                .map(|name| format!("{name} BIGINT NOT NULL CHECK({name}>=0)"))
                .collect::<Vec<_>>()
                .join(",")
        );
        let rows = (0..count)
            .map(|i| {
                let id = if case == "duplicate" { 1 } else { i as i64 + 1 };
                let metadata = labels
                    .as_ref()
                    .map_or(Metadata::None, |labels| Metadata::Legacy {
                        label: Some(labels[i].clone()),
                        created: 1,
                        updated: 1,
                    });
                let mut row = Row::new(
                    table,
                    vec![("id", Value::Integer(id))],
                    vec![],
                    vec![],
                    metadata,
                )?;
                // Only this test-owned schema has generated column names.
                // Production contribution names remain borrowed constants.
                row.counts = names
                    .iter()
                    .map(|name| (std::borrow::Cow::Owned(name.clone()), 1))
                    .collect();
                Ok::<_, PersistenceError>(row)
            })
            .collect::<Result<Vec<_>, _>>()?;
        database
            .run_projection_db(move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        no_models,
                        write_transaction(PersistenceError),
                        async move |conn| {
                            diesel_async::RunQueryDsl::execute(diesel::sql_query(ddl), &mut *conn)
                                .await
                                .map_err(PersistenceError::from)?;
                            write(conn, &rows, true).await
                        }
                    )
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn finite_widths_and_bind_limits() {
        for fields in 1..=MAX_BINDS {
            let rows = width((MAX_BINDS / fields).min(MAX_ROWS));
            assert!(rows <= MAX_ROWS && rows * fields <= MAX_BINDS && rows.is_power_of_two());
        }
        assert_eq!(width(15), 8);
        assert_eq!(width(256), 256);
    }
}
