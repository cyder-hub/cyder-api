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

fn upsert_sql(table: &str) -> String {
    let numeric = SELF_NUMERIC_COLUMNS.join(",");
    let updates = SELF_NUMERIC_COLUMNS
        .iter()
        .map(|column| format!("{column}={table}.{column}+EXCLUDED.{column}"))
        .collect::<Vec<_>>()
        .join(",");
    let latest = format!(
        "EXCLUDED.label_received_at>{table}.label_received_at OR (EXCLUDED.label_received_at={table}.label_received_at AND EXCLUDED.label_request_record_id>{table}.label_request_record_id)"
    );
    let labels = [
        "primary_label",
        "logical_label",
        "key_label",
        "label_received_at",
        "label_request_record_id",
    ]
    .map(|column| {
        format!("{column}=CASE WHEN {latest} THEN EXCLUDED.{column} ELSE {table}.{column} END")
    })
    .join(",");
    let slots = (1..=38)
        .map(|index| format!("${index}"))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "INSERT INTO {table}(bucket_start_ms,user_id,api_key_id,primary_model_id,logical_model_id,call_kind,operation,{numeric},wallet_currency,primary_label,logical_label,key_label,label_received_at,label_request_record_id,created_at,updated_at) VALUES({slots}) ON CONFLICT(bucket_start_ms,user_id,api_key_id,primary_model_id,logical_model_id,call_kind,operation) DO UPDATE SET {updates},{labels},wallet_currency=CASE WHEN {table}.wallet_currency<>'' AND EXCLUDED.wallet_currency<>'' AND {table}.wallet_currency<>EXCLUDED.wallet_currency THEN 'MIXED' WHEN {table}.wallet_currency='' THEN EXCLUDED.wallet_currency ELSE {table}.wallet_currency END,updated_at=EXCLUDED.updated_at"
    )
}

pub(super) async fn write_delta<C>(
    conn: &mut C,
    source: &SelfSourceRow,
    totals: SelfStatisticsTotals,
    now: i64,
) -> Result<(), PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: DieselReserveSpecialization + HasSqlType<BigInt> + HasSqlType<Text>,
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
        diesel_async::RunQueryDsl::execute(
            diesel::sql_query(upsert_sql(table))
                .bind::<BigInt, _>(source.received_at - source.received_at.rem_euclid(width))
                .bind::<BigInt, _>(dimensions.user_id)
                .bind::<BigInt, _>(source.api_key_id)
                .bind::<BigInt, _>(primary_id)
                .bind::<BigInt, _>(logical_id)
                .bind::<Text, _>(call_kind)
                .bind::<Text, _>(dimensions.operation.as_str())
                .bind::<BigInt, _>(numeric[0])
                .bind::<BigInt, _>(numeric[1])
                .bind::<BigInt, _>(numeric[2])
                .bind::<BigInt, _>(numeric[3])
                .bind::<BigInt, _>(numeric[4])
                .bind::<BigInt, _>(numeric[5])
                .bind::<BigInt, _>(numeric[6])
                .bind::<BigInt, _>(numeric[7])
                .bind::<BigInt, _>(numeric[8])
                .bind::<BigInt, _>(numeric[9])
                .bind::<BigInt, _>(numeric[10])
                .bind::<BigInt, _>(numeric[11])
                .bind::<BigInt, _>(numeric[12])
                .bind::<BigInt, _>(numeric[13])
                .bind::<BigInt, _>(numeric[14])
                .bind::<BigInt, _>(numeric[15])
                .bind::<BigInt, _>(numeric[16])
                .bind::<BigInt, _>(numeric[17])
                .bind::<BigInt, _>(numeric[18])
                .bind::<BigInt, _>(numeric[19])
                .bind::<BigInt, _>(numeric[20])
                .bind::<BigInt, _>(numeric[21])
                .bind::<BigInt, _>(numeric[22])
                .bind::<Text, _>(
                    totals
                        .wallet
                        .currency
                        .map_or("", |currency| currency.as_str()),
                )
                .bind::<Text, _>(
                    dimensions
                        .primary
                        .as_ref()
                        .map_or("", |model| model.name.as_str()),
                )
                .bind::<Text, _>(
                    dimensions
                        .logical
                        .as_ref()
                        .map_or("", |model| model.name.as_str()),
                )
                .bind::<Text, _>(source.key_label.as_str())
                .bind::<BigInt, _>(source.received_at)
                .bind::<BigInt, _>(source.record_id)
                .bind::<BigInt, _>(now)
                .bind::<BigInt, _>(now),
            &mut *conn,
        )
        .await
        .map_err(PersistenceError::from)?;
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
