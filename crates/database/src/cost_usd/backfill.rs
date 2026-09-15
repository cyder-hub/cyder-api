use diesel::prelude::*;
use diesel::sql_types::{BigInt, Binary, Nullable, Text};
use diesel_async::AsyncConnection;

use {
    crate::runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
    cyder_domain::cost::{
        UsdCaptureSource, UsdCostCoverage, UsdCostFact, UsdFxSnapshot, UsdSourceCost, UsdValuation,
        rate_card::CurrencyCode, rating::RatingFingerprint,
    },
    cyder_domain::fx::FxRatio,
};

use super::db_error;
use super::mapping::{
    decode_derivation, decode_fact_row, decode_provider, encode_fact_row, same_valuation_content,
};
use super::repository::decode_run_row;
use super::{
    _postgres_model, _sqlite_model, CostUsdBackfillBatchResult, CostUsdBackfillScanUpperBound,
    CostUsdBackfillStatus, CostUsdRepositoryError, MAX_COST_USD_BACKFILL_BATCH_SIZE,
    ProcessCostUsdBackfillBatchInput,
};

macro_rules! lock_running_backfill_runs {
    ($conn:expr, $backend:expr) => {{
        match $backend {
            DatabaseBackendKind::Postgres => {
                let _: Vec<BackfillRunLockRow> = diesel_async::RunQueryDsl::load(
                    diesel::sql_query(
                        "SELECT run_id FROM cost_usd_backfill_run WHERE status = 'RUNNING' FOR UPDATE",
                    ),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("lock USD backfill runs", source))?;
            }
            DatabaseBackendKind::Sqlite => {
                diesel_async::RunQueryDsl::execute(
                    diesel::sql_query(
                        "UPDATE cost_usd_backfill_run SET updated_at = updated_at WHERE status = 'RUNNING'",
                    ),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("lock SQLite USD backfill runs", source))?;
            }
        }
    }};
}

macro_rules! load_backfill_candidates {
    ($conn:expr, $backend:expr, $run:expr, $batch_size:expr) => {{
        let placeholder = |index: usize| match $backend {
            DatabaseBackendKind::Postgres => format!("${index}"),
            DatabaseBackendKind::Sqlite => "?".to_string(),
        };
        let p1 = placeholder(1);
        let p2 = placeholder(2);
        let p3 = placeholder(3);
        let p4 = placeholder(4);
        let p5 = placeholder(5);
        let p6 = placeholder(6);
        let p7 = placeholder(7);
        let p8 = placeholder(8);
        let sql = format!(
            "SELECT c.request_record_id, c.created_at, c.rating_status, c.pricing_at, \
                    c.currency_code, c.calculated_amount_picos, c.known_subtotal_amount_picos, \
                    c.input_fingerprint, c.detail_sha256 \
             FROM cost_fact AS c \
             LEFT JOIN cost_usd_fact AS u ON u.request_record_id = c.request_record_id \
             WHERE u.request_record_id IS NULL \
               AND (c.created_at < {p1} OR (c.created_at = {p2} AND c.request_record_id <= {p3})) \
               AND ({p4} IS NULL OR c.created_at > {p5} OR \
                    (c.created_at = {p6} AND c.request_record_id > {p7})) \
             ORDER BY c.created_at ASC, c.request_record_id ASC \
             LIMIT {p8}"
        );
        diesel_async::RunQueryDsl::load::<BackfillCostFactRow>(
            diesel::sql_query(sql)
                .bind::<BigInt, _>($run.scan_upper_created_at)
                .bind::<BigInt, _>($run.scan_upper_created_at)
                .bind::<BigInt, _>($run.scan_upper_request_record_id)
                .bind::<Nullable<BigInt>, _>($run.cursor_created_at)
                .bind::<Nullable<BigInt>, _>($run.cursor_created_at)
                .bind::<Nullable<BigInt>, _>($run.cursor_created_at)
                .bind::<Nullable<BigInt>, _>($run.cursor_request_record_id)
                .bind::<BigInt, _>($batch_size),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("load USD backfill candidates", source))?
    }};
}

