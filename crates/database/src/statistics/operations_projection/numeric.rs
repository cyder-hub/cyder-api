//! Family-owned integer upserts. A subtraction cannot create an absent row;
//! CHECK constraints reject borrow/overflow instead of truncating a value.

use diesel::{
    backend::DieselReserveSpecialization,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Text},
};
use diesel_async::{AsyncConnection, RunQueryDsl};

use super::{PersistenceError, integrity};

pub(super) fn columns(counts: &[&str], wide: &[&str]) -> Vec<String> {
    counts
        .iter()
        .map(|c| (*c).to_owned())
        .chain(
            wide.iter()
                .flat_map(|prefix| (0..8).map(move |index| format!("{prefix}_{index}"))),
        )
        .collect()
}

pub(super) async fn apply<C>(
    conn: &mut C,
    table: &str,
    keys: &[(&str, String)],
    counts: &[&str],
    wide: &[&str],
    values: &[i64],
    subtract: bool,
) -> Result<(), PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
{
    let columns = columns(counts, wide);
    if values.len() != columns.len() || values.iter().any(|v| *v < 0) {
        return Err(integrity("invalid family numeric shape"));
    }
    let key_columns = keys
        .iter()
        .map(|(column, _)| *column)
        .collect::<Vec<_>>()
        .join(",");
    let all_columns = keys
        .iter()
        .map(|(column, _)| (*column).to_owned())
        .chain(columns)
        .collect::<Vec<_>>()
        .join(",");
    let slots = (1..=keys.len() + values.len())
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(",");
    let operator = if subtract { "-" } else { "+" };
    let updates = counts
        .iter()
        .map(|column| format!("{column}={table}.{column}{operator}EXCLUDED.{column}"))
        .chain(
            wide.iter()
                .enumerate()
                // A zero wide delta cannot carry or borrow. Preserve the
                // existing limbs while still applying this family's counts.
                .filter(|(index, _)| {
                    values[counts.len() + index * 8..counts.len() + (index + 1) * 8]
                        .iter()
                        .any(|value| *value != 0)
                })
                .flat_map(|(_, prefix)| {
                    super::super::wide::update_columns(table, prefix, subtract)
                }),
        )
        .collect::<Vec<_>>()
        .join(",");
    let exists = if subtract {
        let predicates = keys
            .iter()
            .enumerate()
            .map(|(i, (column, _))| format!("{column}=${}", i + 1))
            .collect::<Vec<_>>()
            .join(" AND ");
        format!(" WHERE EXISTS(SELECT 1 FROM {table} WHERE {predicates})")
    } else {
        String::new()
    };
    // SELECT's WHERE also disambiguates SQLite's UPSERT parser.
    let sql = format!(
        "INSERT INTO {table}({all_columns}) SELECT {slots}{} ON CONFLICT({key_columns}) DO UPDATE SET {updates}",
        if exists.is_empty() {
            " WHERE 1=1"
        } else {
            &exists
        }
    );
    let mut query = super::statement::Statement::<C::Backend>::new(sql);
    for (_, value) in keys {
        query = query.bind::<Text, _>(value.clone());
    }
    for value in values {
        query = query.bind::<BigInt, _>(*value);
    }
    let changed = query.execute(conn).await.map_err(PersistenceError::from)?;
    if changed != 1 {
        return Err(integrity("prior family contribution is missing"));
    }
    Ok(())
}

pub(super) async fn write_key<C>(
    conn: &mut C,
    row: &super::storage::Row,
    now: i64,
) -> Result<String, PersistenceError>
where
    C: AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    String: ToSql<Text, C::Backend>,
    Option<String>: ToSql<diesel::sql_types::Nullable<Text>, C::Backend>,
{
    use super::storage::{KEY_NUMERIC, KEY_TEXT, LABELS};
    let hash = row.key.hash()?;
    let names = ["row_key"]
        .into_iter()
        .chain(KEY_NUMERIC)
        .chain(KEY_TEXT)
        .chain(LABELS)
        .chain(["label_received_at", "label_record_id", "updated_at"])
        .collect::<Vec<_>>();
    let slots = (1..=names.len())
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(",");
    let latest = "EXCLUDED.label_received_at>statistics_operations_key.label_received_at OR (EXCLUDED.label_received_at=statistics_operations_key.label_received_at AND EXCLUDED.label_record_id>statistics_operations_key.label_record_id)";
    let labels = LABELS.iter().map(|name| format!("{name}=CASE WHEN {latest} THEN COALESCE(EXCLUDED.{name},statistics_operations_key.{name}) ELSE statistics_operations_key.{name} END")).collect::<Vec<_>>().join(",");
    let sql = format!(
        "INSERT INTO statistics_operations_key({}) VALUES({slots}) ON CONFLICT(row_key) DO UPDATE SET {labels},label_received_at=CASE WHEN {latest} THEN EXCLUDED.label_received_at ELSE statistics_operations_key.label_received_at END,label_record_id=CASE WHEN {latest} THEN EXCLUDED.label_record_id ELSE statistics_operations_key.label_record_id END,updated_at=EXCLUDED.updated_at",
        names.join(",")
    );
    let mut query =
        super::statement::Statement::<C::Backend>::new(sql).bind::<Text, _>(hash.clone());
    for value in row.key.numbers {
        query = query.bind::<BigInt, _>(value);
    }
    for value in &row.key.text {
        query = query.bind::<Text, _>(value.clone());
    }
    for label in &row.labels {
        query = query.bind::<diesel::sql_types::Nullable<Text>, _>(label.clone());
    }
    for value in [row.label_received_at, row.label_record_id, now] {
        query = query.bind::<BigInt, _>(value);
    }
    query.execute(conn).await.map_err(PersistenceError::from)?;
    Ok(hash)
}
