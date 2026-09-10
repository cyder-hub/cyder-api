//! Stable API Key Root quota projection.
//!
//! DAY and MONTH share one narrow table. Request Evidence remains authoritative;
//! this projection supplies restart baselines and can be rebuilt transactionally.

use diesel::prelude::*;
#[cfg(any(test, feature = "test-support"))]
use diesel::upsert::excluded;

use super::{
    DbResult,
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};
use crate::db_object_no_default;
use crate::schema::db_enum::DbApiKeyQuotaWindowKind;
use cyder_domain::api_key::{ApiKeyQuotaRollup, ApiKeyQuotaWindowKind, ApiKeyRollupBaseline};

pub const CURRENT_QUOTA_ROLLUP_QUERY_COUNT: usize = 1;
pub const QUOTA_REBUILD_BATCH_SIZE: i64 = 5_000;
pub(crate) const QUOTA_LOCK_NAMESPACE: i64 = 0x5155_4F54_4100_0000;

pub(crate) const fn quota_advisory_key(api_key_id: i64) -> i64 {
    QUOTA_LOCK_NAMESPACE ^ api_key_id
}

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Debug, Clone)]
    #[diesel(table_name = api_key_quota_rollup)]
    #[diesel(primary_key(api_key_id, window_kind, window_start))]
    pub struct ApiKeyQuotaRollupRow {
        pub api_key_id: i64,
        #[diesel(deserialize_as = crate::schema::db_enum::DbApiKeyQuotaWindowKind)]
        #[diesel(serialize_as = crate::schema::db_enum::DbApiKeyQuotaWindowKind)]
        pub window_kind: ApiKeyQuotaWindowKind,
        pub window_start: i64,
        pub request_count: i64,
        pub known_token_lower_bound: i64,
        pub token_usage_gap_count: i64,
    }
}

impl TryFrom<ApiKeyQuotaRollupRow> for ApiKeyQuotaRollup {
    type Error = PersistenceError;

    fn try_from(row: ApiKeyQuotaRollupRow) -> Result<Self, Self::Error> {
        ApiKeyQuotaRollup::try_new(
            row.api_key_id,
            row.window_kind,
            row.window_start,
            row.request_count,
            row.known_token_lower_bound,
            row.token_usage_gap_count,
        )
        .map_err(|error| {
            PersistenceError::InternalServerError(Some(format!(
                "persisted API key quota rollup is invalid: {error}"
            )))
        })
    }
}

impl From<&ApiKeyQuotaRollup> for ApiKeyQuotaRollupRow {
    fn from(value: &ApiKeyQuotaRollup) -> Self {
        Self {
            api_key_id: value.api_key_id,
            window_kind: value.window_kind,
            window_start: value.window_start,
            request_count: value.request_count,
            known_token_lower_bound: value.known_token_lower_bound,
            token_usage_gap_count: value.token_usage_gap_count,
        }
    }
}

pub struct ApiKeyQuotaRollupRepository;

impl ApiKeyQuotaRollupRepository {
    pub async fn load_baseline(
        database: &DatabaseRuntime,
        api_key_id: i64,
        timestamp_ms: i64,
    ) -> DbResult<ApiKeyRollupBaseline> {
        let expected = ApiKeyRollupBaseline::for_timestamp(timestamp_ms)
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let rows = Self::load_current_rows(
            database,
            Some(api_key_id),
            expected.day_bucket,
            expected.month_bucket,
        )
        .await?;
        ApiKeyRollupBaseline::from_rollups(api_key_id, timestamp_ms, &rows).map_err(|error| {
            PersistenceError::InternalServerError(Some(format!(
                "failed to assemble API key quota baseline: {error}"
            )))
        })
    }

    pub async fn list_current_rows(
        database: &DatabaseRuntime,
        timestamp_ms: i64,
    ) -> DbResult<Vec<ApiKeyQuotaRollup>> {
        let expected = ApiKeyRollupBaseline::for_timestamp(timestamp_ms)
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        Self::load_current_rows(database, None, expected.day_bucket, expected.month_bucket).await
    }