macro_rules! resolve_historical_usd_fx {
    ($conn:expr, $backend:expr, $source_currency:expr, $pricing_at:expr $(,)?) => {{
        if $source_currency.as_str() == "USD" {
            Ok::<Option<UsdFxSnapshot>, CostUsdRepositoryError>(Some(UsdFxSnapshot::same_currency(
                $pricing_at,
            )?))
        } else {
            let p1 = match $backend {
                DatabaseBackendKind::Postgres => "$1",
                DatabaseBackendKind::Sqlite => "?",
            };
            let p2 = match $backend {
                DatabaseBackendKind::Postgres => "$2",
                DatabaseBackendKind::Sqlite => "?",
            };
            let p3 = match $backend {
                DatabaseBackendKind::Postgres => "$3",
                DatabaseBackendKind::Sqlite => "?",
            };
            let sql = format!(
                "SELECT f.id AS fact_id, f.observation_id, f.rate_numerator, f.rate_denominator, \
                        f.derivation, o.provider, o.published_at, o.observed_at, f.effective_at \
                 FROM fx_rate_fact AS f \
                 JOIN fx_rate_observation AS o ON o.id = f.observation_id \
                 WHERE f.base_currency = {p1} AND f.quote_currency = 'USD' \
                   AND f.effective_at <= {p2} AND o.observed_at <= {p3} \
                 ORDER BY f.effective_at DESC, f.id DESC \
                 LIMIT 1"
            );
            let row = diesel_async::RunQueryDsl::load::<BackfillFxRow>(
                diesel::sql_query(sql)
                    .bind::<Text, _>($source_currency.as_str().to_string())
                    .bind::<BigInt, _>($pricing_at)
                    .bind::<BigInt, _>($pricing_at),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("resolve historical USD FX", source))?
            .into_iter()
            .next();
            if let Some(row) = row {
                let ratio =
                    FxRatio::try_new(row.rate_numerator, row.rate_denominator).map_err(|_| {
                        CostUsdRepositoryError::Integrity("historical FX ratio is invalid".into())
                    })?;
                if ratio.numerator() != row.rate_numerator
                    || ratio.denominator() != row.rate_denominator
                {
                    return Err(CostUsdRepositoryError::Integrity(
                        "historical FX ratio is not normalized".to_string(),
                    ));
                }
                Ok::<Option<UsdFxSnapshot>, CostUsdRepositoryError>(Some(UsdFxSnapshot::try_new(
                    $source_currency.clone(),
                    ratio,
                    row.fact_id,
                    row.observation_id,
                    decode_derivation(&row.derivation)?,
                    row.provider.as_deref().map(decode_provider).transpose()?,
                    row.published_at,
                    row.observed_at,
                    row.effective_at,
                    $pricing_at,
                )?))
            } else {
                Ok::<Option<UsdFxSnapshot>, CostUsdRepositoryError>(None)
            }
        }
    }};
}

macro_rules! insert_or_skip_historical_fact {
    ($conn:expr, $fact:expr) => {{
        let row = encode_fact_row($fact)?;
        let affected = diesel_async::RunQueryDsl::execute(
            diesel::insert_into(cost_usd_fact::table)
                .values(CostUsdFactRowDb::to_db(&row))
                .on_conflict(cost_usd_fact::dsl::request_record_id)
                .do_nothing(),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("insert historical USD fact", source))?;
        if affected == 1 {
            true
        } else {
            let existing = diesel_async::RunQueryDsl::load::<CostUsdFactRowDb>(
                cost_usd_fact::table
                    .filter(cost_usd_fact::dsl::request_record_id.eq($fact.request_record_id()))
                    .select(CostUsdFactRowDb::as_select()),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("load concurrent historical USD fact", source))?
            .into_iter()
            .next()
            .ok_or_else(|| {
                CostUsdRepositoryError::Integrity("USD fact conflict row disappeared".to_string())
            })?;
            let existing = decode_fact_row(existing.from_db())?;
            if same_valuation_content(&existing.fact, $fact) {
                false
            } else {
                return Err(CostUsdRepositoryError::ContentConflict(
                    $fact.request_record_id(),
                ));
            }
        }
    }};
}

