//! Bounded atomic sub-batches with stable locking and finite failure isolation.
pub(in crate::statistics) mod accumulator;
mod budget;
mod writer;
pub(in crate::statistics) use budget::{
    check as check_budget, check_diesel as check_budget_diesel,
};

use super::{ingest_context::IngestContext, *};
use diesel::{
    QueryableByName,
    sql_types::{BigInt, Binary, Text},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

const MAX_REQUESTS: usize = 32;
const ROUND_BUDGET: Duration = Duration::from_secs(5);
const TRANSACTION_BUDGET: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Family {
    Request,
    Usage,
    ValuationSource,
    WalletSource,
    ValuationUsd,
    WalletUsd,
}
impl Family {
    pub(super) fn parse(family: &str, kind: &str) -> Result<Self, PersistenceError> {
        match (family, kind) {
            ("REQUEST", "NONE") => Ok(Self::Request),
            ("USAGE", "NONE") => Ok(Self::Usage),
            ("MONEY", "VALUATION_SOURCE") => Ok(Self::ValuationSource),
            ("MONEY", "WALLET_SOURCE") => Ok(Self::WalletSource),
            ("MONEY", "VALUATION_USD") => Ok(Self::ValuationUsd),
            ("MONEY", "WALLET_USD") => Ok(Self::WalletUsd),
            _ => Err(PersistenceError::DatabaseFatal(Some(
                "unknown statistics marker family".into(),
            ))),
        }
    }
    fn order(self) -> u8 {
        match self {
            Self::Request => 0,
            Self::Usage => 1,
            Self::ValuationSource => 2,
            Self::WalletSource => 3,
            Self::ValuationUsd => 4,
            Self::WalletUsd => 5,
        }
    }
    pub(super) fn money(kind: StatisticsMoneyKind, usd: bool) -> Self {
        match (kind, usd) {
            (StatisticsMoneyKind::Valuation, false) => Self::ValuationSource,
            (StatisticsMoneyKind::WalletDebit, false) => Self::WalletSource,
            (StatisticsMoneyKind::Valuation, true) => Self::ValuationUsd,
            (StatisticsMoneyKind::WalletDebit, true) => Self::WalletUsd,
        }
    }
}

#[derive(Clone, QueryableByName)]
pub(super) struct MarkerState {
    #[diesel(sql_type=Text)]
    pub(super) family: String,
    #[diesel(sql_type=Text)]
    pub(super) amount_kind: String,
    #[diesel(sql_type=Text)]
    pub(super) status: String,
    #[diesel(sql_type=Binary)]
    pub(super) source_fingerprint: Vec<u8>,
}
#[derive(QueryableByName)]
struct LockedRequest {
    #[diesel(sql_type=BigInt)]
    record_id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsBatchRequestResult {
    pub request_record_id: i64,
    pub outcomes: Vec<(StatisticsPendingItem, StatisticsIngestOutcome)>,
}
/// A bounded, disjoint pending split tree. Construction stays inside the
/// repository; resuming never repeats already attempted parent branches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatisticsBatchContinuation {
    stack: Vec<Vec<i64>>,
    remaining_attempts: usize,
    width_hint: usize,
}
impl StatisticsBatchContinuation {
    pub fn request_ids(&self) -> Vec<i64> {
        self.stack.iter().rev().flatten().copied().collect()
    }
}
/// Dispatch cancellation stops subsequent owners. Already accepted database
/// callbacks retain the opaque operation guard through transaction completion.
#[derive(Clone)]
pub struct StatisticsBatchControl {
    deadline: Instant,
    cancelled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    owner_guard: Option<std::sync::Arc<dyn Send + Sync>>,
}
impl StatisticsBatchControl {
    pub fn new(deadline: Instant) -> Self {
        Self {
            deadline,
            cancelled: Default::default(),
            owner_guard: None,
        }
    }
    pub fn cancel(&self) {
        self.cancelled
            .store(true, std::sync::atomic::Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(std::sync::atomic::Ordering::Acquire)
    }
    pub fn with_owner_guard<G: Send + Sync + 'static>(mut self, guard: std::sync::Arc<G>) -> Self {
        self.owner_guard = Some(guard);
        self
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatisticsBatchResult {
    pub committed: Vec<StatisticsBatchRequestResult>,
    pub failed: Vec<(i64, PersistenceError)>,
    pub deferred: Vec<i64>,
    pub attempts: usize,
    pub committed_sub_batches: usize,
    pub stopped_with: Option<PersistenceError>,
    pub continuation: Option<StatisticsBatchContinuation>,
}

#[derive(Clone, Default)]
struct Options {
    control: Option<StatisticsBatchControl>,
    split_prefix: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    #[cfg(any(test, feature = "test-support"))]
    test: StatisticsBatchTestOptions,
}
#[cfg(any(test, feature = "test-support"))]
#[derive(Clone, Default)]
pub struct StatisticsBatchTestOptions {
    pub fail_request_id: Option<i64>,
    pub fail_all_requests: bool,
    pub lose_commit_receipt: bool,
    pub disable_accumulator: bool,
    pub disable_collection: bool,
    pub expanded_row_budget: Option<usize>,
    pub fail_after_family: Option<usize>,
    pub pause_request_id: Option<i64>,
    pub entered: Option<std::sync::Arc<tokio::sync::Notify>>,
    pub resume: Option<std::sync::Arc<tokio::sync::Semaphore>>,
    pub transaction_budget: Option<Duration>,
    pub round_budget: Option<Duration>,
}
impl Options {
    fn accumulate(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        if self.test.disable_accumulator {
            return false;
        }
        true
    }
    fn collect(&self) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        if self.test.disable_collection {
            return false;
        }
        true
    }
    fn row_budget(&self) -> usize {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(value) = self.test.expanded_row_budget {
            return value;
        }
        super::ingest_budget::MAX_BATCH_EXPANDED_ROWS
    }
    fn transaction_budget(&self) -> Duration {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(value) = self.test.transaction_budget {
            return value;
        }
        TRANSACTION_BUDGET
    }
    fn round_budget(&self) -> Duration {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(value) = self.test.round_budget {
            return value;
        }
        ROUND_BUDGET
    }
    async fn after_family(&self, _id: i64, _ordinal: usize) -> Result<(), PersistenceError> {
        #[cfg(any(test, feature = "test-support"))]
        {
            if self.test.pause_request_id == Some(_id) && _ordinal == 1 {
                if let Some(entered) = &self.test.entered {
                    entered.notify_one();
                }
                if let Some(resume) = &self.test.resume {
                    resume
                        .acquire()
                        .await
                        .map_err(|_| {
                            PersistenceError::InternalServerError(Some(
                                "test barrier closed".into(),
                            ))
                        })?
                        .forget();
                }
            }
            if (self.test.fail_all_requests || self.test.fail_request_id == Some(_id))
                && self.test.fail_after_family == Some(_ordinal)
            {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "injected batch request failure".into(),
                )));
            }
        }
        Ok(())
    }
}

