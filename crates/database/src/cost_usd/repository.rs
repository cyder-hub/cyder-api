use chrono::Utc;
use diesel::prelude::*;

use super::*;
use crate::runtime::{
    DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
};

pub struct CostUsdFactRepository;

#[derive(QueryableByName)]
struct BackfillRunLockRow {
    #[diesel(sql_type = diesel::sql_types::Text)]
    #[allow(dead_code)]
    run_id: String,
}

macro_rules! lock_backfill_runs {
    ($conn:expr, $backend:expr) => {{
        match $backend {
            DatabaseBackendKind::Postgres => {
                let _ = diesel_async::RunQueryDsl::load::<BackfillRunLockRow>(
                    diesel::sql_query(
                        "SELECT run_id FROM cost_usd_backfill_run WHERE status = 'RUNNING' FOR UPDATE",
                    ),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("lock running USD backfill", source))?;
            }
            DatabaseBackendKind::Sqlite => {
                diesel_async::RunQueryDsl::execute(
                    diesel::update(
                        cost_usd_backfill_run::table
                            .filter(cost_usd_backfill_run::dsl::run_id.eq("__lock__")),
                    )
                    .set(
                        cost_usd_backfill_run::dsl::updated_at
                            .eq(cost_usd_backfill_run::dsl::updated_at),
                    ),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("acquire SQLite USD backfill lock", source))?;
            }
        }
    }};
}