macro_rules! update_backfill_run {
    ($conn:expr, $run:expr, $processed_at:expr, $cursor:expr, $scanned_delta:expr, $succeeded_delta:expr, $skipped_delta:expr, $complete:expr $(,)?) => {{
        let scanned_count = checked_add($run.scanned_count, $scanned_delta)?;
        let succeeded_count = checked_add($run.succeeded_count, $succeeded_delta)?;
        let skipped_count = checked_add($run.skipped_count, $skipped_delta)?;
        let status = if $complete {
            CostUsdBackfillStatus::Completed
        } else {
            CostUsdBackfillStatus::Running
        };
        let affected = diesel_async::RunQueryDsl::execute(
            diesel::update(
                cost_usd_backfill_run::table
                    .filter(cost_usd_backfill_run::dsl::run_id.eq(&$run.run_id))
                    .filter(cost_usd_backfill_run::dsl::status.eq("RUNNING")),
            )
            .set((
                cost_usd_backfill_run::dsl::status.eq(status.as_str()),
                cost_usd_backfill_run::dsl::cursor_created_at.eq($cursor.map(|value| value.0)),
                cost_usd_backfill_run::dsl::cursor_request_record_id
                    .eq($cursor.map(|value| value.1)),
                cost_usd_backfill_run::dsl::scanned_count.eq(scanned_count),
                cost_usd_backfill_run::dsl::succeeded_count.eq(succeeded_count),
                cost_usd_backfill_run::dsl::skipped_count.eq(skipped_count),
                cost_usd_backfill_run::dsl::finished_at.eq($complete.then_some($processed_at)),
                cost_usd_backfill_run::dsl::updated_at.eq($processed_at),
            )),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("update USD backfill run", source))?;
        if affected != 1 {
            return Err(CostUsdRepositoryError::BackfillRunNotFound(
                $run.run_id.clone(),
            ));
        }
        let row = diesel_async::RunQueryDsl::load::<CostUsdBackfillRunRowDb>(
            cost_usd_backfill_run::table
                .filter(cost_usd_backfill_run::dsl::run_id.eq(&$run.run_id))
                .select(CostUsdBackfillRunRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("reload USD backfill run", source))?
        .into_iter()
        .next()
        .ok_or_else(|| CostUsdRepositoryError::BackfillRunNotFound($run.run_id.clone()))?;
        decode_run_row(row.from_db())?
    }};
}

#[derive(QueryableByName)]
struct BackfillCostFactRow {
    #[diesel(sql_type = BigInt)]
    request_record_id: i64,
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = Text)]
    rating_status: String,
    #[diesel(sql_type = Nullable<BigInt>)]
    pricing_at: Option<i64>,
    #[diesel(sql_type = Nullable<Text>)]
    currency_code: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    calculated_amount_picos: Option<i64>,
    #[diesel(sql_type = Nullable<BigInt>)]
    known_subtotal_amount_picos: Option<i64>,
    #[diesel(sql_type = Binary)]
    input_fingerprint: Vec<u8>,
    #[diesel(sql_type = Binary)]
    detail_sha256: Vec<u8>,
}

#[derive(QueryableByName)]
struct BackfillFxRow {
    #[diesel(sql_type = BigInt)]
    fact_id: i64,
    #[diesel(sql_type = BigInt)]
    observation_id: i64,
    #[diesel(sql_type = BigInt)]
    rate_numerator: i64,
    #[diesel(sql_type = BigInt)]
    rate_denominator: i64,
    #[diesel(sql_type = Text)]
    derivation: String,
    #[diesel(sql_type = Nullable<Text>)]
    provider: Option<String>,
    #[diesel(sql_type = Nullable<BigInt>)]
    published_at: Option<i64>,
    #[diesel(sql_type = BigInt)]
    observed_at: i64,
    #[diesel(sql_type = BigInt)]
    effective_at: i64,
}

#[derive(QueryableByName)]
struct BackfillUpperBoundRow {
    #[diesel(sql_type = BigInt)]
    created_at: i64,
    #[diesel(sql_type = BigInt)]
    request_record_id: i64,
}

