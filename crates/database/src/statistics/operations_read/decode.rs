use super::{PersistenceError, integrity};
use diesel::{
    backend::Backend,
    deserialize::{FromSql, Result as SqlResult},
    row::{Field, NamedRow, Row},
    sql_types::BigInt,
};

pub(super) fn raw_limbs<'a, DB, const N: usize>(
    row: &impl NamedRow<'a, DB>,
    name: &str,
) -> SqlResult<[i64; N]>
where
    DB: Backend,
    i64: FromSql<BigInt, DB>,
{
    let mut result = [0; N];
    // Aggregate builders emit each limb block contiguously. Resolve the first
    // name once: SQLite otherwise searches all result-column names for every
    // limb of these wide rows. Check subsequent names before indexed decoding
    // so a changed SQL layout fails instead of silently reading another value.
    let first = format!("{name}_0");
    let start = row
        .idx(first.as_str())
        .ok_or_else(|| format!("Column `{first}` was not present in query"))?;
    for (limb, value) in result.iter_mut().enumerate() {
        let expected = format!("{name}_{limb}");
        let field = Row::get(row, start + limb).ok_or(diesel::result::UnexpectedEndOfRow)?;
        if field.field_name() != Some(expected.as_str()) {
            return Err(format!("Column `{expected}` was not in its aggregate limb block").into());
        }
        *value = <i64 as FromSql<BigInt, DB>>::from_nullable_sql(field.value())?;
    }
    Ok(result)
}
pub(super) fn wide<const N: usize>(value: [i64; N]) -> Result<u128, PersistenceError> {
    super::super::wide::sum_limbs(value).map_err(integrity)
}
pub(super) fn count(value: [i64; 4]) -> Result<u64, PersistenceError> {
    u64::try_from(wide(value)?).map_err(|_| integrity("count overflow"))
}
pub(super) fn picos(value: [i64; 8]) -> Result<i128, PersistenceError> {
    i128::try_from(wide(value)?).map_err(|_| integrity("amount overflow"))
}
/// Packed sums use one accumulator per stored count and one per pair of
/// 16-bit quantity limbs. The reader retries the original limb sums after a
/// native signed-integer overflow, inside the same read snapshot.
pub(super) fn count_fields(alias: &str, names: &[&str]) -> String {
    count_fields_mode(alias, names, true)
}
pub(super) fn count_expression(expression: &str, name: &str, packed: bool) -> String {
    (0..4).map(|limb| {
        let shift=limb*16;
        if packed {
            format!("((COALESCE(CAST(SUM({expression}) AS BIGINT),0) >> {shift}) & 65535) AS {name}_{limb}")
        } else {
            format!("COALESCE(CAST(SUM(({expression} >> {shift}) & 65535) AS BIGINT),0) AS {name}_{limb}")
        }
    }).collect::<Vec<_>>().join(",")
}
pub(super) fn count_fields_mode(alias: &str, names: &[&str], packed: bool) -> String {
    names
        .iter()
        .map(|name| count_expression(&format!("{alias}.{name}"), name, packed))
        .collect::<Vec<_>>()
        .join(",")
}
pub(super) fn wide_expression(alias: &str, name: &str, packed: bool, success_only: bool) -> String {
    (0..8)
        .map(|limb| {
            let value = if packed {
                let low = limb / 2 * 2;
                format!("{alias}.{name}_{low}+({alias}.{name}_{} << 16)", low + 1)
            } else {
                format!("{alias}.{name}_{limb}")
            };
            let value = if success_only {
                format!("CASE WHEN k.status='SUCCESS' THEN {value} ELSE 0 END")
            } else {
                value
            };
            let sum = format!("COALESCE(CAST(SUM({value}) AS BIGINT),0)");
            let value = if packed {
                if limb % 2 == 0 {
                    format!("({sum} & 65535)")
                } else {
                    format!("({sum} >> 16)")
                }
            } else {
                sum
            };
            // The upper result may carry beyond 16 bits; sum_limbs retains that
            // carry exactly instead of truncating it at the SQL boundary.
            format!("{value} AS {name}_{limb}")
        })
        .collect::<Vec<_>>()
        .join(",")
}
pub(super) fn wide_fields_mode(alias: &str, names: &[&str], packed: bool) -> String {
    names
        .iter()
        .map(|name| wide_expression(alias, name, packed, false))
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use diesel::{Connection, QueryableByName, RunQueryDsl, SqliteConnection, sqlite::Sqlite};

    struct LimbBlock([i64; 4]);
    impl QueryableByName<Sqlite> for LimbBlock {
        fn build<'a>(row: &impl NamedRow<'a, Sqlite>) -> SqlResult<Self> {
            raw_limbs(row, "value").map(Self)
        }
    }

    #[test]
    fn indexed_limb_block_preserves_values_among_other_columns() {
        let mut connection = SqliteConnection::establish(":memory:").unwrap();
        let row = diesel::sql_query(
            "SELECT 99 AS prefix,65535 AS value_0,32768 AS value_1,0 AS value_2,1 AS value_3,77 AS suffix",
        )
        .get_result::<LimbBlock>(&mut connection)
        .unwrap();
        assert_eq!(row.0, [65535, 32768, 0, 1]);
        assert_eq!(
            wide(row.0).unwrap(),
            65535 + (32768_u128 << 16) + (1_u128 << 48)
        );
    }

    #[test]
    fn indexed_limb_block_rejects_reordered_missing_and_null_columns() {
        let mut connection = SqliteConnection::establish(":memory:").unwrap();
        for sql in [
            "SELECT 1 AS value_0,3 AS value_2,2 AS value_1,4 AS value_3",
            "SELECT 1 AS value_0,2 AS unrelated,3 AS value_2,4 AS value_3",
            "SELECT 1 AS value_0,2 AS value_1,3 AS value_2",
            "SELECT 1 AS value_0,NULL AS value_1,3 AS value_2,4 AS value_3",
        ] {
            assert!(
                diesel::sql_query(sql)
                    .get_result::<LimbBlock>(&mut connection)
                    .is_err(),
                "{sql}"
            );
        }
    }
}
