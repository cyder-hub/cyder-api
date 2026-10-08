use super::{PersistenceError, StatisticsOperationsTotals, decode, integrity};
use cyder_domain::{statistics::KnownQuantity, usage::v2::UsageQuantityKey};
use diesel::{
    QueryableByName,
    backend::Backend,
    deserialize::{FromSql, Result as SqlResult},
    row::NamedRow,
    sql_types::{BigInt, Text},
};

pub(super) const KEYS: [&str; 6] = [
    "measure",
    "direction",
    "modality",
    "cache_kind",
    "purpose",
    "observation_scope",
];
pub(super) struct QuantityAggregate {
    keys: [String; 6],
    known: [i64; 4],
    unknown: [i64; 4],
    sum: [i64; 8],
}
impl<DB> QueryableByName<DB> for QuantityAggregate
where
    DB: Backend,
    i64: FromSql<BigInt, DB>,
    String: FromSql<Text, DB>,
{
    fn build<'a>(row: &impl NamedRow<'a, DB>) -> SqlResult<Self> {
        let mut keys = std::array::from_fn(|_| String::new());
        for (index, name) in KEYS.into_iter().enumerate() {
            keys[index] = NamedRow::get::<Text, String>(row, name)?;
        }
        Ok(Self {
            keys,
            known: decode::raw_limbs(row, "known_count")?,
            unknown: decode::raw_limbs(row, "unknown_count")?,
            sum: decode::raw_limbs(row, "quantity_sum")?,
        })
    }
}
pub(super) fn fields() -> String {
    fields_mode(true)
}
pub(super) fn fields_mode(packed: bool) -> String {
    format!(
        "{},{},{}",
        KEYS.map(|k| format!("v.{k}")).join(","),
        decode::count_fields_mode("v", &["known_count", "unknown_count"], packed),
        decode::wide_fields_mode("v", &["quantity_sum"], packed)
    )
}
impl QuantityAggregate {
    pub(super) fn apply(
        self,
        target: &mut StatisticsOperationsTotals,
    ) -> Result<(), PersistenceError> {
        let key: UsageQuantityKey = serde_json::from_value(serde_json::json!({
            "measure":self.keys[0], "direction":self.keys[1], "modality":self.keys[2],
            "cache":self.keys[3], "purpose":self.keys[4], "scope":self.keys[5],
        }))
        .map_err(integrity)?;
        key.validate().map_err(integrity)?;
        let quantity = KnownQuantity {
            known_sum: decode::wide(self.sum)?,
            known_samples: decode::count(self.known)?,
            unknown_samples: decode::count(self.unknown)?,
        };
        if quantity.known_samples == 0 && quantity.known_sum != 0 {
            return Err(integrity("quantity sum without known samples"));
        }
        target.totals.usage.quantities.insert(key, quantity);
        Ok(())
    }
}