#[derive(QueryableByName)]
struct BackfillRunLockRow {
    #[diesel(sql_type = Text)]
    #[allow(dead_code)]
    run_id: String,
}

impl super::CostUsdBackfillRunRepository {
    pub async fn capture_scan_upper_bound(
        database: &DatabaseRuntime,
    ) -> Result<Option<CostUsdBackfillScanUpperBound>, CostUsdRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, no_models, {
                        let row = diesel_async::RunQueryDsl::load::<BackfillUpperBoundRow>(
                            diesel::sql_query(
                                "SELECT created_at, request_record_id \
                                 FROM cost_fact \
                                 ORDER BY created_at DESC, request_record_id DESC \
                                 LIMIT 1",
                            ),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| {
                            super::db_error("capture USD backfill scan upper bound", source)
                        })?
                        .into_iter()
                        .next();
                        Ok(row.map(|row| CostUsdBackfillScanUpperBound {
                            created_at: row.created_at,
                            request_record_id: row.request_record_id,
                        }))
                    })
                })
            })
            .await
    }

    pub async fn process_batch(
        database: &DatabaseRuntime,
        input: ProcessCostUsdBackfillBatchInput,
    ) -> Result<CostUsdBackfillBatchResult, CostUsdRepositoryError> {
        if !(1..=MAX_COST_USD_BACKFILL_BATCH_SIZE).contains(&input.batch_size) {
            return Err(CostUsdRepositoryError::InvalidBackfillBatchSize);
        }
        if input.run_id.len() != 36 || input.processed_at < 0 {
            return Err(CostUsdRepositoryError::Integrity(
                "USD backfill batch identity or timestamp is invalid".to_string(),
            ));
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        models(_postgres_model, _sqlite_model),
                        {
                            conn.transaction(async move |conn| {
                                lock_running_backfill_runs!(conn, backend);
                                let run_row = diesel_async::RunQueryDsl::first::<
                                    CostUsdBackfillRunRowDb,
                                >(
                                    cost_usd_backfill_run::table
                                        .filter(
                                            cost_usd_backfill_run::dsl::run_id.eq(&input.run_id),
                                        )
                                        .select(CostUsdBackfillRunRowDb::as_select()),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| {
                                    super::db_error("load USD backfill batch run", source)
                                })?;
                                let Some(run_row) = run_row else {
                                    return Err(CostUsdRepositoryError::BackfillRunNotFound(
                                        input.run_id.clone(),
                                    ));
                                };
                                let run = decode_run_row(run_row.from_db())?;
                                if run.status != CostUsdBackfillStatus::Running
                                    || input.processed_at < run.started_at
                                {
                                    return Err(CostUsdRepositoryError::InvalidBackfillTransition(
                                        input.run_id.clone(),
                                    ));
                                }

                                let candidates = load_backfill_candidates!(
                                    conn,
                                    backend,
                                    &run,
                                    input.batch_size
                                );
                                if candidates.is_empty() {
                                    let cursor =
                                        run.cursor_created_at.zip(run.cursor_request_record_id);
                                    let updated = update_backfill_run!(
                                        conn,
                                        &run,
                                        input.processed_at,
                                        cursor,
                                        0,
                                        0,
                                        0,
                                        true,
                                    );
                                    return Ok(CostUsdBackfillBatchResult {
                                        run: updated,
                                        selected_count: 0,
                                        succeeded_count: 0,
                                        skipped_count: 0,
                                        succeeded_request_record_ids: Vec::new(),
                                    });
                                }

                                let mut succeeded_count = 0_i64;
                                let mut skipped_count = 0_i64;
                                let mut succeeded_request_record_ids = Vec::new();
                                for candidate in &candidates {
                                    let Some(source) = source_from_candidate(candidate)? else {
                                        skipped_count = checked_add(skipped_count, 1)?;
                                        continue;
                                    };
                                    let Some(fx) = resolve_historical_usd_fx!(
                                        conn,
                                        backend,
                                        source.currency().expect("eligible source has currency"),
                                        source.pricing_at(),
                                    )?
                                    else {
                                        skipped_count = checked_add(skipped_count, 1)?;
                                        continue;
                                    };
                                    let valuation = UsdValuation::from_source(&source, Some(fx))?;
                                    if valuation.available().is_none() {
                                        skipped_count = checked_add(skipped_count, 1)?;
                                        continue;
                                    }
                                    let fact = UsdCostFact::try_new(
                                        candidate.request_record_id,
                                        source,
                                        valuation,
                                        UsdCaptureSource::HistoricalBackfill,
                                        input.processed_at,
                                    )?;
                                    if insert_or_skip_historical_fact!(conn, &fact) {
                                        succeeded_count = checked_add(succeeded_count, 1)?;
                                        succeeded_request_record_ids
                                            .push(candidate.request_record_id);
                                    } else {
                                        skipped_count = checked_add(skipped_count, 1)?;
                                    }
                                }

                                let last = candidates.last().expect("non-empty batch");
                                let updated = update_backfill_run!(
                                    conn,
                                    &run,
                                    input.processed_at,
                                    Some((last.created_at, last.request_record_id)),
                                    i64::try_from(candidates.len()).map_err(|_| {
                                        CostUsdRepositoryError::Integrity(
                                            "USD backfill batch count exceeds i64".to_string(),
                                        )
                                    })?,
                                    succeeded_count,
                                    skipped_count,
                                    false,
                                );
                                Ok(CostUsdBackfillBatchResult {
                                    run: updated,
                                    selected_count: i64::try_from(candidates.len()).map_err(
                                        |_| {
                                            CostUsdRepositoryError::Integrity(
                                                "USD backfill batch count exceeds i64".to_string(),
                                            )
                                        },
                                    )?,
                                    succeeded_count,
                                    skipped_count,
                                    succeeded_request_record_ids,
                                })
                            })
                            .await
                        }
                    )
                })
            })
            .await
    }
}