async fn invoke<C>(
    conn: &mut C,
    context: &mut IngestContext,
    family: Family,
    now: i64,
) -> Result<StatisticsIngestOutcome, PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: 'static
        + diesel::backend::DieselReserveSpecialization
        + diesel::sql_types::HasSqlType<diesel::sql_types::BigInt>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Text>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Binary>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Bool>,
    i64: diesel::deserialize::FromSql<diesel::sql_types::BigInt, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::BigInt, C::Backend>,
    String: diesel::deserialize::FromSql<diesel::sql_types::Text, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
    str: diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
    Vec<u8>: diesel::deserialize::FromSql<diesel::sql_types::Binary, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::Binary, C::Backend>,
    bool: diesel::deserialize::FromSql<diesel::sql_types::Bool, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::Bool, C::Backend>,
{
    accumulator::family(family, invoke_core(conn, context, family, now)).await
}

async fn invoke_core<C>(
    conn: &mut C,
    context: &mut IngestContext,
    family: Family,
    now: i64,
) -> Result<StatisticsIngestOutcome, PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: 'static
        + diesel::backend::DieselReserveSpecialization
        + diesel::sql_types::HasSqlType<diesel::sql_types::BigInt>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Text>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Binary>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Bool>,
    i64: diesel::deserialize::FromSql<diesel::sql_types::BigInt, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::BigInt, C::Backend>,
    String: diesel::deserialize::FromSql<diesel::sql_types::Text, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
    str: diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
    Vec<u8>: diesel::deserialize::FromSql<diesel::sql_types::Binary, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::Binary, C::Backend>,
    bool: diesel::deserialize::FromSql<diesel::sql_types::Bool, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::Bool, C::Backend>,
{
    check_budget()?;
    match family {
        Family::Request => {
            StatisticsRepository::ingest_request_on_connection(conn, context, now).await
        }
        Family::Usage => StatisticsRepository::ingest_usage_on_connection(conn, context, now).await,
        other => {
            let (kind, usd) = match other {
                Family::ValuationSource => (StatisticsMoneyKind::Valuation, false),
                Family::WalletSource => (StatisticsMoneyKind::WalletDebit, false),
                Family::ValuationUsd => (StatisticsMoneyKind::Valuation, true),
                Family::WalletUsd => (StatisticsMoneyKind::WalletDebit, true),
                _ => unreachable!(),
            };
            StatisticsRepository::ingest_money_on_connection(conn, context, kind, usd, now).await
        }
    }
}

