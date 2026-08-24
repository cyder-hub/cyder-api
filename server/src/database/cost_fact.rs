use std::collections::BTreeMap;

use chrono::Utc;
use diesel::prelude::*;
use serde::Serialize;
use thiserror::Error;

use super::{
    error::PersistenceError,
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};
use crate::{
    cost::{
        promotion::{PromotionMultiplier, PromotionSnapshot, PromotionTarget},
        rate_card::{ChargeTrigger, CurrencyCode, RateCardConfigCandidate},
        rating::{
            COST_FACT_SCHEMA_VERSION, CostFactDraft, CostFactIssue, CostFactLine,
            CostFactValidationError, MoneyPicos, RATING_ENGINE_VERSION, RateCardBindingSnapshot,
            RateCardVersionSnapshot, RatingContextSnapshot, RatingContextState, RatingFingerprint,
            RatingIssueCode, RatingStatus, RatingTrigger,
        },
    },
    db_object_no_default,
    schema::enum_def::ModelKind,
    usage::UsageEvidenceSource,
    utils::ID_GENERATOR,
};

/// Parent + both child collections are loaded in exactly three SQL statements.
pub const COST_FACT_AGGREGATE_QUERY_COUNT: usize = 3;

db_object_no_default! {
    #[derive(Queryable, QueryableByName, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = cost_fact)]
    pub struct CostFactRow {
        pub(crate) id: i64,
        pub(crate) request_record_id: i64,
        pub(crate) revision: i64,
        pub(crate) trigger: String,
        pub(crate) reason: Option<String>,
        pub(crate) status: String,
        pub(crate) pricing_at: Option<i64>,
        pub(crate) schema_version: i16,
        pub(crate) engine_version: i16,
        pub(crate) input_fingerprint: String,
        pub(crate) context_state: Option<String>,
        pub(crate) provider_id: Option<i64>,
        pub(crate) model_id: Option<i64>,
        pub(crate) source_id: Option<i64>,
        pub(crate) binding_revision: Option<i64>,
        pub(crate) rate_card_id: Option<i64>,
        pub(crate) version_id: Option<i64>,
        pub(crate) version_number: Option<i64>,
        pub(crate) version_revision: Option<i64>,
        pub(crate) version_model_kind: Option<ModelKind>,
        pub(crate) version_currency_code: Option<String>,
        pub(crate) version_effective_from: Option<i64>,
        pub(crate) version_config_json: Option<String>,
        pub(crate) promotion_id: Option<i64>,
        pub(crate) promotion_revision: Option<i64>,
        pub(crate) promotion_scope: Option<String>,
        pub(crate) promotion_target_id: Option<i64>,
        pub(crate) promotion_multiplier_ppm: Option<i64>,
        pub(crate) promotion_starts_at: Option<i64>,
        pub(crate) promotion_ends_at: Option<i64>,
        pub(crate) calculated_currency_code: Option<String>,
        pub(crate) calculated_amount_picos: Option<i64>,
        pub(crate) known_subtotal_currency_code: Option<String>,
        pub(crate) known_subtotal_amount_picos: Option<i64>,
        pub(crate) created_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = cost_fact_line)]
    #[diesel(primary_key(cost_fact_id, ordinal))]
    pub struct CostFactLineRow {
        pub(crate) cost_fact_id: i64,
        pub(crate) ordinal: i16,
        pub(crate) meter: String,
        pub(crate) usage_quantity: Option<i64>,
        pub(crate) usage_source: Option<String>,
        pub(crate) band_min_total_input_tokens: i64,
        pub(crate) band_is_tier: bool,
        pub(crate) quoted_amount_picos: i64,
        pub(crate) pricing_quantity: i64,
        pub(crate) charge_trigger: Option<String>,
        pub(crate) trigger_matched: Option<bool>,
        pub(crate) tou_weekday: Option<i16>,
        pub(crate) tou_start_minute: Option<i16>,
        pub(crate) tou_end_minute: Option<i16>,
        pub(crate) tou_multiplier_ppm: i64,
        pub(crate) promotion_multiplier_ppm: i64,
        pub(crate) currency_code: String,
        pub(crate) amount_picos: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone)]
    #[diesel(table_name = cost_fact_issue)]
    #[diesel(primary_key(cost_fact_id, ordinal))]
    pub struct CostFactIssueRow {
        pub(crate) cost_fact_id: i64,
        pub(crate) ordinal: i16,
        pub(crate) code: String,
        pub(crate) meter: Option<String>,
        pub(crate) rule_id: Option<i64>,
        pub(crate) safe_message: Option<String>,
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PersistedCostFact {
    pub id: i64,
    pub request_record_id: i64,
    pub revision: i64,
    pub created_at: i64,
    pub fact: CostFactDraft,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppendCostFactResult {
    pub aggregate: PersistedCostFact,
    pub created: bool,
}

#[derive(Debug, Error)]
pub enum CostFactRepositoryError {
    #[error(transparent)]
    Validation(#[from] CostFactValidationError),
    #[error("RequestRecord {0} does not exist")]
    RequestRecordNotFound(i64),
    #[error("initial CostFact already exists for RequestRecord {0}")]
    InitialAlreadyExists(i64),
    #[error("manual rerating requires an initial CostFact for RequestRecord {0}")]
    InitialMissing(i64),
    #[error("CostFact trigger does not match the append operation")]
    TriggerMismatch,
    #[error("persisted CostFact integrity violation: {0}")]
    Integrity(String),
    #[error("CostFact database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

fn db_error(operation: &'static str, source: diesel::result::Error) -> CostFactRepositoryError {
    CostFactRepositoryError::Database { operation, source }
}

impl From<diesel::result::Error> for CostFactRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("transaction", source)
    }
}

fn integrity(message: impl Into<String>) -> CostFactRepositoryError {
    CostFactRepositoryError::Integrity(message.into())
}

pub struct CostFactRepository;

#[derive(QueryableByName)]
struct RequestRecordLockRow {
    #[diesel(sql_type = diesel::sql_types::BigInt)]
    record_id: i64,
}

macro_rules! lock_request_record {
    ($conn:expr, $backend:expr, $request_record_id:expr) => {{
        let locked = match $backend {
            DatabaseBackendKind::Postgres => {
                diesel_async::RunQueryDsl::get_result::<RequestRecordLockRow>(
                    diesel::sql_query(format!(
                        "SELECT record_id FROM request_record \
                         WHERE record_id = {} FOR UPDATE",
                        $request_record_id
                    )),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(|source| db_error("lock RequestRecord for CostFact append", source))?
                .map(|row| row.record_id)
            }
            DatabaseBackendKind::Sqlite => {
                // A zero-row write acquires SQLite's transaction-wide writer lock
                // without firing the append-only CostFact trigger.
                diesel_async::RunQueryDsl::execute(
                    diesel::update(cost_fact::table.filter(cost_fact::dsl::id.eq(i64::MIN)))
                        .set(cost_fact::dsl::id.eq(i64::MIN)),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("acquire SQLite CostFact append lock", source))?;
                diesel_async::RunQueryDsl::first::<i64>(
                    request_record::table
                        .filter(request_record::dsl::record_id.eq($request_record_id))
                        .select(request_record::dsl::record_id),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(|source| db_error("find RequestRecord for CostFact append", source))?
            }
        };
        if locked != Some($request_record_id) {
            return Err(CostFactRepositoryError::RequestRecordNotFound(
                $request_record_id,
            ));
        }
    }};
}

macro_rules! load_one_aggregate {
    ($conn:expr, $parent:expr) => {{
        let parent = $parent;
        let lines = diesel_async::RunQueryDsl::load::<CostFactLineRowDb>(
            cost_fact_line::table
                .filter(cost_fact_line::dsl::cost_fact_id.eq(parent.id))
                .order(cost_fact_line::dsl::ordinal.asc())
                .select(CostFactLineRowDb::as_select()),
            $conn,
        )
        .await
        .map_err(|source| db_error("load CostFact lines", source))?
        .into_iter()
        .map(|row| row.from_db())
        .collect::<Vec<_>>();
        let issues = diesel_async::RunQueryDsl::load::<CostFactIssueRowDb>(
            cost_fact_issue::table
                .filter(cost_fact_issue::dsl::cost_fact_id.eq(parent.id))
                .order(cost_fact_issue::dsl::ordinal.asc())
                .select(CostFactIssueRowDb::as_select()),
            $conn,
        )
        .await
        .map_err(|source| db_error("load CostFact issues", source))?
        .into_iter()
        .map(|row| row.from_db())
        .collect::<Vec<_>>();
        decode_aggregate(parent, lines, issues)
    }};
}

impl CostFactRepository {
    pub async fn append_initial(
        database: &DatabaseRuntime,
        request_record_id: i64,
        fact: &CostFactDraft,
    ) -> Result<AppendCostFactResult, CostFactRepositoryError> {
        Self::append(
            database,
            request_record_id,
            fact,
            RatingTrigger::Initial,
            None,
        )
        .await
    }

    pub async fn append_manual(
        database: &DatabaseRuntime,
        request_record_id: i64,
        fact: &CostFactDraft,
    ) -> Result<AppendCostFactResult, CostFactRepositoryError> {
        Self::append(
            database,
            request_record_id,
            fact,
            RatingTrigger::ManualRerate,
            None,
        )
        .await
    }

    #[cfg(test)]
    pub(crate) async fn append_initial_at(
        database: &DatabaseRuntime,
        request_record_id: i64,
        fact: &CostFactDraft,
        created_at: i64,
    ) -> Result<AppendCostFactResult, CostFactRepositoryError> {
        Self::append(
            database,
            request_record_id,
            fact,
            RatingTrigger::Initial,
            Some(created_at),
        )
        .await
    }

    #[cfg(test)]
    pub(crate) async fn append_manual_at(
        database: &DatabaseRuntime,
        request_record_id: i64,
        fact: &CostFactDraft,
        created_at: i64,
    ) -> Result<AppendCostFactResult, CostFactRepositoryError> {
        Self::append(
            database,
            request_record_id,
            fact,
            RatingTrigger::ManualRerate,
            Some(created_at),
        )
        .await
    }

    async fn append(
        database: &DatabaseRuntime,
        request_record_id: i64,
        fact: &CostFactDraft,
        expected_trigger: RatingTrigger,
        forced_created_at: Option<i64>,
    ) -> Result<AppendCostFactResult, CostFactRepositoryError> {
        if request_record_id <= 0 {
            return Err(CostFactRepositoryError::RequestRecordNotFound(
                request_record_id,
            ));
        }
        if fact.trigger() != expected_trigger {
            return Err(CostFactRepositoryError::TriggerMismatch);
        }
        let fact = fact.clone();
        let input_fingerprint = fact.input_fingerprint().as_hex();
        let cost_fact_id = ID_GENERATOR.generate_id();
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_request_record!(conn, backend, request_record_id);

                            let existing = diesel_async::RunQueryDsl::first::<CostFactRowDb>(
                                cost_fact::table
                                    .filter(cost_fact::dsl::request_record_id.eq(request_record_id))
                                    .filter(
                                        cost_fact::dsl::input_fingerprint.eq(&input_fingerprint),
                                    )
                                    .select(CostFactRowDb::as_select()),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("find CostFact fingerprint", source))?
                            .map(|row| row.from_db());
                            if let Some(parent) = existing {
                                let aggregate = load_one_aggregate!(conn, parent)?;
                                return Ok(AppendCostFactResult {
                                    aggregate,
                                    created: false,
                                });
                            }

                            let latest_revision = diesel_async::RunQueryDsl::first::<Option<i64>>(
                                cost_fact::table
                                    .filter(cost_fact::dsl::request_record_id.eq(request_record_id))
                                    .select(diesel::dsl::max(cost_fact::dsl::revision)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("load latest CostFact revision", source))?
                            .unwrap_or(0);
                            let revision = latest_revision.checked_add(1).ok_or_else(|| {
                                integrity(format!(
                                    "RequestRecord {request_record_id} exhausted CostFact revisions"
                                ))
                            })?;
                            match expected_trigger {
                                RatingTrigger::Initial if latest_revision != 0 => {
                                    return Err(CostFactRepositoryError::InitialAlreadyExists(
                                        request_record_id,
                                    ));
                                }
                                RatingTrigger::ManualRerate if latest_revision == 0 => {
                                    return Err(CostFactRepositoryError::InitialMissing(
                                        request_record_id,
                                    ));
                                }
                                RatingTrigger::Initial | RatingTrigger::ManualRerate => {}
                            }
                            let created_at = forced_created_at
                                .unwrap_or_else(|| Utc::now().timestamp_millis().max(0));
                            let (parent, lines, issues) = encode_aggregate(
                                cost_fact_id,
                                request_record_id,
                                revision,
                                created_at,
                                &fact,
                            )?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(cost_fact::table)
                                    .values(CostFactRowDb::to_db(&parent)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert CostFact", source))?;
                            if affected != 1 {
                                return Err(integrity("CostFact parent insert affected no row"));
                            }
                            for line in &lines {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(cost_fact_line::table)
                                        .values(CostFactLineRowDb::to_db(line)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("insert CostFact line", source))?;
                            }
                            for issue in &issues {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(cost_fact_issue::table)
                                        .values(CostFactIssueRowDb::to_db(issue)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("insert CostFact issue", source))?;
                            }
                            Ok(AppendCostFactResult {
                                aggregate: PersistedCostFact {
                                    id: cost_fact_id,
                                    request_record_id,
                                    revision,
                                    created_at,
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

    pub async fn load_latest(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Option<PersistedCostFact>, CostFactRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let parent = diesel_async::RunQueryDsl::first::<CostFactRowDb>(
                            cost_fact::table
                                .filter(cost_fact::dsl::request_record_id.eq(request_record_id))
                                .order((cost_fact::dsl::revision.desc(), cost_fact::dsl::id.desc()))
                                .select(CostFactRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load latest CostFact", source))?
                        .map(|row| row.from_db());
                        match parent {
                            Some(parent) => load_one_aggregate!(&mut **conn, parent).map(Some),
                            None => Ok(None),
                        }
                    })
                })
            })
            .await
    }

    pub async fn load_by_fingerprint(
        database: &DatabaseRuntime,
        request_record_id: i64,
        fingerprint: RatingFingerprint,
    ) -> Result<Option<PersistedCostFact>, CostFactRepositoryError> {
        let fingerprint = fingerprint.as_hex();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let parent = diesel_async::RunQueryDsl::first::<CostFactRowDb>(
                            cost_fact::table
                                .filter(cost_fact::dsl::request_record_id.eq(request_record_id))
                                .filter(cost_fact::dsl::input_fingerprint.eq(fingerprint))
                                .select(CostFactRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load CostFact by fingerprint", source))?
                        .map(|row| row.from_db());
                        match parent {
                            Some(parent) => load_one_aggregate!(&mut **conn, parent).map(Some),
                            None => Ok(None),
                        }
                    })
                })
            })
            .await
    }

    pub async fn load_history(
        database: &DatabaseRuntime,
        request_record_id: i64,
    ) -> Result<Vec<PersistedCostFact>, CostFactRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let parents = diesel_async::RunQueryDsl::load::<CostFactRowDb>(
                            cost_fact::table
                                .filter(cost_fact::dsl::request_record_id.eq(request_record_id))
                                .order((cost_fact::dsl::revision.desc(), cost_fact::dsl::id.desc()))
                                .select(CostFactRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load CostFact history", source))?
                        .into_iter()
                        .map(|row| row.from_db())
                        .collect::<Vec<_>>();
                        if parents.is_empty() {
                            return Ok(Vec::new());
                        }
                        let ids = parents.iter().map(|row| row.id).collect::<Vec<_>>();
                        let lines = diesel_async::RunQueryDsl::load::<CostFactLineRowDb>(
                            cost_fact_line::table
                                .filter(cost_fact_line::dsl::cost_fact_id.eq_any(&ids))
                                .order((
                                    cost_fact_line::dsl::cost_fact_id.asc(),
                                    cost_fact_line::dsl::ordinal.asc(),
                                ))
                                .select(CostFactLineRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load CostFact history lines", source))?
                        .into_iter()
                        .map(|row| row.from_db())
                        .collect::<Vec<_>>();
                        let issues = diesel_async::RunQueryDsl::load::<CostFactIssueRowDb>(
                            cost_fact_issue::table
                                .filter(cost_fact_issue::dsl::cost_fact_id.eq_any(&ids))
                                .order((
                                    cost_fact_issue::dsl::cost_fact_id.asc(),
                                    cost_fact_issue::dsl::ordinal.asc(),
                                ))
                                .select(CostFactIssueRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load CostFact history issues", source))?
                        .into_iter()
                        .map(|row| row.from_db())
                        .collect::<Vec<_>>();
                        decode_many(parents, lines, issues)
                    })
                })
            })
            .await
    }
}

pub(crate) fn encode_aggregate(
    id: i64,
    request_record_id: i64,
    revision: i64,
    created_at: i64,
    fact: &CostFactDraft,
) -> Result<(CostFactRow, Vec<CostFactLineRow>, Vec<CostFactIssueRow>), CostFactRepositoryError> {
    let context = fact.context();
    let binding = context.and_then(RatingContextSnapshot::binding);
    let version = context.and_then(RatingContextSnapshot::version);
    let promotion = context.and_then(RatingContextSnapshot::promotion);
    let parent = CostFactRow {
        id,
        request_record_id,
        revision,
        trigger: encode_trigger(fact.trigger()).to_string(),
        reason: fact.reason().map(str::to_string),
        status: encode_status(fact.status()).to_string(),
        pricing_at: context.map(RatingContextSnapshot::pricing_at),
        schema_version: i16::try_from(fact.schema_version())
            .map_err(|_| integrity("CostFact schema version exceeds i16"))?,
        engine_version: i16::try_from(fact.engine_version())
            .map_err(|_| integrity("CostFact engine version exceeds i16"))?,
        input_fingerprint: fact.input_fingerprint().as_hex(),
        context_state: context.map(|value| encode_context_state(value.state()).to_string()),
        provider_id: context.map(RatingContextSnapshot::provider_id),
        model_id: context.map(RatingContextSnapshot::model_id),
        source_id: context.map(RatingContextSnapshot::upstream_source_id),
        binding_revision: binding.map(|value| value.revision()),
        rate_card_id: binding.map(|value| value.rate_card_id()),
        version_id: version.map(RateCardVersionSnapshot::version_id),
        version_number: version.map(RateCardVersionSnapshot::version_number),
        version_revision: version.map(RateCardVersionSnapshot::revision),
        version_model_kind: version.map(RateCardVersionSnapshot::model_kind),
        version_currency_code: version.map(|value| value.currency().as_str().to_string()),
        version_effective_from: version.map(RateCardVersionSnapshot::effective_from),
        version_config_json: version
            .map(|value| serde_json::to_string(value.config()))
            .transpose()
            .map_err(|error| integrity(format!("serialize RateCard snapshot: {error}")))?,
        promotion_id: promotion.map(PromotionSnapshot::id),
        promotion_revision: promotion.map(PromotionSnapshot::revision),
        promotion_scope: promotion.map(|value| match value.target() {
            PromotionTarget::Provider { .. } => "PROVIDER".to_string(),
            PromotionTarget::Model { .. } => "MODEL".to_string(),
        }),
        promotion_target_id: promotion.map(|value| value.target().target_id()),
        promotion_multiplier_ppm: promotion.map(|value| value.multiplier().ppm()),
        promotion_starts_at: promotion.map(PromotionSnapshot::starts_at),
        promotion_ends_at: promotion.and_then(PromotionSnapshot::ends_at),
        calculated_currency_code: fact
            .calculated()
            .map(|value| value.currency.as_str().to_string()),
        calculated_amount_picos: fact.calculated().map(|value| value.amount_picos),
        known_subtotal_currency_code: fact
            .known_subtotal()
            .map(|value| value.currency.as_str().to_string()),
        known_subtotal_amount_picos: fact.known_subtotal().map(|value| value.amount_picos),
        created_at,
    };
    let lines = fact
        .lines()
        .iter()
        .map(|line| CostFactLineRow {
            cost_fact_id: id,
            ordinal: line.ordinal,
            meter: line.meter.as_str().to_string(),
            usage_quantity: line.usage_quantity,
            usage_source: line
                .usage_source
                .map(encode_usage_source)
                .map(str::to_string),
            band_min_total_input_tokens: line.band_min_total_input_tokens,
            band_is_tier: line.band_is_tier,
            quoted_amount_picos: line.quoted_amount_picos,
            pricing_quantity: line.pricing_quantity,
            charge_trigger: line
                .charge_trigger
                .map(encode_charge_trigger)
                .map(str::to_string),
            trigger_matched: line.trigger_matched,
            tou_weekday: line.tou_weekday,
            tou_start_minute: line.tou_start_minute,
            tou_end_minute: line.tou_end_minute,
            tou_multiplier_ppm: line.tou_multiplier_ppm,
            promotion_multiplier_ppm: line.promotion_multiplier_ppm,
            currency_code: line.currency.as_str().to_string(),
            amount_picos: line.amount_picos,
        })
        .collect();
    let issues = fact
        .issues()
        .iter()
        .map(|issue| CostFactIssueRow {
            cost_fact_id: id,
            ordinal: issue.ordinal,
            code: encode_issue_code(issue.code).to_string(),
            meter: issue.meter.map(|meter| meter.as_str().to_string()),
            rule_id: issue.rule_id,
            safe_message: issue.safe_message.clone(),
        })
        .collect();
    Ok((parent, lines, issues))
}

fn decode_many(
    parents: Vec<CostFactRow>,
    lines: Vec<CostFactLineRow>,
    issues: Vec<CostFactIssueRow>,
) -> Result<Vec<PersistedCostFact>, CostFactRepositoryError> {
    let mut lines_by_id = BTreeMap::<i64, Vec<_>>::new();
    for line in lines {
        lines_by_id.entry(line.cost_fact_id).or_default().push(line);
    }
    let mut issues_by_id = BTreeMap::<i64, Vec<_>>::new();
    for issue in issues {
        issues_by_id
            .entry(issue.cost_fact_id)
            .or_default()
            .push(issue);
    }
    parents
        .into_iter()
        .map(|parent| {
            let id = parent.id;
            decode_aggregate(
                parent,
                lines_by_id.remove(&id).unwrap_or_default(),
                issues_by_id.remove(&id).unwrap_or_default(),
            )
        })
        .collect()
}

pub(crate) fn decode_aggregate(
    parent: CostFactRow,
    lines: Vec<CostFactLineRow>,
    issues: Vec<CostFactIssueRow>,
) -> Result<PersistedCostFact, CostFactRepositoryError> {
    if parent.id <= 0
        || parent.request_record_id <= 0
        || parent.revision <= 0
        || parent.created_at < 0
    {
        return Err(integrity(format!(
            "invalid CostFact {} identity metadata",
            parent.id
        )));
    }
    if parent.schema_version != i16::try_from(COST_FACT_SCHEMA_VERSION).unwrap()
        || parent.engine_version != i16::try_from(RATING_ENGINE_VERSION).unwrap()
    {
        return Err(integrity(format!(
            "unsupported CostFact {} schema or engine version",
            parent.id
        )));
    }
    let trigger = decode_trigger(&parent.trigger)?;
    let status = decode_status(&parent.status)?;
    let context = decode_context(&parent)?;
    let calculated = decode_money(
        parent.calculated_currency_code.as_deref(),
        parent.calculated_amount_picos,
        "calculated",
    )?;
    let known_subtotal = decode_money(
        parent.known_subtotal_currency_code.as_deref(),
        parent.known_subtotal_amount_picos,
        "known subtotal",
    )?;
    let lines = lines
        .into_iter()
        .map(|line| decode_line(parent.id, line))
        .collect::<Result<Vec<_>, _>>()?;
    let issues = issues
        .into_iter()
        .map(|issue| decode_issue(parent.id, issue))
        .collect::<Result<Vec<_>, _>>()?;
    let fingerprint = RatingFingerprint::parse_hex(&parent.input_fingerprint)
        .map_err(|_| integrity(format!("CostFact {} has invalid fingerprint", parent.id)))?;
    let fact = CostFactDraft::try_new(
        trigger,
        parent.reason.clone(),
        status,
        context,
        calculated,
        known_subtotal,
        lines,
        issues,
        fingerprint,
    )
    .map_err(|error| {
        integrity(format!(
            "CostFact {} failed domain validation: {error}",
            parent.id
        ))
    })?;
    Ok(PersistedCostFact {
        id: parent.id,
        request_record_id: parent.request_record_id,
        revision: parent.revision,
        created_at: parent.created_at,
        fact,
    })
}

fn decode_context(
    parent: &CostFactRow,
) -> Result<Option<RatingContextSnapshot>, CostFactRepositoryError> {
    let Some(state_value) = parent.context_state.as_deref() else {
        if parent.pricing_at.is_some()
            || parent.provider_id.is_some()
            || parent.model_id.is_some()
            || parent.source_id.is_some()
            || parent.binding_revision.is_some()
            || parent.rate_card_id.is_some()
            || parent.version_id.is_some()
            || parent.promotion_id.is_some()
        {
            return Err(integrity(format!(
                "CostFact {} has partial null context",
                parent.id
            )));
        }
        return Ok(None);
    };
    let state = decode_context_state(state_value)?;
    let binding = match (parent.binding_revision, parent.rate_card_id) {
        (Some(revision), Some(rate_card_id)) => Some(
            RateCardBindingSnapshot::try_new(
                required(parent.model_id, parent.id, "model_id")?,
                revision,
                rate_card_id,
            )
            .map_err(|error| integrity(format!("CostFact {} binding: {error}", parent.id)))?,
        ),
        (None, None) => None,
        _ => {
            return Err(integrity(format!(
                "CostFact {} has partial binding",
                parent.id
            )));
        }
    };
    let version_fields_present = [
        parent.version_id.is_some(),
        parent.version_number.is_some(),
        parent.version_revision.is_some(),
        parent.version_model_kind.is_some(),
        parent.version_currency_code.is_some(),
        parent.version_effective_from.is_some(),
        parent.version_config_json.is_some(),
    ];
    let version = if version_fields_present.iter().all(|present| *present) {
        let config = serde_json::from_str::<RateCardConfigCandidate>(
            parent.version_config_json.as_deref().unwrap(),
        )
        .map_err(|error| integrity(format!("CostFact {} config JSON: {error}", parent.id)))?;
        Some(
            RateCardVersionSnapshot::try_new(
                required(parent.rate_card_id, parent.id, "rate_card_id")?,
                parent.version_id.unwrap(),
                parent.version_number.unwrap(),
                parent.version_revision.unwrap(),
                parent.version_model_kind.unwrap(),
                CurrencyCode::parse(parent.version_currency_code.as_deref().unwrap())
                    .map_err(|_| integrity(format!("CostFact {} version currency", parent.id)))?,
                parent.version_effective_from.unwrap(),
                config,
            )
            .map_err(|error| integrity(format!("CostFact {} version: {error}", parent.id)))?,
        )
    } else if version_fields_present.iter().all(|present| !*present) {
        None
    } else {
        return Err(integrity(format!(
            "CostFact {} has partial version",
            parent.id
        )));
    };
    let promotion_fields_present = [
        parent.promotion_id.is_some(),
        parent.promotion_revision.is_some(),
        parent.promotion_scope.is_some(),
        parent.promotion_target_id.is_some(),
        parent.promotion_multiplier_ppm.is_some(),
        parent.promotion_starts_at.is_some(),
    ];
    let promotion = if promotion_fields_present.iter().all(|present| *present) {
        let target = match parent.promotion_scope.as_deref() {
            Some("PROVIDER") => PromotionTarget::provider(parent.promotion_target_id.unwrap()),
            Some("MODEL") => PromotionTarget::model(parent.promotion_target_id.unwrap()),
            _ => return Err(integrity(format!("CostFact {} promotion scope", parent.id))),
        }
        .map_err(|error| integrity(format!("CostFact {} promotion target: {error}", parent.id)))?;
        Some(
            PromotionSnapshot::try_new(
                parent.promotion_id.unwrap(),
                parent.promotion_revision.unwrap(),
                target,
                PromotionMultiplier::from_ppm(parent.promotion_multiplier_ppm.unwrap()).map_err(
                    |_| integrity(format!("CostFact {} promotion multiplier", parent.id)),
                )?,
                parent.promotion_starts_at.unwrap(),
                parent.promotion_ends_at,
                None,
                None,
            )
            .map_err(|error| integrity(format!("CostFact {} promotion: {error}", parent.id)))?,
        )
    } else if promotion_fields_present.iter().all(|present| !*present)
        && parent.promotion_ends_at.is_none()
    {
        None
    } else {
        return Err(integrity(format!(
            "CostFact {} has partial promotion",
            parent.id
        )));
    };
    RatingContextSnapshot::try_new(
        required(parent.pricing_at, parent.id, "pricing_at")?,
        required(parent.provider_id, parent.id, "provider_id")?,
        required(parent.model_id, parent.id, "model_id")?,
        required(parent.source_id, parent.id, "source_id")?,
        binding,
        version,
        promotion,
        state,
    )
    .map(Some)
    .map_err(|error| integrity(format!("CostFact {} context: {error}", parent.id)))
}

fn decode_line(
    parent_id: i64,
    row: CostFactLineRow,
) -> Result<CostFactLine, CostFactRepositoryError> {
    if row.cost_fact_id != parent_id {
        return Err(integrity("CostFact line belongs to another aggregate"));
    }
    let line = CostFactLine {
        ordinal: row.ordinal,
        meter: row
            .meter
            .parse()
            .map_err(|_| integrity("CostFact line meter"))?,
        usage_quantity: row.usage_quantity,
        usage_source: row
            .usage_source
            .as_deref()
            .map(decode_usage_source)
            .transpose()?,
        band_min_total_input_tokens: row.band_min_total_input_tokens,
        band_is_tier: row.band_is_tier,
        quoted_amount_picos: row.quoted_amount_picos,
        pricing_quantity: row.pricing_quantity,
        charge_trigger: row
            .charge_trigger
            .as_deref()
            .map(decode_charge_trigger)
            .transpose()?,
        trigger_matched: row.trigger_matched,
        tou_weekday: row.tou_weekday,
        tou_start_minute: row.tou_start_minute,
        tou_end_minute: row.tou_end_minute,
        tou_multiplier_ppm: row.tou_multiplier_ppm,
        promotion_multiplier_ppm: row.promotion_multiplier_ppm,
        currency: CurrencyCode::parse(&row.currency_code)
            .map_err(|_| integrity("CostFact line currency"))?,
        amount_picos: row.amount_picos,
    };
    line.validate()
        .map_err(|error| integrity(format!("CostFact line: {error}")))?;
    Ok(line)
}

fn decode_issue(
    parent_id: i64,
    row: CostFactIssueRow,
) -> Result<CostFactIssue, CostFactRepositoryError> {
    if row.cost_fact_id != parent_id {
        return Err(integrity("CostFact issue belongs to another aggregate"));
    }
    CostFactIssue::try_new(
        row.ordinal,
        decode_issue_code(&row.code)?,
        row.meter
            .as_deref()
            .map(str::parse)
            .transpose()
            .map_err(|_| integrity("CostFact issue meter"))?,
        row.rule_id,
        row.safe_message,
    )
    .map_err(|error| integrity(format!("CostFact issue: {error}")))
}

fn decode_money(
    currency: Option<&str>,
    amount: Option<i64>,
    field: &str,
) -> Result<Option<MoneyPicos>, CostFactRepositoryError> {
    match (currency, amount) {
        (None, None) => Ok(None),
        (Some(currency), Some(amount)) => MoneyPicos::try_new(
            CurrencyCode::parse(currency)
                .map_err(|_| integrity(format!("invalid {field} currency")))?,
            amount,
        )
        .map(Some)
        .map_err(|error| integrity(format!("invalid {field}: {error}"))),
        _ => Err(integrity(format!("partial {field} money"))),
    }
}

fn required<T: Copy>(value: Option<T>, id: i64, field: &str) -> Result<T, CostFactRepositoryError> {
    value.ok_or_else(|| integrity(format!("CostFact {id} is missing {field}")))
}

fn encode_trigger(value: RatingTrigger) -> &'static str {
    match value {
        RatingTrigger::Initial => "INITIAL",
        RatingTrigger::ManualRerate => "MANUAL_RERATE",
    }
}
fn decode_trigger(value: &str) -> Result<RatingTrigger, CostFactRepositoryError> {
    match value {
        "INITIAL" => Ok(RatingTrigger::Initial),
        "MANUAL_RERATE" => Ok(RatingTrigger::ManualRerate),
        _ => Err(integrity("invalid CostFact trigger")),
    }
}
fn encode_status(value: RatingStatus) -> &'static str {
    match value {
        RatingStatus::Rated => "RATED",
        RatingStatus::PartiallyRated => "PARTIALLY_RATED",
        RatingStatus::Unrated => "UNRATED",
        RatingStatus::RatingFailed => "RATING_FAILED",
        RatingStatus::NotBillable => "NOT_BILLABLE",
    }
}
fn decode_status(value: &str) -> Result<RatingStatus, CostFactRepositoryError> {
    match value {
        "RATED" => Ok(RatingStatus::Rated),
        "PARTIALLY_RATED" => Ok(RatingStatus::PartiallyRated),
        "UNRATED" => Ok(RatingStatus::Unrated),
        "RATING_FAILED" => Ok(RatingStatus::RatingFailed),
        "NOT_BILLABLE" => Ok(RatingStatus::NotBillable),
        _ => Err(integrity("invalid CostFact status")),
    }
}
fn encode_context_state(value: RatingContextState) -> &'static str {
    match value {
        RatingContextState::Resolved => "RESOLVED",
        RatingContextState::MissingBinding => "MISSING_BINDING",
        RatingContextState::MissingEffectiveVersion => "MISSING_EFFECTIVE_VERSION",
        RatingContextState::ResolutionFailed => "RESOLUTION_FAILED",
    }
}
fn decode_context_state(value: &str) -> Result<RatingContextState, CostFactRepositoryError> {
    match value {
        "RESOLVED" => Ok(RatingContextState::Resolved),
        "MISSING_BINDING" => Ok(RatingContextState::MissingBinding),
        "MISSING_EFFECTIVE_VERSION" => Ok(RatingContextState::MissingEffectiveVersion),
        "RESOLUTION_FAILED" => Ok(RatingContextState::ResolutionFailed),
        _ => Err(integrity("invalid CostFact context state")),
    }
}
fn encode_usage_source(value: UsageEvidenceSource) -> &'static str {
    match value {
        UsageEvidenceSource::ProviderReported => "PROVIDER_REPORTED",
        UsageEvidenceSource::DerivedExact => "DERIVED_EXACT",
        UsageEvidenceSource::Unavailable => "UNAVAILABLE",
    }
}
fn decode_usage_source(value: &str) -> Result<UsageEvidenceSource, CostFactRepositoryError> {
    match value {
        "PROVIDER_REPORTED" => Ok(UsageEvidenceSource::ProviderReported),
        "DERIVED_EXACT" => Ok(UsageEvidenceSource::DerivedExact),
        _ => Err(integrity("invalid CostFact usage source")),
    }
}
fn encode_charge_trigger(value: ChargeTrigger) -> &'static str {
    match value {
        ChargeTrigger::UpstreamSuccess => "UPSTREAM_SUCCESS",
        ChargeTrigger::UpstreamDispatched => "UPSTREAM_DISPATCHED",
    }
}
fn decode_charge_trigger(value: &str) -> Result<ChargeTrigger, CostFactRepositoryError> {
    match value {
        "UPSTREAM_SUCCESS" => Ok(ChargeTrigger::UpstreamSuccess),
        "UPSTREAM_DISPATCHED" => Ok(ChargeTrigger::UpstreamDispatched),
        _ => Err(integrity("invalid CostFact charge trigger")),
    }
}
fn encode_issue_code(value: RatingIssueCode) -> &'static str {
    match value {
        RatingIssueCode::MissingBinding => "MISSING_BINDING",
        RatingIssueCode::MissingEffectiveVersion => "MISSING_EFFECTIVE_VERSION",
        RatingIssueCode::MissingUsage => "MISSING_USAGE",
        RatingIssueCode::MissingPrice => "MISSING_PRICE",
        RatingIssueCode::TierBasisUnavailable => "TIER_BASIS_UNAVAILABLE",
        RatingIssueCode::Overflow => "OVERFLOW",
        RatingIssueCode::ContextResolutionFailed => "CONTEXT_RESOLUTION_FAILED",
        RatingIssueCode::InternalRatingFailure => "INTERNAL_RATING_FAILURE",
    }
}
fn decode_issue_code(value: &str) -> Result<RatingIssueCode, CostFactRepositoryError> {
    match value {
        "MISSING_BINDING" => Ok(RatingIssueCode::MissingBinding),
        "MISSING_EFFECTIVE_VERSION" => Ok(RatingIssueCode::MissingEffectiveVersion),
        "MISSING_USAGE" => Ok(RatingIssueCode::MissingUsage),
        "MISSING_PRICE" => Ok(RatingIssueCode::MissingPrice),
        "TIER_BASIS_UNAVAILABLE" => Ok(RatingIssueCode::TierBasisUnavailable),
        "OVERFLOW" => Ok(RatingIssueCode::Overflow),
        "CONTEXT_RESOLUTION_FAILED" => Ok(RatingIssueCode::ContextResolutionFailed),
        "INTERNAL_RATING_FAILURE" => Ok(RatingIssueCode::InternalRatingFailure),
        _ => Err(integrity("invalid CostFact issue code")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::{
            promotion::PromotionTarget,
            rate_card::{PriceBandCandidate, PriceItemCandidate},
        },
        database::{TestDatabase, runtime::DatabaseBackendKind},
        usage::UsageMeter,
    };

    fn context() -> RatingContextSnapshot {
        let config = RateCardConfigCandidate {
            effective_from: Some(1_000),
            base: Some(PriceBandCandidate {
                min_total_input_tokens: 0,
                items: vec![PriceItemCandidate {
                    meter: UsageMeter::RequestCount,
                    amount_picos: 5,
                    pricing_quantity: 1,
                    charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                }],
            }),
            tiers: vec![],
            tou_windows: vec![],
        };
        RatingContextSnapshot::try_new(
            2_000,
            1,
            2,
            3,
            Some(RateCardBindingSnapshot::try_new(2, 4, 9).unwrap()),
            Some(
                RateCardVersionSnapshot::try_new(
                    9,
                    10,
                    1,
                    5,
                    ModelKind::Chat,
                    CurrencyCode::parse("USD").unwrap(),
                    1_000,
                    config,
                )
                .unwrap(),
            ),
            Some(
                PromotionSnapshot::try_new(
                    11,
                    6,
                    PromotionTarget::provider(1).unwrap(),
                    PromotionMultiplier::from_ppm(800_000).unwrap(),
                    1_500,
                    Some(2_500),
                    None,
                    None,
                )
                .unwrap(),
            ),
            RatingContextState::Resolved,
        )
        .unwrap()
    }

    fn line(ordinal: i16, meter: UsageMeter) -> CostFactLine {
        CostFactLine {
            ordinal,
            meter,
            usage_quantity: Some(1),
            usage_source: Some(UsageEvidenceSource::ProviderReported),
            band_min_total_input_tokens: if ordinal == 0 { 0 } else { i64::from(ordinal) },
            band_is_tier: ordinal != 0,
            quoted_amount_picos: 5,
            pricing_quantity: 1,
            charge_trigger: (meter == UsageMeter::RequestCount)
                .then_some(ChargeTrigger::UpstreamDispatched),
            trigger_matched: (meter == UsageMeter::RequestCount).then_some(true),
            tou_weekday: Some(1),
            tou_start_minute: Some(0),
            tou_end_minute: Some(60),
            tou_multiplier_ppm: 1_000_000,
            promotion_multiplier_ppm: 800_000,
            currency: CurrencyCode::parse("USD").unwrap(),
            amount_picos: 4,
        }
    }

    fn issue(ordinal: i16) -> CostFactIssue {
        CostFactIssue::try_new(
            ordinal,
            RatingIssueCode::MissingPrice,
            Some(UsageMeter::TokenOutput),
            Some(i64::from(ordinal) + 1),
            Some(format!("missing rule {ordinal}")),
        )
        .unwrap()
    }

    fn draft(trigger: RatingTrigger, byte: u8) -> CostFactDraft {
        CostFactDraft::try_new(
            trigger,
            (trigger == RatingTrigger::ManualRerate).then(|| format!("rerate {byte}")),
            RatingStatus::PartiallyRated,
            Some(context()),
            None,
            Some(MoneyPicos::try_new(CurrencyCode::parse("USD").unwrap(), 4).unwrap()),
            vec![line(0, UsageMeter::RequestCount)],
            vec![issue(0)],
            RatingFingerprint::from_bytes([byte; 32]),
        )
        .unwrap()
    }

    fn maximum_draft() -> CostFactDraft {
        let lines = (0_i16..=224)
            .map(|ordinal| {
                let meter = UsageMeter::ALL[usize::from(ordinal as u16) % UsageMeter::ALL.len()];
                line(ordinal, meter)
            })
            .collect();
        let issues = (0_i16..7).map(issue).collect();
        CostFactDraft::try_new(
            RatingTrigger::ManualRerate,
            Some("maximum card trace".to_string()),
            RatingStatus::PartiallyRated,
            Some(context()),
            None,
            Some(MoneyPicos::try_new(CurrencyCode::parse("USD").unwrap(), 900).unwrap()),
            lines,
            issues,
            RatingFingerprint::from_bytes([90; 32]),
        )
        .unwrap()
    }

    async fn install_issue_failpoint(database: &TestDatabase) {
        let sql = match database.runtime().backend() {
            DatabaseBackendKind::Sqlite => {
                "CREATE TRIGGER reject_cost_fact_issue
                 BEFORE INSERT ON cost_fact_issue BEGIN
                    SELECT RAISE(ABORT, 'injected issue failure');
                 END;"
            }
            DatabaseBackendKind::Postgres => {
                "CREATE FUNCTION reject_cost_fact_issue_fn() RETURNS trigger AS $$
                 BEGIN RAISE EXCEPTION 'injected issue failure'; END; $$ LANGUAGE plpgsql;
                 CREATE TRIGGER reject_cost_fact_issue BEFORE INSERT ON cost_fact_issue
                 FOR EACH ROW EXECUTE FUNCTION reject_cost_fact_issue_fn();"
            }
        };
        database.execute_batch(sql).await.unwrap();
    }

    async fn remove_issue_failpoint(database: &TestDatabase) {
        let sql = match database.runtime().backend() {
            DatabaseBackendKind::Sqlite => "DROP TRIGGER reject_cost_fact_issue;",
            DatabaseBackendKind::Postgres => {
                "DROP TRIGGER reject_cost_fact_issue ON cost_fact_issue;
                 DROP FUNCTION reject_cost_fact_issue_fn();"
            }
        };
        database.execute_batch(sql).await.unwrap();
    }

    async fn exercise_repository(database: &TestDatabase) {
        database.insert_request_record_fixture(41).await;
        let initial = draft(RatingTrigger::Initial, 1);
        let inserted = CostFactRepository::append_initial_at(database, 41, &initial, 3_000)
            .await
            .unwrap();
        assert!(inserted.created);
        assert_eq!(inserted.aggregate.revision, 1);
        assert_eq!(inserted.aggregate.fact, initial);

        let reused = CostFactRepository::append_initial_at(database, 41, &initial, 9_999)
            .await
            .unwrap();
        assert!(!reused.created);
        assert_eq!(reused.aggregate, inserted.aggregate);
        assert!(matches!(
            CostFactRepository::append_initial_at(
                database,
                41,
                &draft(RatingTrigger::Initial, 8),
                3_000,
            )
            .await,
            Err(CostFactRepositoryError::InitialAlreadyExists(41))
        ));

        let manual = draft(RatingTrigger::ManualRerate, 2);
        let runtime_a = database.runtime();
        let runtime_b = database.runtime();
        let manual_a = manual.clone();
        let manual_b = manual.clone();
        let (left, right) = tokio::join!(
            CostFactRepository::append_manual_at(&runtime_a, 41, &manual_a, 3_001),
            CostFactRepository::append_manual_at(&runtime_b, 41, &manual_b, 3_001),
        );
        let left = left.unwrap();
        let right = right.unwrap();
        assert_ne!(left.created, right.created);
        assert_eq!(left.aggregate, right.aggregate);
        assert_eq!(left.aggregate.revision, 2);

        let third = draft(RatingTrigger::ManualRerate, 3);
        let fourth = draft(RatingTrigger::ManualRerate, 4);
        let runtime_a = database.runtime();
        let runtime_b = database.runtime();
        let (third, fourth) = tokio::join!(
            CostFactRepository::append_manual_at(&runtime_a, 41, &third, 3_002),
            CostFactRepository::append_manual_at(&runtime_b, 41, &fourth, 3_003),
        );
        let mut revisions = [
            third.unwrap().aggregate.revision,
            fourth.unwrap().aggregate.revision,
        ];
        revisions.sort_unstable();
        assert_eq!(revisions, [3, 4]);

        let maximum = maximum_draft();
        let maximum = CostFactRepository::append_manual_at(database, 41, &maximum, 3_004)
            .await
            .unwrap();
        assert_eq!(maximum.aggregate.revision, 5);
        assert_eq!(maximum.aggregate.fact.lines().len(), 225);
        assert_eq!(maximum.aggregate.fact.issues().len(), 7);

        let latest = CostFactRepository::load_latest(database, 41)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(latest, maximum.aggregate);
        let by_fingerprint =
            CostFactRepository::load_by_fingerprint(database, 41, initial.input_fingerprint())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(by_fingerprint, inserted.aggregate);
        let history = CostFactRepository::load_history(database, 41)
            .await
            .unwrap();
        assert_eq!(
            history.iter().map(|fact| fact.revision).collect::<Vec<_>>(),
            vec![5, 4, 3, 2, 1]
        );

        install_issue_failpoint(database).await;
        let before = history.len();
        let failed = draft(RatingTrigger::ManualRerate, 6);
        assert!(
            CostFactRepository::append_manual_at(database, 41, &failed, 3_005)
                .await
                .is_err()
        );
        remove_issue_failpoint(database).await;
        assert_eq!(
            CostFactRepository::load_history(database, 41)
                .await
                .unwrap()
                .len(),
            before
        );
        assert!(
            CostFactRepository::load_by_fingerprint(database, 41, failed.input_fingerprint())
                .await
                .unwrap()
                .is_none()
        );

        for statement in [
            format!(
                "UPDATE cost_fact SET created_at = created_at WHERE id = {}",
                inserted.aggregate.id
            ),
            format!(
                "DELETE FROM cost_fact_line WHERE cost_fact_id = {} AND ordinal = 0",
                inserted.aggregate.id
            ),
            format!(
                "DELETE FROM cost_fact_issue WHERE cost_fact_id = {} AND ordinal = 0",
                inserted.aggregate.id
            ),
        ] {
            assert!(database.execute_batch(statement).await.is_err());
        }

        let invalid_null = "INSERT INTO cost_fact (
                id, request_record_id, revision, trigger, status, schema_version,
                engine_version, input_fingerprint, created_at
             ) VALUES (
                9001, 41, 99, 'INITIAL', 'RATED', 1, 1,
                'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', 1
             )";
        assert!(database.execute_batch(invalid_null).await.is_err());
        let negative_line = format!(
            "INSERT INTO cost_fact_line (
                cost_fact_id, ordinal, meter, band_min_total_input_tokens,
                band_is_tier, quoted_amount_picos, pricing_quantity,
                charge_trigger, trigger_matched, tou_multiplier_ppm,
                promotion_multiplier_ppm, currency_code, amount_picos
             ) VALUES (
                {}, 88, 'request.count', 0, FALSE, 0, 1,
                'UPSTREAM_DISPATCHED', TRUE, 1000000, 1000000, 'USD', -1
             )",
            inserted.aggregate.id
        );
        assert!(database.execute_batch(negative_line).await.is_err());
        let duplicate_ordinal = format!(
            "INSERT INTO cost_fact_line (
                cost_fact_id, ordinal, meter, usage_quantity, usage_source,
                band_min_total_input_tokens, band_is_tier, quoted_amount_picos,
                pricing_quantity, charge_trigger, trigger_matched, tou_weekday,
                tou_start_minute, tou_end_minute, tou_multiplier_ppm,
                promotion_multiplier_ppm, currency_code, amount_picos
             ) VALUES (
                {}, 0, 'request.count', 1, 'PROVIDER_REPORTED', 0, FALSE, 5,
                1, 'UPSTREAM_DISPATCHED', TRUE, 1, 0, 60, 1000000,
                800000, 'USD', 4
             )",
            inserted.aggregate.id
        );
        assert!(database.execute_batch(duplicate_ordinal).await.is_err());
    }

    #[tokio::test]
    async fn sqlite_cost_fact_repository_is_atomic_idempotent_and_bounded() {
        let database = TestDatabase::new_sqlite_default("r74-cost-fact-repository.sqlite").await;
        exercise_repository(&database).await;
        assert_eq!(COST_FACT_AGGREGATE_QUERY_COUNT, 3);
        let plan = database.sqlite_query_plan(
            "SELECT * FROM cost_fact INDEXED BY idx_cost_fact_request_latest
             WHERE request_record_id = 41
             ORDER BY revision DESC, id DESC LIMIT 1",
        );
        assert!(
            plan.iter()
                .any(|line| line.contains("idx_cost_fact_request_latest"))
        );

        database.insert_request_record_fixture(42).await;
        database
            .execute_batch(
                "INSERT INTO cost_fact (
                    id, request_record_id, revision, trigger, reason, status,
                    schema_version, engine_version, input_fingerprint, created_at
                 ) VALUES (
                    9042, 42, 1, 'MANUAL_RERATE', char(10), 'NOT_BILLABLE',
                    1, 1,
                    'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 1
                 )",
            )
            .await
            .unwrap();
        assert!(matches!(
            CostFactRepository::load_latest(&database, 42).await,
            Err(CostFactRepositoryError::Integrity(_))
        ));

        database.insert_request_record_fixture(43).await;
        assert!(matches!(
            CostFactRepository::append_manual_at(
                &database,
                43,
                &draft(RatingTrigger::ManualRerate, 43),
                1,
            )
            .await,
            Err(CostFactRepositoryError::InitialMissing(43))
        ));
        assert!(matches!(
            CostFactRepository::append_initial_at(
                &database,
                404,
                &draft(RatingTrigger::Initial, 44),
                1,
            )
            .await,
            Err(CostFactRepositoryError::RequestRecordNotFound(404))
        ));
    }

    #[tokio::test]
    async fn hundred_revision_history_stays_newest_first_with_three_queries() {
        let database =
            TestDatabase::new_sqlite_default("r74-cost-fact-hundred-revisions.sqlite").await;
        database.insert_request_record_fixture(100).await;
        CostFactRepository::append_initial_at(&database, 100, &draft(RatingTrigger::Initial, 1), 1)
            .await
            .unwrap();
        for revision in 2_u8..=100 {
            CostFactRepository::append_manual_at(
                &database,
                100,
                &draft(RatingTrigger::ManualRerate, revision),
                i64::from(revision),
            )
            .await
            .unwrap();
        }

        let history = CostFactRepository::load_history(&database, 100)
            .await
            .unwrap();
        assert_eq!(history.len(), 100);
        assert_eq!(history.first().unwrap().revision, 100);
        assert_eq!(history.last().unwrap().revision, 1);
        assert!(
            history
                .windows(2)
                .all(|pair| pair[0].revision == pair[1].revision + 1)
        );
        assert!(history.iter().all(
            |aggregate| aggregate.fact.lines().len() == 1 && aggregate.fact.issues().len() == 1
        ));
        assert_eq!(COST_FACT_AGGREGATE_QUERY_COUNT, 3);
    }

    #[tokio::test]
    #[ignore = "requires the dedicated R7.4 PostgreSQL 17 database"]
    async fn postgres17_cost_fact_repository_matches_sqlite_contract() {
        const URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
        const DATABASE_NAME: &str = "cyder_r1_migration_smoke";
        let url = std::env::var(URL_ENV).expect("PostgreSQL test URL must be configured");
        TestDatabase::reset_dedicated_postgres17_schema(&url, DATABASE_NAME, "postgres");
        let database = TestDatabase::new_postgres(&url).await;
        exercise_repository(&database).await;
    }
}
