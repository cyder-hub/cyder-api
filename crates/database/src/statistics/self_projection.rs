//! Family-owned personal deltas. Call only inside the same transaction that
//! claims the current ingest marker and updates the operator projections.

use cyder_domain::{
    enums::{RequestOperation, RequestRecordStatus},
    statistics::{
        TokenTotals,
        self_statistics::{
            SelfStatisticsDimensions, SelfStatisticsError, SelfStatisticsFrozenModel,
            SelfStatisticsTotals, SelfStatisticsWalletTotals,
        },
    },
};
use diesel::{
    QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSqlRow,
    serialize::ToSql,
    sql_types::{BigInt, HasSqlType, Nullable, Text, Untyped},
};

use crate::error::PersistenceError;

pub(super) const SELF_NUMERIC_COLUMNS: [&str; 23] = [
    "request_count",
    "success_count",
    "error_count",
    "cancelled_count",
    "uncached_sum",
    "uncached_known_count",
    "uncached_unknown_count",
    "cache_write_sum",
    "cache_write_known_count",
    "cache_write_unknown_count",
    "cache_read_sum",
    "cache_read_known_count",
    "cache_read_unknown_count",
    "output_sum",
    "output_known_count",
    "output_unknown_count",
    "cache_ratio_read_sum",
    "cache_ratio_input_sum",
    "cache_ratio_valid_count",
    "wallet_debit_picos",
    "wallet_known_count",
    "wallet_unknown_count",
    "wallet_partial_count",
];

#[derive(QueryableByName)]
pub(super) struct SelfSourceRow {
    #[diesel(sql_type = BigInt)]
    pub record_id: i64,
    #[diesel(sql_type = BigInt)]
    pub received_at: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub user_id: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub trusted_user_id: Option<i64>,
    #[diesel(sql_type = BigInt)]
    pub api_key_id: i64,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub primary_model_id: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    pub primary_label: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    pub logical_model_id: Option<i64>,
    #[diesel(sql_type = Text)]
    pub logical_label: String,
    #[diesel(sql_type = Text)]
    pub key_label: String,
    #[diesel(sql_type = Text)]
    pub operation: String,
    #[diesel(sql_type = Text)]
    pub status: String,
}

impl SelfSourceRow {
    pub fn dimensions(&self) -> Result<SelfStatisticsDimensions, PersistenceError> {
        let user_id = self
            .user_id
            .filter(|id| Some(*id) == self.trusted_user_id)
            .ok_or_else(|| integrity(SelfStatisticsError::UntrustedOwner))?;
        let primary = match (self.primary_model_id, self.primary_label.as_ref()) {
            (Some(id), Some(name)) => Some(SelfStatisticsFrozenModel {
                id,
                name: name.clone(),
            }),
            (None, None) => None,
            _ => return Err(integrity(SelfStatisticsError::InvalidIdentity)),
        };
        let operation = RequestOperation::ALL
            .into_iter()
            .find(|operation| operation.as_str() == self.operation)
            .ok_or_else(|| integrity(SelfStatisticsError::InvalidIdentity))?;
        let dimensions = SelfStatisticsDimensions {
            request_record_id: self.record_id,
            received_at: self.received_at,
            user_id,
            api_key_id: self.api_key_id,
            primary,
            logical: self.logical_model_id.map(|id| SelfStatisticsFrozenModel {
                id,
                name: self.logical_label.clone(),
            }),
            operation,
        };
        dimensions.validate().map_err(integrity)?;
        Ok(dimensions)
    }

    pub fn request_delta(&self) -> Result<SelfStatisticsTotals, PersistenceError> {
        let mut totals = SelfStatisticsTotals::default();
        let status = RequestRecordStatus::ALL
            .into_iter()
            .find(|status| status.as_str() == self.status)
            .ok_or_else(|| integrity(SelfStatisticsError::InvalidIdentity))?;
        // Personal statistics expose terminal counts, not latency ranks.
        totals
            .requests
            .add(status, 0, None)
            .map_err(|error| integrity(error.into()))?;
        Ok(totals)
    }
}

pub(super) fn integrity(error: SelfStatisticsError) -> PersistenceError {
    PersistenceError::DatabaseFatal(Some(format!("personal statistics integrity: {error}")))
}

pub(super) async fn load_source<C>(
    conn: &mut C,
    request_record_id: i64,
) -> Result<SelfSourceRow, PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    SelfSourceRow: FromSqlRow<Untyped, C::Backend>,
{
    crate::statistics::ingest_batch::check_budget()?;
    let mut rows = diesel_async::RunQueryDsl::load::<SelfSourceRow>(diesel::sql_query(
        "SELECT r.record_id,r.received_at,r.user_id,u.id AS trusted_user_id,r.api_key_id,e.model_id AS primary_model_id,e.public_name AS primary_label,r.logical_model_id,COALESCE(lv.public_name,rd.base_requested_model_name,r.requested_model_name) AS logical_label,k.name AS key_label,r.operation,r.status FROM request_record r JOIN api_key a ON a.id=r.api_key_id LEFT JOIN users u ON u.id=r.user_id AND a.user_id=r.user_id JOIN api_key_version k ON k.id=r.api_key_version_id AND k.api_key_id=r.api_key_id LEFT JOIN request_record_detail rd ON rd.request_record_id=r.record_id LEFT JOIN logical_model_version lv ON lv.id=r.logical_model_version_id AND lv.logical_model_id=r.logical_model_id LEFT JOIN request_execution_component e ON e.request_record_id=r.record_id AND e.component_role='PRIMARY' WHERE r.record_id=$1"
    ).bind::<BigInt,_>(request_record_id), conn).await.map_err(PersistenceError::from)?;
    if rows.len() != 1 {
        return Err(PersistenceError::DatabaseFatal(Some(
            "personal statistics requires one request and at most one PRIMARY".into(),
        )));
    }
    let row = rows.pop().unwrap();
    row.dimensions()?;
    Ok(row)
}