async fn execute<C>(
    conn: &mut C,
    ids: &[i64],
    selected: Option<Family>,
    epoch: i64,
    now: i64,
    postgres: bool,
    summary_enabled: bool,
    options: &Options,
) -> Result<Vec<StatisticsBatchRequestResult>, PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: 'static
        + diesel::backend::DieselReserveSpecialization
        + diesel::sql_types::HasSqlType<diesel::sql_types::BigInt>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Text>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Binary>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Bool>,
    i64: diesel::deserialize::FromSql<diesel::sql_types::BigInt, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::BigInt, C::Backend>,
    String: diesel::deserialize::FromSql<diesel::sql_types::Text, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
    str: diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
    Vec<u8>: diesel::deserialize::FromSql<diesel::sql_types::Binary, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::Binary, C::Backend>,
    bool: diesel::deserialize::FromSql<diesel::sql_types::Bool, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::Bool, C::Backend>,
{
    accumulator::scope(
        epoch == STATISTICS_SCHEMA_EPOCH && options.accumulate(),
        ids.len(),
        options.row_budget(),
        options.collect(),
        execute_inner(
            conn,
            ids,
            selected,
            epoch,
            now,
            postgres,
            summary_enabled,
            options,
        ),
    )
    .await
}

async fn execute_inner<C>(
    conn: &mut C,
    ids: &[i64],
    selected: Option<Family>,
    epoch: i64,
    now: i64,
    postgres: bool,
    summary_enabled: bool,
    options: &Options,
) -> Result<Vec<StatisticsBatchRequestResult>, PersistenceError>
where
    C: diesel_async::AsyncConnection + Send,
    C::Backend: 'static
        + diesel::backend::DieselReserveSpecialization
        + diesel::sql_types::HasSqlType<diesel::sql_types::BigInt>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Text>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Binary>
        + diesel::sql_types::HasSqlType<diesel::sql_types::Bool>,
    i64: diesel::deserialize::FromSql<diesel::sql_types::BigInt, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::BigInt, C::Backend>,
    String: diesel::deserialize::FromSql<diesel::sql_types::Text, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
    str: diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
    Vec<u8>: diesel::deserialize::FromSql<diesel::sql_types::Binary, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::Binary, C::Backend>,
    bool: diesel::deserialize::FromSql<diesel::sql_types::Bool, C::Backend>
        + diesel::serialize::ToSql<diesel::sql_types::Bool, C::Backend>,
{
    check_budget()?;
    if epoch == STATISTICS_SCHEMA_EPOCH {
        if postgres {
            diesel_async::RunQueryDsl::execute(
                diesel::sql_query("SELECT id FROM statistics_rebuild_state WHERE id=1 FOR SHARE"),
                &mut *conn,
            )
            .await
            .map_err(PersistenceError::from)?;
        }
        let mut sorted = ids.to_vec();
        sorted.sort_unstable();
        for id in sorted {
            check_budget()?;
            let sql = if postgres {
                "SELECT record_id FROM request_record WHERE record_id=$1 FOR UPDATE"
            } else {
                "SELECT record_id FROM request_record WHERE record_id=$1"
            };
            let row = diesel_async::RunQueryDsl::get_result::<LockedRequest>(
                diesel::sql_query(sql).bind::<BigInt, _>(id),
                &mut *conn,
            )
            .await
            .map_err(PersistenceError::from)?;
            if row.record_id != id {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "request lock identity differs".into(),
                )));
            }
        }
    }
    if summary_enabled {
        super::summary::prelock_shards(conn, ids, postgres).await?;
    }
    let mut contexts = BTreeMap::new();
    let mut families = BTreeMap::new();
    for id in ids {
        let mut context = IngestContext::new(*id, epoch);
        let chosen = if let Some(selected) = selected {
            vec![selected]
        } else {
            check_budget()?;
            let markers=diesel_async::RunQueryDsl::load::<MarkerState>(diesel::sql_query("SELECT family,amount_kind,status,source_fingerprint FROM statistics_ingest_state WHERE request_record_id=$1 AND schema_epoch=$2 ORDER BY family,amount_kind LIMIT 7").bind::<BigInt,_>(*id).bind::<BigInt,_>(epoch), &mut *conn).await.map_err(PersistenceError::from)?;
            if markers.len() > 6 {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "too many statistics markers".into(),
                )));
            }
            let mut chosen = Vec::new();
            for marker in &markers {
                if !matches!(
                    marker.status.as_str(),
                    "PENDING" | "INGESTED" | "AWAITING_USD"
                ) || (epoch == STATISTICS_SCHEMA_EPOCH && marker.source_fingerprint.len() != 32)
                {
                    return Err(PersistenceError::DatabaseFatal(Some(
                        "invalid statistics marker snapshot".into(),
                    )));
                }
                chosen.push(Family::parse(&marker.family, &marker.amount_kind)?);
            }
            chosen.sort_by_key(|family| family.order());
            context.set_markers(markers);
            chosen
        };
        families.insert(*id, chosen);
        contexts.insert(*id, context);
    }
    // The finite hot bulk loader freezes all operational graphs under the
    // already acquired locks. Do not carry contexts beyond this transaction.
    if selected.is_none() && epoch == STATISTICS_SCHEMA_EPOCH {
        let work = ids
            .iter()
            .copied()
            .filter(|id| !families[id].is_empty())
            .collect::<Vec<_>>();
        if !work.is_empty() {
            check_budget()?;
            let sources = operations_projection::load_batch(conn, &work).await?;
            if let Some(prefix) = accumulator::preflight(&sources)? {
                options
                    .split_prefix
                    .store(prefix, std::sync::atomic::Ordering::Relaxed);
                return Err(PersistenceError::StatisticsBatchBudgetExceeded);
            }
            for source in sources {
                let id = source.request.dimensions().request_record_id;
                contexts
                    .get_mut(&id)
                    .expect("selected request")
                    .set_operations(source);
            }
        }
    }
    let mut result = Vec::new();
    for id in ids {
        let mut context = contexts.remove(id).expect("selected request");
        let mut outcomes = Vec::new();
        for (index, family) in families
            .remove(id)
            .expect("selected family")
            .into_iter()
            .enumerate()
        {
            let outcome = invoke(conn, &mut context, family, now).await?;
            if outcome == StatisticsIngestOutcome::Pending && context.marker_completed(family) {
                return Err(PersistenceError::DatabaseFatal(Some(
                    "completed statistics marker lost its source".into(),
                )));
            }
            let (name, kind) = match family {
                Family::Request => ("REQUEST", "NONE"),
                Family::Usage => ("USAGE", "NONE"),
                Family::ValuationSource => ("MONEY", "VALUATION_SOURCE"),
                Family::WalletSource => ("MONEY", "WALLET_SOURCE"),
                Family::ValuationUsd => ("MONEY", "VALUATION_USD"),
                Family::WalletUsd => ("MONEY", "WALLET_USD"),
            };
            outcomes.push((
                StatisticsPendingItem {
                    request_record_id: *id,
                    family: name.into(),
                    amount_kind: kind.into(),
                },
                outcome,
            ));
            options.after_family(*id, index + 1).await?;
            check_budget()?;
        }
        result.push(StatisticsBatchRequestResult {
            request_record_id: *id,
            outcomes,
        });
    }
    accumulator::flush(conn).await?;
    check_budget()?;
    Ok(result)
}

