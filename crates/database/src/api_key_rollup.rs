use chrono::{Datelike, TimeZone, Utc};
use diesel::prelude::*;
#[cfg(any(test, feature = "test-support"))]
use diesel::upsert::excluded;
use serde::{Deserialize, Serialize};

use super::{
    DbResult,
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use crate::db_object;
use crate::error::PersistenceError;

db_object! {
    #[derive(Queryable, Selectable, Debug, Clone, Serialize, Deserialize)]
    #[diesel(table_name = api_key_rollup_daily)]
    pub struct ApiKeyRollupDaily {
        pub api_key_id: i64,
        pub day_bucket: i64,
        pub request_count: i64,
        pub known_token_lower_bound: i64,
        pub token_usage_gap_count: i64,
        pub last_request_at: Option<i64>,
        pub created_at: i64,
        pub updated_at: i64,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = api_key_rollup_daily)]
    pub struct NewApiKeyRollupDaily {
        pub api_key_id: i64,
        pub day_bucket: i64,
        pub request_count: i64,
        pub known_token_lower_bound: i64,
        pub token_usage_gap_count: i64,
        pub last_request_at: Option<i64>,
        pub created_at: i64,
        pub updated_at: i64,
    }

    #[derive(Queryable, Selectable, Debug, Clone, Serialize, Deserialize)]
    #[diesel(table_name = api_key_rollup_monthly)]
    pub struct ApiKeyRollupMonthly {
        pub api_key_id: i64,
        pub month_bucket: i64,
        pub request_count: i64,
        pub known_token_lower_bound: i64,
        pub token_usage_gap_count: i64,
        pub last_request_at: Option<i64>,
        pub created_at: i64,
        pub updated_at: i64,
    }

    #[derive(Insertable, Debug, Clone)]
    #[diesel(table_name = api_key_rollup_monthly)]
    pub struct NewApiKeyRollupMonthly {
        pub api_key_id: i64,
        pub month_bucket: i64,
        pub request_count: i64,
        pub known_token_lower_bound: i64,
        pub token_usage_gap_count: i64,
        pub last_request_at: Option<i64>,
        pub created_at: i64,
        pub updated_at: i64,
    }
}

pub struct ApiKeyRollupRepository;

impl ApiKeyRollupRepository {
    pub async fn list_daily_by_bucket(
        database: &DatabaseRuntime,
        api_key_id: i64,
        day_bucket: i64,
    ) -> DbResult<Vec<ApiKeyRollupDaily>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = api_key_rollup_daily::table
                            .filter(api_key_rollup_daily::dsl::api_key_id.eq(api_key_id))
                            .filter(api_key_rollup_daily::dsl::day_bucket.eq(day_bucket))
                            .select(ApiKeyRollupDailyDb::as_select());
                        let result: Result<Vec<ApiKeyRollupDailyDb>, diesel::result::Error> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn).await;
                        result
                            .map(|rows| {
                                rows.into_iter().map(ApiKeyRollupDailyDb::from_db).collect()
                            })
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to load api key daily rollup for key {} bucket {}: {}",
                                    api_key_id, day_bucket, error
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn list_daily_for_day(
        database: &DatabaseRuntime,
        day_bucket: i64,
    ) -> DbResult<Vec<ApiKeyRollupDaily>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::load::<ApiKeyRollupDailyDb>(
                            api_key_rollup_daily::table
                                .filter(api_key_rollup_daily::dsl::day_bucket.eq(day_bucket))
                                .order(api_key_rollup_daily::dsl::api_key_id.asc())
                                .select(ApiKeyRollupDailyDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map(|rows| {
                            rows.into_iter().map(ApiKeyRollupDailyDb::from_db).collect()
                        })
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to load api key daily rollups for bucket {day_bucket}: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn upsert_daily(
        database: &DatabaseRuntime,
        entry: &NewApiKeyRollupDaily,
    ) -> DbResult<ApiKeyRollupDaily> {
        let entry = entry.clone();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::insert_into(api_key_rollup_daily::table)
                            .values(NewApiKeyRollupDailyDb::to_db(&entry))
                            .on_conflict((
                                api_key_rollup_daily::dsl::api_key_id,
                                api_key_rollup_daily::dsl::day_bucket,
                            ))
                            .do_update()
                            .set((
                                api_key_rollup_daily::dsl::request_count
                                    .eq(excluded(api_key_rollup_daily::dsl::request_count)),
                                api_key_rollup_daily::dsl::known_token_lower_bound.eq(excluded(
                                    api_key_rollup_daily::dsl::known_token_lower_bound,
                                )),
                                api_key_rollup_daily::dsl::token_usage_gap_count
                                    .eq(excluded(api_key_rollup_daily::dsl::token_usage_gap_count)),
                                api_key_rollup_daily::dsl::last_request_at
                                    .eq(excluded(api_key_rollup_daily::dsl::last_request_at)),
                                api_key_rollup_daily::dsl::updated_at
                                    .eq(excluded(api_key_rollup_daily::dsl::updated_at)),
                            ))
                            .returning(ApiKeyRollupDailyDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<ApiKeyRollupDailyDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .map(ApiKeyRollupDailyDb::from_db)
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to upsert api key daily rollup for key {} bucket {}: {}",
                                entry.api_key_id, entry.day_bucket, error
                            )))
                        })
                    })
                })
            })
            .await
    }
}