fn source_from_candidate(
    candidate: &BackfillCostFactRow,
) -> Result<Option<UsdSourceCost>, CostUsdRepositoryError> {
    let (coverage, amount) = match candidate.rating_status.as_str() {
        "RATED" => (UsdCostCoverage::Complete, candidate.calculated_amount_picos),
        "PARTIALLY_RATED" => (
            UsdCostCoverage::Partial,
            candidate.known_subtotal_amount_picos,
        ),
        "UNRATED" | "NOT_BILLABLE" | "RATING_FAILED" => return Ok(None),
        _ => {
            return Err(CostUsdRepositoryError::Integrity(
                "CostFact rating status is outside the closed registry".to_string(),
            ));
        }
    };
    let Some(amount) = amount else {
        return Err(CostUsdRepositoryError::Integrity(
            "eligible CostFact has no source amount".to_string(),
        ));
    };
    let pricing_at = candidate.pricing_at.ok_or_else(|| {
        CostUsdRepositoryError::Integrity("eligible CostFact has no pricing timestamp".to_string())
    })?;
    let currency = candidate.currency_code.as_deref().ok_or_else(|| {
        CostUsdRepositoryError::Integrity("eligible CostFact has no source currency".to_string())
    })?;
    let currency = CurrencyCode::parse(currency)
        .map_err(|_| CostUsdRepositoryError::Integrity("CostFact currency is invalid".into()))?;
    let rating_fingerprint =
        RatingFingerprint::from_bytes(candidate.input_fingerprint.as_slice().try_into().map_err(
            |_| {
                CostUsdRepositoryError::Integrity(
                    "CostFact input fingerprint width is invalid".to_string(),
                )
            },
        )?);
    let detail_sha256 = candidate.detail_sha256.as_slice().try_into().map_err(|_| {
        CostUsdRepositoryError::Integrity("CostFact detail digest width is invalid".to_string())
    })?;
    Ok(Some(UsdSourceCost::try_new(
        coverage,
        Some(currency),
        Some(amount),
        pricing_at,
        rating_fingerprint,
        detail_sha256,
    )?))
}

fn checked_add(left: i64, right: i64) -> Result<i64, CostUsdRepositoryError> {
    left.checked_add(right).ok_or_else(|| {
        CostUsdRepositoryError::Integrity("USD backfill counter overflow".to_string())
    })
}