struct AttemptError {
    cause: PersistenceError,
    uncertain: bool,
    split_prefix: usize,
}

async fn attempt(
    database: &DatabaseRuntime,
    ids: Vec<i64>,
    selected: Option<Family>,
    now: i64,
    mut options: Options,
    round_deadline: Option<Instant>,
) -> Result<Vec<StatisticsBatchRequestResult>, AttemptError> {
    // Only a scalar sizing hint leaves the owner; transaction-local sources
    // and prepared contributions are always discarded on rollback.
    options.split_prefix = Default::default();
    let split_prefix = options.split_prefix.clone();
    let uncertain_receipt = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let observed_receipt = uncertain_receipt.clone();
    let epoch = statistics_epoch(database);
    let operation_deadline = database.operation_deadline();
    let summary_enabled = database.statistics_summary_enabled();
    let duration =
        (ids.len() > 1).then(|| options.transaction_budget().min(operation_deadline / 2));
    database
        .run_projection_db(move |connection| {
            Box::pin(async move {
                let _owner_guard = options
                    .control
                    .as_ref()
                    .and_then(|control| control.owner_guard.clone());
                if options
                    .control
                    .as_ref()
                    .is_some_and(StatisticsBatchControl::is_cancelled)
                    || round_deadline.is_some_and(|deadline| Instant::now() >= deadline)
                {
                    return Err(PersistenceError::StatisticsBatchBudgetExceeded);
                }
                let postgres =
                    matches!(&*connection, crate::runtime::RuntimeConnection::Postgres(_));
                budget::scope(duration, async move {
                    let body_result = std::sync::Arc::new(std::sync::Mutex::new(None));
                    let observed = body_result.clone();
                    #[cfg(any(test, feature = "test-support"))]
                    let lose_commit_receipt = options.test.lose_commit_receipt;
                    let result = async_db_execute!(
                        connection as conn,
                        no_models,
                        write_transaction(PersistenceError),
                        async move |conn| {
                            if let Some(duration) = duration {
                                if postgres {
                                    let timeout =
                                        duration.as_millis().max(1).min(u128::from(u32::MAX));
                                    diesel_async::RunQueryDsl::execute(
                                        diesel::sql_query(format!(
                                            "SET LOCAL statement_timeout = {timeout}"
                                        )),
                                        &mut *conn,
                                    )
                                    .await
                                    .map_err(PersistenceError::from)?;
                                }
                            }
                            let result = execute(
                                conn,
                                &ids,
                                selected,
                                epoch,
                                now,
                                postgres,
                                summary_enabled,
                                &options,
                            )
                            .await;
                            *observed.lock().unwrap() =
                                Some(result.as_ref().map(|_| ()).map_err(Clone::clone));
                            result
                        }
                    );
                    let uncertain = result.as_ref().err().is_some_and(|error| {
                        match body_result.lock().unwrap().as_ref() {
                            Some(Ok(())) => true, // body succeeded, commit acknowledgement failed
                            Some(Err(body_error)) => body_error != error, // rollback failed
                            None => false,
                        }
                    });
                    #[cfg(any(test, feature = "test-support"))]
                    let uncertain = uncertain || (lose_commit_receipt && result.is_ok());
                    if uncertain {
                        observed_receipt.store(true, std::sync::atomic::Ordering::Release);
                    }
                    #[cfg(any(test, feature = "test-support"))]
                    if lose_commit_receipt && result.is_ok() {
                        return Err(PersistenceError::Execution {
                            backend: if postgres {
                                crate::runtime::DatabaseBackendKind::Postgres
                            } else {
                                crate::runtime::DatabaseBackendKind::Sqlite
                            },
                            workload: crate::runtime::DatabaseWorkload::Background,
                        });
                    }
                    result
                })
                .await
            })
        })
        .await
        .map_err(|cause| AttemptError {
            cause,
            uncertain: uncertain_receipt.load(std::sync::atomic::Ordering::Acquire),
            split_prefix: split_prefix.load(std::sync::atomic::Ordering::Relaxed),
        })
}