fn values(totals: SelfStatisticsTotals) -> Result<[i64; 23], PersistenceError> {
    let mut values = [0_i64; 23];
    let quantities = [
        u128::from(
            totals
                .requests
                .total_count()
                .map_err(|error| integrity(error.into()))?,
        ),
        u128::from(totals.requests.success_count),
        u128::from(totals.requests.error_count),
        u128::from(totals.requests.cancelled_count),
        totals.tokens.uncached_input.known_sum,
        u128::from(totals.tokens.uncached_input.known_samples),
        u128::from(totals.tokens.uncached_input.unknown_samples),
        totals.tokens.cache_write_input.known_sum,
        u128::from(totals.tokens.cache_write_input.known_samples),
        u128::from(totals.tokens.cache_write_input.unknown_samples),
        totals.tokens.cache_read_input.known_sum,
        u128::from(totals.tokens.cache_read_input.known_samples),
        u128::from(totals.tokens.cache_read_input.unknown_samples),
        totals.tokens.output.known_sum,
        u128::from(totals.tokens.output.known_samples),
        u128::from(totals.tokens.output.unknown_samples),
        totals.tokens.cache_ratio.read_tokens,
        totals.tokens.cache_ratio.total_input_tokens,
        u128::from(totals.tokens.cache_ratio.valid_components),
        u128::try_from(totals.wallet.known_debit_picos)
            .map_err(|_| integrity(SelfStatisticsError::DebitMismatch))?,
        u128::from(totals.wallet.known_requests),
        u128::from(totals.wallet.unknown_requests),
        u128::from(totals.wallet.partial_requests),
    ];
    for (target, value) in values.iter_mut().zip(quantities) {
        *target = i64::try_from(value).map_err(|_| {
            integrity(cyder_domain::statistics::StatisticsArithmeticError::Overflow.into())
        })?;
    }
    Ok(values)
}

pub(super) async fn write_delta<C>(
    conn: &mut C,
    source: &SelfSourceRow,
    totals: SelfStatisticsTotals,
    now: i64,
) -> Result<(), PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: 'static + DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend>,
    str: ToSql<Text, C::Backend>,
{
    let dimensions = source.dimensions()?;
    let primary_id = dimensions.primary.as_ref().map_or(0, |model| model.id);
    let logical_id = dimensions.logical.as_ref().map_or(0, |model| model.id);
    let call_kind = if logical_id > 0 {
        "LOGICAL"
    } else if primary_id > 0 {
        "PHYSICAL_DIRECT"
    } else {
        "UNKNOWN"
    };
    let numeric = values(totals)?;
    for (table, width) in [
        ("statistics_self_minute", 60_000),
        ("statistics_self_day", 86_400_000),
    ] {
        use super::ingest_batch::accumulator::{Metadata, Row, Value};
        Row::new(
            table,
            vec![
                (
                    "bucket_start_ms",
                    Value::Integer(source.received_at - source.received_at.rem_euclid(width)),
                ),
                ("user_id", Value::Integer(dimensions.user_id)),
                ("api_key_id", Value::Integer(source.api_key_id)),
                ("primary_model_id", Value::Integer(primary_id)),
                ("logical_model_id", Value::Integer(logical_id)),
                ("call_kind", Value::Text(call_kind.into())),
                (
                    "operation",
                    Value::Text(dimensions.operation.as_str().into()),
                ),
            ],
            SELF_NUMERIC_COLUMNS.into_iter().zip(numeric).collect(),
            vec![],
            Metadata::Personal {
                currency: totals
                    .wallet
                    .currency
                    .map_or("", |currency| currency.as_str())
                    .into(),
                labels: [
                    dimensions
                        .primary
                        .as_ref()
                        .map_or("", |model| model.name.as_str())
                        .into(),
                    dimensions
                        .logical
                        .as_ref()
                        .map_or("", |model| model.name.as_str())
                        .into(),
                    source.key_label.clone(),
                ],
                stamp: (source.received_at, source.record_id),
                created: now,
                updated: now,
            },
        )?
        .apply(conn)
        .await?;
    }
    Ok(())
}

pub(super) fn usage_delta(tokens: TokenTotals) -> SelfStatisticsTotals {
    SelfStatisticsTotals {
        tokens,
        ..SelfStatisticsTotals::default()
    }
}

pub(super) fn wallet_delta(wallet: SelfStatisticsWalletTotals) -> SelfStatisticsTotals {
    SelfStatisticsTotals {
        wallet,
        ..SelfStatisticsTotals::default()
    }
}