    async fn load_current_rows(
        database: &DatabaseRuntime,
        api_key_id: Option<i64>,
        day_start: i64,
        month_start: i64,
    ) -> DbResult<Vec<ApiKeyQuotaRollup>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let day = api_key_quota_rollup::dsl::window_kind
                            .eq(DbApiKeyQuotaWindowKind::from(ApiKeyQuotaWindowKind::Day))
                            .and(api_key_quota_rollup::dsl::window_start.eq(day_start));
                        let month = api_key_quota_rollup::dsl::window_kind
                            .eq(DbApiKeyQuotaWindowKind::from(ApiKeyQuotaWindowKind::Month))
                            .and(api_key_quota_rollup::dsl::window_start.eq(month_start));
                        let mut query = api_key_quota_rollup::table
                            .filter(day.or(month))
                            .into_boxed();
                        if let Some(api_key_id) = api_key_id {
                            query =
                                query.filter(api_key_quota_rollup::dsl::api_key_id.eq(api_key_id));
                        }
                        diesel_async::RunQueryDsl::load::<ApiKeyQuotaRollupRowDb>(
                            query
                                .order((
                                    api_key_quota_rollup::dsl::api_key_id.asc(),
                                    api_key_quota_rollup::dsl::window_kind.asc(),
                                ))
                                .select(ApiKeyQuotaRollupRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "failed to load current API key quota rollups: {error}"
                            )))
                        })?
                        .into_iter()
                        .map(|row| row.from_db().try_into())
                        .collect()
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn upsert_exact(
        database: &DatabaseRuntime,
        rollup: &ApiKeyQuotaRollup,
    ) -> DbResult<ApiKeyQuotaRollup> {
        let row = ApiKeyQuotaRollupRow::from(rollup);
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::insert_into(api_key_quota_rollup::table)
                            .values(ApiKeyQuotaRollupRowDb::to_db(&row))
                            .on_conflict((
                                api_key_quota_rollup::dsl::api_key_id,
                                api_key_quota_rollup::dsl::window_kind,
                                api_key_quota_rollup::dsl::window_start,
                            ))
                            .do_update()
                            .set((
                                api_key_quota_rollup::dsl::request_count
                                    .eq(excluded(api_key_quota_rollup::dsl::request_count)),
                                api_key_quota_rollup::dsl::known_token_lower_bound.eq(excluded(
                                    api_key_quota_rollup::dsl::known_token_lower_bound,
                                )),
                                api_key_quota_rollup::dsl::token_usage_gap_count
                                    .eq(excluded(api_key_quota_rollup::dsl::token_usage_gap_count)),
                            ))
                            .returning(ApiKeyQuotaRollupRowDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<ApiKeyQuotaRollupRowDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "failed to upsert API key quota rollup: {error}"
                            )))
                        })?
                        .from_db()
                        .try_into()
                    })
                })
            })
            .await
    }

    /// Rebuilds the selected current DAY/MONTH rows from RequestRecord and
    /// UsageFact while holding the same API-key fence as Evidence increments.
    pub async fn rebuild_current_baseline(
        database: &DatabaseRuntime,
        api_key_id: i64,
        timestamp_ms: i64,
    ) -> DbResult<ApiKeyRollupBaseline> {
        if api_key_id <= 0 {
            return Err(PersistenceError::ParamInvalid(Some(
                "API key id must be positive".into(),
            )));
        }
        let baseline = ApiKeyRollupBaseline::for_timestamp(timestamp_ms)
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let day_end = ApiKeyQuotaWindowKind::Day
            .next_window_start(timestamp_ms)
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let month_end = ApiKeyQuotaWindowKind::Month
            .next_window_start(timestamp_ms)
            .map_err(|error| PersistenceError::ParamInvalid(Some(error.to_string())))?;
        let backend = database.backend();

        database
            .run_db(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            if backend == DatabaseBackendKind::Postgres {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::sql_query(format!(
                                        "SELECT pg_advisory_xact_lock({})",
                                        quota_advisory_key(api_key_id)
                                    )),
                                    &mut *conn,
                                )
                                .await?;
                            } else {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        api_key_quota_rollup::table.filter(
                                            api_key_quota_rollup::dsl::api_key_id.eq(i64::MIN),
                                        ),
                                    )
                                    .set(
                                        api_key_quota_rollup::dsl::request_count
                                            .eq(api_key_quota_rollup::dsl::request_count),
                                    ),
                                    &mut *conn,
                                )
                                .await?;
                            }

                            let exists = diesel_async::RunQueryDsl::first::<i64>(
                                api_key::table
                                    .filter(api_key::dsl::id.eq(api_key_id))
                                    .select(api_key::dsl::id),
                                &mut *conn,
                            )
                            .await
                            .optional()?;
                            if exists.is_none() {
                                return Err(PersistenceError::NotFound(Some(format!(
                                    "API key {api_key_id} does not exist"
                                ))));
                            }

                            let mut day = ApiKeyQuotaRollup::try_new(
                                api_key_id,
                                ApiKeyQuotaWindowKind::Day,
                                baseline.day_bucket,
                                0,
                                0,
                                0,
                            )
                            .map_err(|error| {
                                PersistenceError::InternalServerError(Some(error.to_string()))
                            })?;
                            let mut month = ApiKeyQuotaRollup::try_new(
                                api_key_id,
                                ApiKeyQuotaWindowKind::Month,
                                baseline.month_bucket,
                                0,
                                0,
                                0,
                            )
                            .map_err(|error| {
                                PersistenceError::InternalServerError(Some(error.to_string()))
                            })?;
                            let mut cursor: Option<(i64, i64)> = None;

                            loop {
                                let completed_at =
                                    request_record::dsl::received_at
                                        + request_record::dsl::total_duration_ms;
                                let mut query = request_record::table
                                    .left_join(usage_fact::table)
                                    .filter(request_record::dsl::api_key_id.eq(api_key_id))
                                    .filter(completed_at.clone().ge(baseline.month_bucket))
                                    .filter(completed_at.lt(month_end))
                                    .into_boxed();
                                if let Some((received_at, record_id)) = cursor {
                                    query = query.filter(
                                        request_record::dsl::received_at
                                            .gt(received_at)
                                            .or(request_record::dsl::received_at
                                                .eq(received_at)
                                                .and(
                                                    request_record::dsl::record_id.gt(record_id),
                                                )),
                                    );
                                }
                                let rows = diesel_async::RunQueryDsl::load::<(
                                    i64,
                                    i64,
                                    i64,
                                    Option<i64>,
                                    Option<i16>,
                                    Option<i16>,
                                    Option<i16>,
                                    Option<i16>,
                                    Option<i16>,
                                )>(
                                    query
                                        .order((
                                            request_record::dsl::received_at.asc(),
                                            request_record::dsl::record_id.asc(),
                                        ))
                                        .limit(QUOTA_REBUILD_BATCH_SIZE)
                                        .select((
                                            request_record::dsl::record_id,
                                            request_record::dsl::received_at,
                                            request_record::dsl::total_duration_ms,
                                            usage_fact::dsl::known_token_lower_bound.nullable(),
                                            usage_fact::dsl::finality.nullable(),
                                            usage_fact::dsl::token_uncached_input_source.nullable(),
                                            usage_fact::dsl::token_cache_write_source.nullable(),
                                            usage_fact::dsl::token_cache_read_source.nullable(),
                                            usage_fact::dsl::token_output_source.nullable(),
                                        )),
                                    &mut *conn,
                                )
                                .await?;
                                if rows.is_empty() {
                                    break;
                                }
                                let page_len = rows.len();
                                for (
                                    record_id,
                                    received_at,
                                    total_duration_ms,
                                    known_tokens,
                                    finality,
                                    uncached_source,
                                    cache_write_source,
                                    cache_read_source,
                                    output_source,
                                ) in rows
                                {
                                    let completed_at =
                                        received_at.checked_add(total_duration_ms).ok_or_else(
                                            || {
                                                PersistenceError::InternalServerError(Some(
                                                    format!(
                                                        "RequestRecord {record_id} completion timestamp overflow"
                                                    ),
                                                ))
                                            },
                                        )?;
                                    let sources = [
                                        uncached_source,
                                        cache_write_source,
                                        cache_read_source,
                                        output_source,
                                    ];
                                    let has_applicable_token = sources.iter().any(Option::is_some);
                                    let has_unknown_token =
                                        sources.into_iter().any(|source| source == Some(0));
                                    let token_gap = i64::from(
                                        has_applicable_token
                                            && (has_unknown_token || finality == Some(0)),
                                    );
                                    accumulate(&mut month, known_tokens.unwrap_or(0), token_gap)?;
                                    if completed_at >= baseline.day_bucket
                                        && completed_at < day_end
                                    {
                                        accumulate(&mut day, known_tokens.unwrap_or(0), token_gap)?;
                                    }
                                    cursor = Some((received_at, record_id));
                                }
                                if page_len < QUOTA_REBUILD_BATCH_SIZE as usize {
                                    break;
                                }
                            }

                            diesel_async::RunQueryDsl::execute(
                                diesel::delete(
                                    api_key_quota_rollup::table
                                        .filter(
                                            api_key_quota_rollup::dsl::api_key_id.eq(api_key_id),
                                        )
                                        .filter(
                                            api_key_quota_rollup::dsl::window_kind
                                                .eq(DbApiKeyQuotaWindowKind::from(
                                                    ApiKeyQuotaWindowKind::Day,
                                                ))
                                                .and(
                                                    api_key_quota_rollup::dsl::window_start
                                                        .eq(baseline.day_bucket),
                                                )
                                                .or(api_key_quota_rollup::dsl::window_kind
                                                    .eq(DbApiKeyQuotaWindowKind::from(
                                                        ApiKeyQuotaWindowKind::Month,
                                                    ))
                                                    .and(
                                                        api_key_quota_rollup::dsl::window_start
                                                            .eq(baseline.month_bucket),
                                                    )),
                                        ),
                                ),
                                &mut *conn,
                            )
                            .await?;
                            let rebuilt = [day, month]
                                .into_iter()
                                .filter(|row| row.request_count > 0)
                                .collect::<Vec<_>>();
                            for rollup in &rebuilt {
                                let row = ApiKeyQuotaRollupRow::from(rollup);
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(api_key_quota_rollup::table)
                                        .values(ApiKeyQuotaRollupRowDb::to_db(&row)),
                                    &mut *conn,
                                )
                                .await?;
                            }
                            ApiKeyRollupBaseline::from_rollups(
                                api_key_id,
                                timestamp_ms,
                                &rebuilt,
                            )
                            .map_err(|error| {
                                PersistenceError::InternalServerError(Some(error.to_string()))
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }
}

fn accumulate(
    rollup: &mut ApiKeyQuotaRollup,
    known_token_lower_bound: i64,
    token_usage_gap_count: i64,
) -> DbResult<()> {
    rollup.request_count = rollup.request_count.checked_add(1).ok_or_else(|| {
        PersistenceError::InternalServerError(Some("quota request count overflow".into()))
    })?;
    rollup.known_token_lower_bound = rollup
        .known_token_lower_bound
        .checked_add(known_token_lower_bound)
        .ok_or_else(|| {
            PersistenceError::InternalServerError(Some(
                "quota known-token lower bound overflow".into(),
            ))
        })?;
    rollup.token_usage_gap_count = rollup
        .token_usage_gap_count
        .checked_add(token_usage_gap_count)
        .ok_or_else(|| {
            PersistenceError::InternalServerError(Some("quota token-gap count overflow".into()))
        })?;
    Ok(())
}