pub(super) async fn ingest_selected(
    database: &DatabaseRuntime,
    id: i64,
    family: Family,
    now: i64,
) -> Result<StatisticsIngestOutcome, PersistenceError> {
    let result = attempt(
        database,
        vec![id],
        Some(family),
        now,
        Options::default(),
        None,
    )
    .await
    .map_err(|error| error.cause)?;
    Ok(result
        .into_iter()
        .next()
        .expect("one selected request")
        .outcomes
        .into_iter()
        .next()
        .expect("one selected family")
        .1)
}

fn stop_error(error: &PersistenceError) -> bool {
    matches!(
        error,
        PersistenceError::ShuttingDown
            | PersistenceError::NestedOperation
            | PersistenceError::QueueFull { .. }
            | PersistenceError::AcquireTimeout { .. }
            | PersistenceError::PoolAcquire { .. }
            | PersistenceError::OperationDeadlineExceeded { .. }
            | PersistenceError::ResultChannelClosed
            | PersistenceError::Execution { .. }
    )
}

async fn run(
    database: &DatabaseRuntime,
    ids: Vec<i64>,
    now: i64,
    options: Options,
) -> Result<StatisticsBatchResult, PersistenceError> {
    if ids.is_empty()
        || ids.len() > MAX_REQUESTS
        || now < 0
        || ids.iter().any(|id| *id <= 0)
        || ids.iter().copied().collect::<BTreeSet<_>>().len() != ids.len()
    {
        return Err(PersistenceError::ParamInvalid(Some(
            "invalid statistics batch".into(),
        )));
    }
    #[cfg(not(any(test, feature = "test-support")))]
    if statistics_epoch(database) != STATISTICS_SCHEMA_EPOCH {
        return Err(PersistenceError::DatabaseFatal(Some(
            "batch requires current statistics epoch".into(),
        )));
    }
    let work = StatisticsBatchContinuation {
        remaining_attempts: 2 * ids.len() - 1,
        stack: vec![ids],
        width_hint: MAX_REQUESTS,
    };
    run_work(database, work, now, options).await
}
async fn run_work(
    database: &DatabaseRuntime,
    mut work: StatisticsBatchContinuation,
    now: i64,
    options: Options,
) -> Result<StatisticsBatchResult, PersistenceError> {
    let pending = work.request_ids();
    if pending.is_empty()
        || pending.len() > MAX_REQUESTS
        || pending.iter().any(|id| *id <= 0)
        || pending.iter().copied().collect::<BTreeSet<_>>().len() != pending.len()
        || work.remaining_attempts == 0
        || work.remaining_attempts > 2 * MAX_REQUESTS - 1
        || work.width_hint == 0
        || work.width_hint > MAX_REQUESTS
        || now < 0
    {
        return Err(PersistenceError::ParamInvalid(Some(
            "invalid statistics continuation".into(),
        )));
    }
    let deadline = options.control.as_ref().map_or_else(
        || Instant::now() + options.round_budget(),
        |control| control.deadline,
    );
    let mut report = StatisticsBatchResult::default();
    while let Some(ids) = work.stack.pop() {
        if Instant::now() >= deadline
            || options
                .control
                .as_ref()
                .is_some_and(StatisticsBatchControl::is_cancelled)
        {
            work.stack.push(ids);
            report.deferred = work.request_ids();
            report.continuation = Some(work);
            break;
        }
        // A previous preflight can size untouched branches without loading
        // their graphs merely to reject them. This remains the same bounded
        // binary split tree; every accepted child rechecks its own sources.
        if ids.len() > work.width_hint {
            let middle = ids.len() / 2;
            work.stack.push(ids[middle..].to_vec());
            work.stack.push(ids[..middle].to_vec());
            continue;
        }
        if work.remaining_attempts == 0 {
            return Err(PersistenceError::DatabaseFatal(Some(
                "statistics split attempt bound exhausted".into(),
            )));
        }
        work.remaining_attempts -= 1;
        report.attempts += 1;
        match attempt(
            database,
            ids.clone(),
            None,
            now,
            options.clone(),
            Some(deadline),
        )
        .await
        {
            Ok(result) => {
                report.committed.extend(result);
                report.committed_sub_batches += 1;
            }
            Err(error) if error.uncertain || stop_error(&error.cause) => {
                report.stopped_with = Some(error.cause);
                report.deferred.extend(ids);
                while let Some(ids) = work.stack.pop() {
                    report.deferred.extend(ids);
                }
                break;
            }
            Err(error)
                if matches!(error.cause, PersistenceError::StatisticsBatchBudgetExceeded)
                    && (Instant::now() >= deadline
                        || options
                            .control
                            .as_ref()
                            .is_some_and(StatisticsBatchControl::is_cancelled)) =>
            {
                // An interrupted branch supplies no isolation decision. Keep
                // it beside its untouched siblings, without spending their
                // finite split budget or restarting the attempted prefix.
                work.remaining_attempts += 1;
                work.stack.push(ids);
                report.deferred = work.request_ids();
                report.continuation = Some(work);
                break;
            }
            Err(error) if ids.len() == 1 => report.failed.push((ids[0], error.cause)),
            Err(error) => {
                if error.split_prefix > 0 && error.split_prefix < ids.len() {
                    work.width_hint = work.width_hint.min(error.split_prefix);
                }
                let middle = ids.len() / 2;
                work.stack.push(ids[middle..].to_vec());
                work.stack.push(ids[..middle].to_vec());
            }
        }
    }
    Ok(report)
}