impl CostUsdFactRepository {
    pub async fn insert_once(
        database: &DatabaseRuntime,
        fact: &UsdCostFact,
    ) -> Result<InsertUsdCostFactResult, CostUsdRepositoryError> {
        let fact = fact.clone();
        let request_record_id = fact.request_record_id();
        let row = encode_fact_row(&fact)?;
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_request_record!(conn, backend, request_record_id);
                            let existing = diesel_async::RunQueryDsl::first::<CostUsdFactRowDb>(
                                cost_usd_fact::table
                                    .filter(
                                        cost_usd_fact::dsl::request_record_id.eq(request_record_id),
                                    )
                                    .select(CostUsdFactRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("find existing USD fact", source))?
                            .map(|row| row.from_db());
                            if let Some(existing) = existing {
                                let persisted = decode_fact_row(existing)?;
                                if same_business_content(&persisted.fact, &fact) {
                                    return Ok(InsertUsdCostFactResult {
                                        aggregate: persisted,
                                        created: false,
                                    });
                                }
                                return Err(CostUsdRepositoryError::ContentConflict(
                                    request_record_id,
                                ));
                            }
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(cost_usd_fact::table)
                                    .values(CostUsdFactRowDb::to_db(&row)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert USD fact", source))?;
                            if affected != 1 {
                                return Err(integrity("USD fact insert affected no row"));
                            }
                            Ok(InsertUsdCostFactResult {
                                aggregate: PersistedUsdCostFact {
                                    request_record_id,
                                    fact,
                                },
                                created: true,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn load(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Option<PersistedUsdCostFact>, CostUsdRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<CostUsdFactRowDb>(
                            cost_usd_fact::table
                                .filter(cost_usd_fact::dsl::request_record_id.eq(request_record_id))
                                .select(CostUsdFactRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load USD fact", source))?
                        .map(|row| decode_fact_row(row.from_db()))
                        .transpose()
                    })
                })
            })
            .await
    }
}

pub struct CostUsdBackfillRunRepository;

impl CostUsdBackfillRunRepository {
    pub async fn interrupt_running(
        database: &DatabaseRuntime,
        interrupted_at: i64,
    ) -> Result<Vec<String>, CostUsdRepositoryError> {
        if interrupted_at < 0 {
            return Err(integrity("USD backfill interruption timestamp is invalid"));
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_backfill_runs!(conn, backend);
                            let run_ids = diesel_async::RunQueryDsl::load::<String>(
                                cost_usd_backfill_run::table
                                    .filter(cost_usd_backfill_run::dsl::status.eq("RUNNING"))
                                    .select(cost_usd_backfill_run::dsl::run_id),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("load running USD backfill runs", source))?;
                            if run_ids.is_empty() {
                                return Ok(Vec::new());
                            }
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    cost_usd_backfill_run::table
                                        .filter(cost_usd_backfill_run::dsl::status.eq("RUNNING")),
                                )
                                .set((
                                    cost_usd_backfill_run::dsl::status
                                        .eq(CostUsdBackfillStatus::Interrupted.as_str()),
                                    cost_usd_backfill_run::dsl::finished_at.eq(interrupted_at),
                                    cost_usd_backfill_run::dsl::updated_at.eq(interrupted_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| {
                                db_error("interrupt running USD backfill runs", source)
                            })?;
                            if affected != run_ids.len() {
                                return Err(integrity(
                                    "USD backfill interruption count changed during transaction",
                                ));
                            }
                            Ok(run_ids)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn mark_interrupted(
        database: &DatabaseRuntime,
        run_id: impl Into<String>,
        interrupted_at: i64,
    ) -> Result<bool, CostUsdRepositoryError> {
        Self::finish_running(
            database,
            run_id.into(),
            interrupted_at,
            CostUsdBackfillStatus::Interrupted,
            None,
        )
        .await
    }

    pub async fn mark_failed(
        database: &DatabaseRuntime,
        run_id: impl Into<String>,
        failed_at: i64,
        error_code: impl Into<String>,
    ) -> Result<bool, CostUsdRepositoryError> {
        let error_code = error_code.into();
        if error_code.is_empty() || error_code.len() > 128 {
            return Err(integrity("USD backfill failure code is invalid"));
        }
        Self::finish_running(
            database,
            run_id.into(),
            failed_at,
            CostUsdBackfillStatus::Failed,
            Some(error_code),
        )
        .await
    }

    async fn finish_running(
        database: &DatabaseRuntime,
        run_id: String,
        finished_at: i64,
        status: CostUsdBackfillStatus,
        error_code: Option<String>,
    ) -> Result<bool, CostUsdRepositoryError> {
        if run_id.len() != 36 || finished_at < 0 {
            return Err(integrity("USD backfill terminal state metadata is invalid"));
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_backfill_runs!(conn, backend);
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    cost_usd_backfill_run::table
                                        .filter(cost_usd_backfill_run::dsl::run_id.eq(&run_id))
                                        .filter(cost_usd_backfill_run::dsl::status.eq("RUNNING")),
                                )
                                .set((
                                    cost_usd_backfill_run::dsl::status.eq(status.as_str()),
                                    cost_usd_backfill_run::dsl::finished_at.eq(finished_at),
                                    cost_usd_backfill_run::dsl::error_code.eq(error_code),
                                    cost_usd_backfill_run::dsl::updated_at.eq(finished_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("finish USD backfill run", source))?;
                            Ok(affected == 1)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn start(
        database: &DatabaseRuntime,
        input: StartCostUsdBackfillInput,
    ) -> Result<CostUsdBackfillRun, CostUsdRepositoryError> {
        if input.run_id.len() != 36 {
            return Err(integrity("USD backfill run id must be a UUID-shaped value"));
        }
        if input.scan_upper_created_at < 0
            || input.scan_upper_request_record_id <= 0
            || input.started_at < 0
        {
            return Err(integrity("USD backfill run boundary is invalid"));
        }
        let backend = database.backend();
        let run = CostUsdBackfillRunRow {
            run_id: input.run_id.clone(),
            status: CostUsdBackfillStatus::Running.as_str().to_string(),
            scan_upper_created_at: input.scan_upper_created_at,
            scan_upper_request_record_id: input.scan_upper_request_record_id,
            cursor_created_at: None,
            cursor_request_record_id: None,
            scanned_count: 0,
            succeeded_count: 0,
            skipped_count: 0,
            failed_count: 0,
            started_at: input.started_at,
            finished_at: None,
            error_code: None,
            updated_at: input.started_at,
        };
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_backfill_runs!(conn, backend);
                            let existing =
                                diesel_async::RunQueryDsl::first::<CostUsdBackfillRunRowDb>(
                                    cost_usd_backfill_run::table
                                        .filter(cost_usd_backfill_run::dsl::run_id.eq(&run.run_id))
                                        .select(CostUsdBackfillRunRowDb::as_select()),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| db_error("find USD backfill run", source))?;
                            if existing.is_some() {
                                return Err(CostUsdRepositoryError::RunIdConflict(
                                    run.run_id.clone(),
                                ));
                            }
                            let running = diesel_async::RunQueryDsl::first::<String>(
                                cost_usd_backfill_run::table
                                    .filter(cost_usd_backfill_run::dsl::status.eq("RUNNING"))
                                    .select(cost_usd_backfill_run::dsl::run_id),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("find running USD backfill", source))?;
                            if running.is_some() {
                                return Err(CostUsdRepositoryError::BackfillAlreadyRunning);
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(cost_usd_backfill_run::table)
                                    .values(CostUsdBackfillRunRowDb::to_db(&run)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert USD backfill run", source))?;
                            decode_run_row(run)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn load(
        database: &DatabaseRuntime,
        run_id: impl Into<String>,
    ) -> Result<Option<CostUsdBackfillRun>, CostUsdRepositoryError> {
        let run_id = run_id.into();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<CostUsdBackfillRunRowDb>(
                            cost_usd_backfill_run::table
                                .filter(cost_usd_backfill_run::dsl::run_id.eq(&run_id))
                                .select(CostUsdBackfillRunRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load USD backfill run", source))?
                        .map(|row| decode_run_row(row.from_db()))
                        .transpose()
                    })
                })
            })
            .await
    }

    pub async fn latest(
        database: &DatabaseRuntime,
    ) -> Result<Option<CostUsdBackfillRun>, CostUsdRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<CostUsdBackfillRunRowDb>(
                            cost_usd_backfill_run::table
                                .order((
                                    cost_usd_backfill_run::dsl::started_at.desc(),
                                    cost_usd_backfill_run::dsl::run_id.desc(),
                                ))
                                .select(CostUsdBackfillRunRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load latest USD backfill run", source))?
                        .map(|row| decode_run_row(row.from_db()))
                        .transpose()
                    })
                })
            })
            .await
    }
}

pub(super) fn decode_run_row(
    row: CostUsdBackfillRunRow,
) -> Result<CostUsdBackfillRun, CostUsdRepositoryError> {
    Ok(CostUsdBackfillRun {
        run_id: row.run_id,
        status: CostUsdBackfillStatus::parse(&row.status)?,
        scan_upper_created_at: row.scan_upper_created_at,
        scan_upper_request_record_id: row.scan_upper_request_record_id,
        cursor_created_at: row.cursor_created_at,
        cursor_request_record_id: row.cursor_request_record_id,
        scanned_count: row.scanned_count,
        succeeded_count: row.succeeded_count,
        skipped_count: row.skipped_count,
        failed_count: row.failed_count,
        started_at: row.started_at,
        finished_at: row.finished_at,
        error_code: row.error_code,
        updated_at: row.updated_at,
    })
}

#[allow(dead_code)]
fn now_millis() -> i64 {
    Utc::now().timestamp_millis().max(0)
}