impl ApiKeyRollupRepository {
    pub async fn list_monthly_by_bucket(
        database: &DatabaseRuntime,
        api_key_id: i64,
        month_bucket: i64,
    ) -> DbResult<Vec<ApiKeyRollupMonthly>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = api_key_rollup_monthly::table
                            .filter(api_key_rollup_monthly::dsl::api_key_id.eq(api_key_id))
                            .filter(api_key_rollup_monthly::dsl::month_bucket.eq(month_bucket))
                            .select(ApiKeyRollupMonthlyDb::as_select());
                        let result: Result<Vec<ApiKeyRollupMonthlyDb>, diesel::result::Error> =
                            diesel_async::RunQueryDsl::load(query, &mut **conn).await;
                        result
                            .map(|rows| {
                                rows.into_iter()
                                    .map(ApiKeyRollupMonthlyDb::from_db)
                                    .collect()
                            })
                            .map_err(|error| {
                                PersistenceError::DatabaseFatal(Some(format!(
                                    "Failed to load api key monthly rollup for key {} bucket {}: {}",
                                    api_key_id, month_bucket, error
                                )))
                            })
                    })
                })
            })
            .await
    }

    pub async fn list_monthly_for_month(
        database: &DatabaseRuntime,
        month_bucket: i64,
    ) -> DbResult<Vec<ApiKeyRollupMonthly>> {
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::load::<ApiKeyRollupMonthlyDb>(
                            api_key_rollup_monthly::table
                                .filter(api_key_rollup_monthly::dsl::month_bucket.eq(month_bucket))
                                .order(api_key_rollup_monthly::dsl::api_key_id.asc())
                                .select(ApiKeyRollupMonthlyDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map(|rows| {
                            rows.into_iter().map(ApiKeyRollupMonthlyDb::from_db).collect()
                        })
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to load api key monthly rollups for bucket {month_bucket}: {error}"
                            )))
                        })
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn upsert_monthly(
        database: &DatabaseRuntime,
        entry: &NewApiKeyRollupMonthly,
    ) -> DbResult<ApiKeyRollupMonthly> {
        let entry = entry.clone();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let query = diesel::insert_into(api_key_rollup_monthly::table)
                            .values(NewApiKeyRollupMonthlyDb::to_db(&entry))
                            .on_conflict((
                                api_key_rollup_monthly::dsl::api_key_id,
                                api_key_rollup_monthly::dsl::month_bucket,
                            ))
                            .do_update()
                            .set((
                                api_key_rollup_monthly::dsl::request_count
                                    .eq(excluded(api_key_rollup_monthly::dsl::request_count)),
                                api_key_rollup_monthly::dsl::known_token_lower_bound.eq(excluded(
                                    api_key_rollup_monthly::dsl::known_token_lower_bound,
                                )),
                                api_key_rollup_monthly::dsl::token_usage_gap_count.eq(excluded(
                                    api_key_rollup_monthly::dsl::token_usage_gap_count,
                                )),
                                api_key_rollup_monthly::dsl::last_request_at
                                    .eq(excluded(api_key_rollup_monthly::dsl::last_request_at)),
                                api_key_rollup_monthly::dsl::updated_at
                                    .eq(excluded(api_key_rollup_monthly::dsl::updated_at)),
                            ))
                            .returning(ApiKeyRollupMonthlyDb::as_returning());
                        diesel_async::RunQueryDsl::get_result::<ApiKeyRollupMonthlyDb>(
                            query,
                            &mut **conn,
                        )
                        .await
                        .map(ApiKeyRollupMonthlyDb::from_db)
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "Failed to upsert api key monthly rollup for key {} bucket {}: {}",
                                entry.api_key_id, entry.month_bucket, error
                            )))
                        })
                    })
                })
            })
            .await
    }
}

pub fn day_bucket_start(timestamp_ms: i64) -> i64 {
    timestamp_ms.div_euclid(86_400_000) * 86_400_000
}

pub fn month_bucket_start(timestamp_ms: i64) -> i64 {
    let timestamp = Utc
        .timestamp_millis_opt(timestamp_ms)
        .single()
        .unwrap_or_else(Utc::now);
    Utc.with_ymd_and_hms(timestamp.year(), timestamp.month(), 1, 0, 0, 0)
        .single()
        .expect("month bucket should be valid")
        .timestamp_millis()
}