impl StatisticsRepository {
    pub async fn ingest_request_batch(
        database: &DatabaseRuntime,
        ids: Vec<i64>,
        now: i64,
    ) -> Result<StatisticsBatchResult, PersistenceError> {
        run(database, ids, now, Options::default()).await
    }
    pub async fn ingest_request_batch_controlled(
        database: &DatabaseRuntime,
        ids: Vec<i64>,
        now: i64,
        control: StatisticsBatchControl,
    ) -> Result<StatisticsBatchResult, PersistenceError> {
        run(
            database,
            ids,
            now,
            Options {
                control: Some(control),
                ..Default::default()
            },
        )
        .await
    }
    pub async fn resume_request_batch(
        database: &DatabaseRuntime,
        work: StatisticsBatchContinuation,
        now: i64,
        control: StatisticsBatchControl,
    ) -> Result<StatisticsBatchResult, PersistenceError> {
        if statistics_epoch(database) != STATISTICS_SCHEMA_EPOCH {
            return Err(PersistenceError::DatabaseFatal(Some(
                "batch requires current statistics epoch".into(),
            )));
        }
        run_work(
            database,
            work,
            now,
            Options {
                control: Some(control),
                ..Default::default()
            },
        )
        .await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn test_resume_request_batch(
        database: &DatabaseRuntime,
        work: StatisticsBatchContinuation,
        now: i64,
        options: StatisticsBatchTestOptions,
    ) -> Result<StatisticsBatchResult, PersistenceError> {
        run_work(
            database,
            work,
            now,
            Options {
                test: options,
                ..Default::default()
            },
        )
        .await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn test_ingest_request_batch_controlled(
        database: &DatabaseRuntime,
        ids: Vec<i64>,
        now: i64,
        control: StatisticsBatchControl,
        options: StatisticsBatchTestOptions,
    ) -> Result<StatisticsBatchResult, PersistenceError> {
        run(
            database,
            ids,
            now,
            Options {
                control: Some(control),
                test: options,
                ..Default::default()
            },
        )
        .await
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn test_ingest_request_batch(
        database: &DatabaseRuntime,
        ids: Vec<i64>,
        now: i64,
        options: StatisticsBatchTestOptions,
    ) -> Result<StatisticsBatchResult, PersistenceError> {
        run(
            database,
            ids,
            now,
            Options {
                test: options,
                ..Default::default()
            },
        )
        .await
    }
}
