use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use diesel::prelude::*;
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

use super::{
    error::PersistenceError,
    fx::{
        _postgres_model, _sqlite_model, FxRateFactRow, FxRateObservationRow, FxRateSourceStateRow,
    },
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};
use crate::{
    cost::rate_card::CurrencyCode,
    fx::{
        FxCandidateError, FxFactCandidate, FxObservationCandidate, FxRatePair, FxRatio,
        FxRatioError,
    },
    schema::enum_def::{FxObservationKind, FxRateDerivation, FxRateProvider},
    utils::ID_GENERATOR,
};

pub const FX_OBSERVATION_QUERY_COUNT: usize = 2;
pub const FX_SAME_CURRENCY_RESOLVE_QUERY_COUNT: usize = 2;
pub const FX_PAIR_RESOLVE_QUERY_COUNT: usize = 3;
pub const MAX_FX_FACTS_PER_OBSERVATION: usize = 1_024;
pub const MAX_FX_FACT_LIST_LIMIT: i64 = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxAutomaticObservationInput {
    candidate: FxObservationCandidate,
    published_at: i64,
    effective_at: i64,
    source_fingerprint: String,
    raw_sha256: Option<String>,
}

impl FxAutomaticObservationInput {
    pub fn try_new(
        candidate: FxObservationCandidate,
        published_at: i64,
        effective_at: i64,
        source_fingerprint: impl Into<String>,
        raw_sha256: Option<String>,
    ) -> Result<Self, FxRateRepositoryError> {
        if candidate.kind() != FxObservationKind::Automatic
            || published_at < 0
            || published_at > candidate.observed_at_ms()
            || effective_at < 0
        {
            return Err(FxRateRepositoryError::InvalidObservation(
                "automatic observation timestamps or source shape are invalid",
            ));
        }
        validate_fact_count(candidate.facts().len())?;
        let source_fingerprint = source_fingerprint.into();
        validate_sha256("source fingerprint", &source_fingerprint)?;
        if let Some(raw_sha256) = &raw_sha256 {
            validate_sha256("raw response fingerprint", raw_sha256)?;
        }
        Ok(Self {
            candidate,
            published_at,
            effective_at,
            source_fingerprint,
            raw_sha256,
        })
    }

    pub fn candidate(&self) -> &FxObservationCandidate {
        &self.candidate
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxManualObservationInput {
    operation_id: Uuid,
    candidate: FxObservationCandidate,
    reason: String,
}

impl FxManualObservationInput {
    pub fn try_new(
        operation_id: Uuid,
        pair: FxRatePair,
        ratio: FxRatio,
        reason: impl Into<String>,
        observed_at: i64,
        server_local_date: NaiveDate,
    ) -> Result<Self, FxRateRepositoryError> {
        if observed_at < 0 {
            return Err(FxRateRepositoryError::InvalidObservation(
                "manual observation time is invalid",
            ));
        }
        let reason = reason.into().trim().to_string();
        if !(1..=500).contains(&reason.chars().count()) {
            return Err(FxRateRepositoryError::InvalidObservation(
                "manual reason must contain between 1 and 500 Unicode scalars",
            ));
        }
        let direct =
            FxFactCandidate::try_new(pair.clone(), ratio, FxRateDerivation::Direct, Vec::new())?;
        let inverse = FxFactCandidate::try_new(
            pair.inverse(),
            ratio.inverse(),
            FxRateDerivation::Inverse,
            vec![0],
        )?;
        let candidate = FxObservationCandidate::manual_with_facts(
            server_local_date,
            observed_at,
            vec![direct, inverse],
        )?;
        Ok(Self {
            operation_id,
            candidate,
            reason,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedFxRateFact {
    pub id: i64,
    pub observation_id: i64,
    pub candidate: FxFactCandidate,
    pub parent_fact_ids: Vec<i64>,
    pub provider_date: NaiveDate,
    pub published_at: i64,
    pub effective_at: i64,
    pub fingerprint: String,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedFxRateObservation {
    pub id: i64,
    pub candidate: FxObservationCandidate,
    pub database_provider: FxRateProvider,
    pub database_provider_date: NaiveDate,
    pub published_at: i64,
    pub fetched_at: i64,
    pub effective_at: i64,
    pub identity_fingerprint: String,
    pub raw_sha256: Option<String>,
    pub manual_reason: Option<String>,
    pub created_at: i64,
    pub facts: Vec<PersistedFxRateFact>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedFxRateSourceState {
    pub automatic_enabled: bool,
    pub active_provider: FxRateProvider,
    pub pending_provider: Option<FxRateProvider>,
    pub manual_override: bool,
    pub revision: i64,
    pub last_attempt_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub last_error_code: Option<String>,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppendFxObservationResult {
    pub observation: PersistedFxRateObservation,
    pub source_state: PersistedFxRateSourceState,
    pub created: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FxRateFactCursor {
    pub created_at: i64,
    pub id: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxRateFactListItem {
    pub fact: PersistedFxRateFact,
    pub observation: PersistedFxRateObservation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxRateFactListPage {
    pub items: Vec<FxRateFactListItem>,
    pub next_cursor: Option<FxRateFactCursor>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FxRateSnapshot {
    pub source_currency: CurrencyCode,
    pub account_currency: CurrencyCode,
    pub ratio: FxRatio,
    pub fact_id: i64,
    pub observation_id: i64,
    pub derivation: Option<FxRateDerivation>,
    pub readiness_anchor_only: bool,
    pub provider: FxRateProvider,
    pub provider_date: NaiveDate,
    pub published_at: i64,
    pub fetched_at: i64,
    pub effective_at: i64,
    pub created_at: i64,
}

impl FxRateSnapshot {
    pub fn convert_picos(&self, source_amount_picos: i64) -> Result<i64, FxRateRepositoryError> {
        self.ratio
            .convert_picos(source_amount_picos)
            .map_err(FxRateRepositoryError::Conversion)
    }
}

#[derive(Debug, Error)]
pub enum FxRateRepositoryError {
    #[error(transparent)]
    Candidate(#[from] FxCandidateError),
    #[error("invalid FX observation: {0}")]
    InvalidObservation(&'static str),
    #[error("FX observation idempotency key was replayed with different content")]
    ContentConflict,
    #[error("FX source revision conflict; expected {expected}, actual {actual}")]
    SourceRevisionConflict { expected: i64, actual: i64 },
    #[error("automatic FX source is disabled")]
    AutomaticSourceDisabled,
    #[error("FX provider does not match the active or pending source")]
    SourceProviderConflict,
    #[error("FX fact cursor does not identify a persisted fact")]
    CursorNotFound,
    #[error("no persisted FX fact is available at pricing time {pricing_at}")]
    GlobalRateMissing { pricing_at: i64 },
    #[error(
        "no persisted FX fact exists for {base_currency}/{quote_currency} at pricing time {pricing_at}"
    )]
    PairMissing {
        base_currency: String,
        quote_currency: String,
        pricing_at: i64,
    },
    #[error("persisted FX integrity violation: {0}")]
    Integrity(String),
    #[error(transparent)]
    Conversion(#[from] FxRatioError),
    #[error("FX database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl From<diesel::result::Error> for FxRateRepositoryError {
    fn from(source: diesel::result::Error) -> Self {
        db_error("transaction", source)
    }
}

fn db_error(operation: &'static str, source: diesel::result::Error) -> FxRateRepositoryError {
    FxRateRepositoryError::Database { operation, source }
}

fn integrity(message: impl Into<String>) -> FxRateRepositoryError {
    FxRateRepositoryError::Integrity(message.into())
}

#[derive(Clone)]
struct PreparedObservation {
    candidate: FxObservationCandidate,
    database_provider: FxRateProvider,
    database_provider_date: NaiveDate,
    published_at: i64,
    fetched_at: i64,
    effective_at: i64,
    identity_fingerprint: String,
    raw_sha256: Option<String>,
    manual_reason: Option<String>,
}

impl PreparedObservation {
    fn automatic(input: FxAutomaticObservationInput) -> Self {
        let provider = input
            .candidate
            .provider()
            .expect("automatic candidate constructor requires a provider");
        let provider_date = input
            .candidate
            .provider_date()
            .expect("automatic candidate constructor requires a provider date");
        let identity_fingerprint = automatic_identity_fingerprint(
            provider,
            provider_date,
            input.candidate.server_local_date(),
            &input.source_fingerprint,
        );
        Self {
            fetched_at: input.candidate.observed_at_ms(),
            candidate: input.candidate,
            database_provider: provider,
            database_provider_date: provider_date,
            published_at: input.published_at,
            effective_at: input.effective_at,
            identity_fingerprint,
            raw_sha256: input.raw_sha256,
            manual_reason: None,
        }
    }

    fn manual(input: FxManualObservationInput) -> Self {
        let observed_at = input.candidate.observed_at_ms();
        let server_local_date = input.candidate.server_local_date();
        Self {
            candidate: input.candidate,
            // The R7.6 schema has one provider registry entry. The MANUAL kind is
            // the authoritative source discriminator; this column remains the
            // configured automatic adapter identity for schema parity.
            database_provider: FxRateProvider::Ecb,
            database_provider_date: server_local_date,
            published_at: observed_at,
            fetched_at: observed_at,
            effective_at: observed_at,
            identity_fingerprint: manual_identity_fingerprint(input.operation_id),
            raw_sha256: None,
            manual_reason: Some(input.reason),
        }
    }

    fn equivalent_to(&self, persisted: &PersistedFxRateObservation) -> bool {
        match self.candidate.kind() {
            FxObservationKind::Automatic => {
                self.database_provider == persisted.database_provider
                    && self.database_provider_date == persisted.database_provider_date
                    && self.identity_fingerprint == persisted.identity_fingerprint
                    && self.manual_reason == persisted.manual_reason
                    && self.candidate.provider() == persisted.candidate.provider()
                    && self.candidate.provider_date() == persisted.candidate.provider_date()
                    && self.candidate.server_local_date() == persisted.candidate.server_local_date()
                    && self.candidate.facts() == persisted.candidate.facts()
            }
            FxObservationKind::Manual => {
                self.database_provider == persisted.database_provider
                    && self.identity_fingerprint == persisted.identity_fingerprint
                    && self.manual_reason == persisted.manual_reason
                    && self.candidate.facts() == persisted.candidate.facts()
            }
        }
    }
}

pub struct FxRateRepository;

#[derive(QueryableByName)]
struct FxSourceLockRow {
    #[diesel(sql_type = diesel::sql_types::SmallInt)]
    id: i16,
}

macro_rules! lock_fx_source {
    ($conn:expr, $backend:expr) => {{
        let singleton = match $backend {
            DatabaseBackendKind::Postgres => {
                diesel_async::RunQueryDsl::get_result::<FxSourceLockRow>(
                    diesel::sql_query(
                        "SELECT id FROM fx_rate_source_state WHERE id = 1 FOR UPDATE",
                    ),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(|source| db_error("lock FX source singleton", source))?
                .map(|row| row.id)
            }
            DatabaseBackendKind::Sqlite => {
                diesel_async::RunQueryDsl::execute(
                    diesel::update(
                        fx_rate_source_state::table.filter(fx_rate_source_state::dsl::id.eq(-1)),
                    )
                    .set(
                        fx_rate_source_state::dsl::revision.eq(fx_rate_source_state::dsl::revision),
                    ),
                    &mut *$conn,
                )
                .await
                .map_err(|source| db_error("acquire SQLite FX writer lock", source))?;
                diesel_async::RunQueryDsl::first::<i16>(
                    fx_rate_source_state::table
                        .filter(fx_rate_source_state::dsl::id.eq(1))
                        .select(fx_rate_source_state::dsl::id),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(|source| db_error("load FX source singleton", source))?
            }
        };
        if singleton != Some(1) {
            return Err(integrity("FX source singleton id=1 is missing"));
        }
    }};
}

macro_rules! load_observation_aggregate {
    ($conn:expr, $parent:expr) => {{
        let parent = $parent;
        let facts = diesel_async::RunQueryDsl::load::<FxRateFactRowDb>(
            fx_rate_fact::table
                .filter(fx_rate_fact::dsl::observation_id.eq(parent.id))
                .order(fx_rate_fact::dsl::id.asc())
                .limit((MAX_FX_FACTS_PER_OBSERVATION + 1) as i64)
                .select(FxRateFactRowDb::as_select()),
            $conn,
        )
        .await
        .map_err(|source| db_error("load FX observation facts", source))?
        .into_iter()
        .map(|row| row.from_db())
        .collect::<Vec<_>>();
        decode_observation(parent, facts)
    }};
}

macro_rules! load_source_state {
    ($conn:expr) => {{
        diesel_async::RunQueryDsl::first::<FxRateSourceStateRowDb>(
            fx_rate_source_state::table
                .filter(fx_rate_source_state::dsl::id.eq(1))
                .select(FxRateSourceStateRowDb::as_select()),
            $conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load FX source state", source))?
        .map(|row| row.from_db())
        .ok_or_else(|| integrity("FX source singleton id=1 is missing"))
    }};
}

macro_rules! replace_source_state {
    ($conn:expr, $current:expr, $next:expr) => {{
        let current = $current;
        let next = $next;
        let affected = diesel_async::RunQueryDsl::execute(
            diesel::update(
                fx_rate_source_state::table
                    .filter(fx_rate_source_state::dsl::id.eq(1))
                    .filter(fx_rate_source_state::dsl::revision.eq(current.revision)),
            )
            .set((
                fx_rate_source_state::dsl::automatic_enabled.eq(next.automatic_enabled),
                fx_rate_source_state::dsl::active_provider.eq(next.active_provider),
                fx_rate_source_state::dsl::pending_provider.eq(next.pending_provider),
                fx_rate_source_state::dsl::manual_override.eq(next.manual_override),
                fx_rate_source_state::dsl::revision.eq(next.revision),
                fx_rate_source_state::dsl::last_attempt_at.eq(next.last_attempt_at),
                fx_rate_source_state::dsl::last_success_at.eq(next.last_success_at),
                fx_rate_source_state::dsl::last_error_code.eq(next.last_error_code.clone()),
                fx_rate_source_state::dsl::updated_at.eq(next.updated_at),
            )),
            $conn,
        )
        .await
        .map_err(|source| db_error("replace FX source state", source))?;
        if affected != 1 {
            return Err(integrity(
                "FX source state compare-and-swap affected no row",
            ));
        }
        Ok::<_, FxRateRepositoryError>(next)
    }};
}

impl FxRateRepository {
    pub async fn append_automatic(
        database: &DatabaseRuntime,
        input: FxAutomaticObservationInput,
    ) -> Result<AppendFxObservationResult, FxRateRepositoryError> {
        Self::append(
            database,
            PreparedObservation::automatic(input),
            DatabaseWorkload::Background,
        )
        .await
    }

    pub async fn append_manual(
        database: &DatabaseRuntime,
        input: FxManualObservationInput,
    ) -> Result<AppendFxObservationResult, FxRateRepositoryError> {
        Self::append(
            database,
            PreparedObservation::manual(input),
            DatabaseWorkload::Foreground,
        )
        .await
    }

    async fn append(
        database: &DatabaseRuntime,
        prepared: PreparedObservation,
        workload: DatabaseWorkload,
    ) -> Result<AppendFxObservationResult, FxRateRepositoryError> {
        let observation_id = ID_GENERATOR.generate_id();
        let fact_ids = prepared
            .candidate
            .facts()
            .iter()
            .map(|_| ID_GENERATOR.generate_id())
            .collect::<Vec<_>>();
        let backend = database.backend();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_fx_source!(conn, backend);
                            let existing =
                                diesel_async::RunQueryDsl::first::<FxRateObservationRowDb>(
                                    fx_rate_observation::table
                                        .filter(
                                            fx_rate_observation::dsl::fingerprint
                                                .eq(&prepared.identity_fingerprint),
                                        )
                                        .select(FxRateObservationRowDb::as_select()),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| {
                                    db_error("find FX observation idempotency key", source)
                                })?
                                .map(|row| row.from_db());
                            if let Some(existing) = existing {
                                let observation = load_observation_aggregate!(conn, existing)?;
                                if !prepared.equivalent_to(&observation) {
                                    return Err(FxRateRepositoryError::ContentConflict);
                                }
                                let current = load_source_state!(conn)?;
                                let next =
                                    if prepared.candidate.kind() == FxObservationKind::Automatic {
                                        let next = source_state_after_success(&current, &prepared)?;
                                        replace_source_state!(conn, current, next)?
                                    } else {
                                        current
                                    };
                                return Ok(AppendFxObservationResult {
                                    observation,
                                    source_state: decode_source_state(next)?,
                                    created: false,
                                });
                            }

                            let (parent, facts) =
                                encode_observation(observation_id, &fact_ids, &prepared)?;
                            let observation = decode_observation(parent.clone(), facts.clone())?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(fx_rate_observation::table)
                                    .values(FxRateObservationRowDb::to_db(&parent)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert FX observation", source))?;
                            if affected != 1 {
                                return Err(integrity("FX observation insert affected no row"));
                            }
                            for fact in &facts {
                                let affected = diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(fx_rate_fact::table)
                                        .values(FxRateFactRowDb::to_db(fact)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("insert FX fact", source))?;
                                if affected != 1 {
                                    return Err(integrity("FX fact insert affected no row"));
                                }
                            }
                            let current = load_source_state!(conn)?;
                            let next = source_state_after_success(&current, &prepared)?;
                            let next = replace_source_state!(conn, current, next)?;
                            Ok(AppendFxObservationResult {
                                observation,
                                source_state: decode_source_state(next)?,
                                created: true,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn load_source_state(
        database: &DatabaseRuntime,
    ) -> Result<PersistedFxRateSourceState, FxRateRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let row = load_source_state!(&mut **conn)?;
                        decode_source_state(row)
                    })
                })
            })
            .await
    }

    pub async fn configure_automatic_source(
        database: &DatabaseRuntime,
        expected_revision: i64,
        enabled: bool,
        provider: FxRateProvider,
        updated_at: i64,
    ) -> Result<PersistedFxRateSourceState, FxRateRepositoryError> {
        if expected_revision < 0 || updated_at < 0 {
            return Err(FxRateRepositoryError::InvalidObservation(
                "FX source revision or update time is invalid",
            ));
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_fx_source!(conn, backend);
                            let current = load_source_state!(conn)?;
                            if current.revision != expected_revision {
                                return Err(FxRateRepositoryError::SourceRevisionConflict {
                                    expected: expected_revision,
                                    actual: current.revision,
                                });
                            }
                            let already_configured = current.automatic_enabled == enabled
                                && (!enabled || current.active_provider == provider)
                                && current.pending_provider.is_none();
                            if already_configured {
                                return decode_source_state(current);
                            }
                            let revision = next_source_revision(current.revision)?;
                            let (active_provider, pending_provider) =
                                if enabled && provider != current.active_provider {
                                    (current.active_provider, Some(provider))
                                } else {
                                    (provider, None)
                                };
                            let next = FxRateSourceStateRow {
                                id: 1,
                                automatic_enabled: enabled,
                                active_provider,
                                pending_provider,
                                manual_override: current.manual_override,
                                revision,
                                last_attempt_at: current.last_attempt_at,
                                last_success_at: current.last_success_at,
                                last_error_code: current.last_error_code.clone(),
                                updated_at,
                            };
                            let next = replace_source_state!(conn, current, next)?;
                            decode_source_state(next)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn record_automatic_failure(
        database: &DatabaseRuntime,
        provider: FxRateProvider,
        attempted_at: i64,
        error_code: &'static str,
    ) -> Result<PersistedFxRateSourceState, FxRateRepositoryError> {
        if attempted_at < 0 || error_code.is_empty() || error_code.len() > 64 {
            return Err(FxRateRepositoryError::InvalidObservation(
                "FX automatic failure metadata is invalid",
            ));
        }
        let backend = database.backend();
        database
            .run_domain_error(DatabaseWorkload::Background, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_fx_source!(conn, backend);
                            let current = load_source_state!(conn)?;
                            ensure_automatic_source_accepts(&current, provider)?;
                            if current
                                .last_attempt_at
                                .is_some_and(|last| last > attempted_at)
                            {
                                return decode_source_state(current);
                            }
                            if current.last_attempt_at == Some(attempted_at)
                                && current.last_error_code.as_deref() == Some(error_code)
                            {
                                return decode_source_state(current);
                            }
                            let next = FxRateSourceStateRow {
                                id: 1,
                                automatic_enabled: current.automatic_enabled,
                                active_provider: current.active_provider,
                                pending_provider: current.pending_provider,
                                manual_override: current.manual_override,
                                revision: next_source_revision(current.revision)?,
                                last_attempt_at: Some(attempted_at),
                                last_success_at: current.last_success_at,
                                last_error_code: Some(error_code.to_string()),
                                updated_at: attempted_at.max(current.updated_at),
                            };
                            let next = replace_source_state!(conn, current, next)?;
                            decode_source_state(next)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn load_observation(
        database: &DatabaseRuntime,
        observation_id: i64,
    ) -> Result<Option<PersistedFxRateObservation>, FxRateRepositoryError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let parent = diesel_async::RunQueryDsl::first::<FxRateObservationRowDb>(
                            fx_rate_observation::table
                                .filter(fx_rate_observation::dsl::id.eq(observation_id))
                                .select(FxRateObservationRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("load FX observation", source))?
                        .map(|row| row.from_db());
                        match parent {
                            Some(parent) => {
                                load_observation_aggregate!(&mut **conn, parent).map(Some)
                            }
                            None => Ok(None),
                        }
                    })
                })
            })
            .await
    }

    pub async fn load_fact(
        database: &DatabaseRuntime,
        fact_id: i64,
    ) -> Result<Option<PersistedFxRateFact>, FxRateRepositoryError> {
        let observation_id = database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<i64>(
                            fx_rate_fact::table
                                .filter(fx_rate_fact::dsl::id.eq(fact_id))
                                .select(fx_rate_fact::dsl::observation_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|source| db_error("locate FX fact", source))
                    })
                })
            })
            .await?;
        let Some(observation_id) = observation_id else {
            return Ok(None);
        };
        let observation = Self::load_observation(database, observation_id)
            .await?
            .ok_or_else(|| integrity("FX fact references a missing observation"))?;
        observation
            .facts
            .into_iter()
            .find(|fact| fact.id == fact_id)
            .map(Some)
            .ok_or_else(|| integrity("located FX fact disappeared from its observation"))
    }

    pub async fn list_facts(
        database: &DatabaseRuntime,
        cursor: Option<FxRateFactCursor>,
        limit: i64,
    ) -> Result<FxRateFactListPage, FxRateRepositoryError> {
        if !(1..=MAX_FX_FACT_LIST_LIMIT).contains(&limit)
            || cursor.is_some_and(|cursor| cursor.created_at < 0 || cursor.id <= 0)
        {
            return Err(FxRateRepositoryError::InvalidObservation(
                "FX fact list cursor or limit is invalid",
            ));
        }
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        if let Some(cursor) = cursor {
                            let persisted_created_at = diesel_async::RunQueryDsl::first::<i64>(
                                fx_rate_fact::table
                                    .filter(fx_rate_fact::dsl::id.eq(cursor.id))
                                    .select(fx_rate_fact::dsl::created_at),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("validate FX fact cursor", source))?;
                            if persisted_created_at != Some(cursor.created_at) {
                                return Err(FxRateRepositoryError::CursorNotFound);
                            }
                        }

                        let mut query = fx_rate_fact::table
                            .inner_join(fx_rate_observation::table)
                            .into_boxed();
                        if let Some(cursor) = cursor {
                            query = query.filter(
                                fx_rate_fact::dsl::created_at.lt(cursor.created_at).or(
                                    fx_rate_fact::dsl::created_at
                                        .eq(cursor.created_at)
                                        .and(fx_rate_fact::dsl::id.lt(cursor.id)),
                                ),
                            );
                        }
                        let selected = diesel_async::RunQueryDsl::load::<(
                            FxRateFactRowDb,
                            FxRateObservationRowDb,
                        )>(
                            query
                                .order((
                                    fx_rate_fact::dsl::created_at.desc(),
                                    fx_rate_fact::dsl::id.desc(),
                                ))
                                .limit(limit + 1)
                                .select((
                                    FxRateFactRowDb::as_select(),
                                    FxRateObservationRowDb::as_select(),
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("list FX facts", source))?;
                        let has_more = selected.len() > limit as usize;
                        let selected = selected
                            .into_iter()
                            .take(limit as usize)
                            .collect::<Vec<_>>();
                        if selected.is_empty() {
                            return Ok(FxRateFactListPage {
                                items: Vec::new(),
                                next_cursor: None,
                            });
                        }

                        let observation_ids = selected
                            .iter()
                            .map(|(_, observation)| *observation.id())
                            .collect::<BTreeSet<_>>();
                        let all_facts = diesel_async::RunQueryDsl::load::<FxRateFactRowDb>(
                            fx_rate_fact::table
                                .filter(
                                    fx_rate_fact::dsl::observation_id
                                        .eq_any(observation_ids.iter().copied()),
                                )
                                .order((
                                    fx_rate_fact::dsl::observation_id.asc(),
                                    fx_rate_fact::dsl::id.asc(),
                                ))
                                .select(FxRateFactRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load listed FX observation facts", source))?
                        .into_iter()
                        .map(|row| row.from_db())
                        .fold(
                            BTreeMap::<i64, Vec<FxRateFactRow>>::new(),
                            |mut grouped, fact| {
                                grouped.entry(fact.observation_id).or_default().push(fact);
                                grouped
                            },
                        );

                        let mut observations = BTreeMap::new();
                        for (_, observation) in &selected {
                            if observations.contains_key(observation.id()) {
                                continue;
                            }
                            let facts =
                                all_facts.get(observation.id()).cloned().unwrap_or_default();
                            observations.insert(
                                *observation.id(),
                                decode_observation(observation.clone().from_db(), facts)?,
                            );
                        }
                        let mut items = Vec::with_capacity(selected.len());
                        for (selected_fact, selected_observation) in selected {
                            let observation = observations
                                .get(selected_observation.id())
                                .cloned()
                                .ok_or_else(|| integrity("listed FX observation disappeared"))?;
                            let fact = observation
                                .facts
                                .iter()
                                .find(|fact| fact.id == *selected_fact.id())
                                .cloned()
                                .ok_or_else(|| integrity("listed FX fact disappeared"))?;
                            items.push(FxRateFactListItem { fact, observation });
                        }
                        let next_cursor = if has_more {
                            items.last().map(|item| FxRateFactCursor {
                                created_at: item.fact.created_at,
                                id: item.fact.id,
                            })
                        } else {
                            None
                        };
                        Ok(FxRateFactListPage { items, next_cursor })
                    })
                })
            })
            .await
    }

    pub async fn resolve(
        database: &DatabaseRuntime,
        source_currency: CurrencyCode,
        account_currency: CurrencyCode,
        pricing_at: i64,
    ) -> Result<FxRateSnapshot, FxRateRepositoryError> {
        if pricing_at < 0 {
            return Err(FxRateRepositoryError::InvalidObservation(
                "pricing time cannot be negative",
            ));
        }
        let anchor = load_latest_fact(database, None, pricing_at)
            .await?
            .ok_or(FxRateRepositoryError::GlobalRateMissing { pricing_at })?;
        if source_currency == account_currency {
            return snapshot_from_observation(
                source_currency,
                account_currency,
                FxRatio::same_currency(),
                None,
                true,
                anchor,
            );
        }

        let pair = (
            source_currency.as_str().to_string(),
            account_currency.as_str().to_string(),
        );
        let resolved = load_latest_fact(database, Some(pair), pricing_at)
            .await?
            .ok_or_else(|| FxRateRepositoryError::PairMissing {
                base_currency: source_currency.to_string(),
                quote_currency: account_currency.to_string(),
                pricing_at,
            })?;
        let selected = resolved
            .facts
            .iter()
            .find(|fact| {
                fact.candidate.pair().base() == &source_currency
                    && fact.candidate.pair().quote() == &account_currency
                    && fact.effective_at <= pricing_at
            })
            .cloned()
            .ok_or_else(|| integrity("selected FX pair fact is absent from its observation"))?;
        snapshot_from_observation(
            source_currency,
            account_currency,
            selected.candidate.ratio(),
            Some(selected.candidate.derivation()),
            false,
            resolved,
        )
    }
}

fn source_state_after_success(
    current: &FxRateSourceStateRow,
    prepared: &PreparedObservation,
) -> Result<FxRateSourceStateRow, FxRateRepositoryError> {
    let revision = next_source_revision(current.revision)?;
    match prepared.candidate.kind() {
        FxObservationKind::Automatic => {
            ensure_automatic_source_accepts(current, prepared.database_provider)?;
            Ok(FxRateSourceStateRow {
                id: 1,
                automatic_enabled: true,
                active_provider: prepared.database_provider,
                pending_provider: None,
                manual_override: false,
                revision,
                last_attempt_at: Some(
                    prepared
                        .fetched_at
                        .max(current.last_attempt_at.unwrap_or_default()),
                ),
                last_success_at: Some(
                    prepared
                        .fetched_at
                        .max(current.last_success_at.unwrap_or_default()),
                ),
                last_error_code: None,
                updated_at: prepared.fetched_at.max(current.updated_at),
            })
        }
        FxObservationKind::Manual => Ok(FxRateSourceStateRow {
            id: 1,
            automatic_enabled: false,
            active_provider: current.active_provider,
            pending_provider: None,
            manual_override: true,
            revision,
            last_attempt_at: current.last_attempt_at,
            last_success_at: Some(
                prepared
                    .fetched_at
                    .max(current.last_success_at.unwrap_or_default()),
            ),
            last_error_code: None,
            updated_at: prepared.fetched_at.max(current.updated_at),
        }),
    }
}

fn ensure_automatic_source_accepts(
    current: &FxRateSourceStateRow,
    provider: FxRateProvider,
) -> Result<(), FxRateRepositoryError> {
    if !current.automatic_enabled {
        return Err(FxRateRepositoryError::AutomaticSourceDisabled);
    }
    if current.active_provider != provider && current.pending_provider != Some(provider) {
        return Err(FxRateRepositoryError::SourceProviderConflict);
    }
    Ok(())
}

fn next_source_revision(revision: i64) -> Result<i64, FxRateRepositoryError> {
    revision
        .checked_add(1)
        .ok_or_else(|| integrity("FX source state revision is exhausted"))
}

fn decode_source_state(
    row: FxRateSourceStateRow,
) -> Result<PersistedFxRateSourceState, FxRateRepositoryError> {
    if row.id != 1
        || row.revision < 0
        || row.updated_at < 0
        || row.last_attempt_at.is_some_and(|value| value < 0)
        || row.last_success_at.is_some_and(|value| value < 0)
        || row
            .last_error_code
            .as_deref()
            .is_some_and(|value| value.is_empty() || value.len() > 64)
        || row
            .pending_provider
            .is_some_and(|provider| provider == row.active_provider)
    {
        return Err(integrity("FX source singleton contains invalid state"));
    }
    Ok(PersistedFxRateSourceState {
        automatic_enabled: row.automatic_enabled,
        active_provider: row.active_provider,
        pending_provider: row.pending_provider,
        manual_override: row.manual_override,
        revision: row.revision,
        last_attempt_at: row.last_attempt_at,
        last_success_at: row.last_success_at,
        last_error_code: row.last_error_code,
        updated_at: row.updated_at,
    })
}

async fn load_latest_fact(
    database: &DatabaseRuntime,
    pair: Option<(String, String)>,
    pricing_at: i64,
) -> Result<Option<PersistedFxRateObservation>, FxRateRepositoryError> {
    database
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let mut query = fx_rate_fact::table
                        .inner_join(fx_rate_observation::table)
                        .filter(fx_rate_fact::dsl::effective_at.le(pricing_at))
                        .filter(fx_rate_observation::dsl::fetched_at.le(pricing_at))
                        .filter(fx_rate_observation::dsl::created_at.le(pricing_at))
                        .into_boxed();
                    if let Some((base, quote)) = pair {
                        query = query
                            .filter(fx_rate_fact::dsl::base_currency.eq(base))
                            .filter(fx_rate_fact::dsl::quote_currency.eq(quote));
                    }
                    let selected = diesel_async::RunQueryDsl::first::<(
                        FxRateFactRowDb,
                        FxRateObservationRowDb,
                    )>(
                        query
                            .order((
                                fx_rate_fact::dsl::effective_at.desc(),
                                fx_rate_fact::dsl::id.desc(),
                            ))
                            .select((
                                FxRateFactRowDb::as_select(),
                                FxRateObservationRowDb::as_select(),
                            )),
                        &mut **conn,
                    )
                    .await
                    .optional()
                    .map_err(|source| db_error("resolve latest FX fact", source))?;
                    match selected {
                        Some((_fact, observation)) => {
                            load_observation_aggregate!(&mut **conn, observation.from_db())
                                .map(Some)
                        }
                        None => Ok(None),
                    }
                })
            })
        })
        .await
}

fn snapshot_from_observation(
    source_currency: CurrencyCode,
    account_currency: CurrencyCode,
    ratio: FxRatio,
    derivation: Option<FxRateDerivation>,
    readiness_anchor_only: bool,
    observation: PersistedFxRateObservation,
) -> Result<FxRateSnapshot, FxRateRepositoryError> {
    let fact = if readiness_anchor_only {
        observation
            .facts
            .iter()
            .max_by_key(|fact| (fact.effective_at, fact.id))
    } else {
        observation.facts.iter().find(|fact| {
            fact.candidate.pair().base() == &source_currency
                && fact.candidate.pair().quote() == &account_currency
                && fact.candidate.ratio() == ratio
        })
    }
    .ok_or_else(|| integrity("resolved FX observation contains no selected fact"))?;
    Ok(FxRateSnapshot {
        source_currency,
        account_currency,
        ratio,
        fact_id: fact.id,
        observation_id: observation.id,
        derivation,
        readiness_anchor_only,
        provider: observation.database_provider,
        provider_date: observation.database_provider_date,
        published_at: observation.published_at,
        fetched_at: observation.fetched_at,
        effective_at: fact.effective_at,
        created_at: observation.created_at,
    })
}

fn encode_observation(
    observation_id: i64,
    fact_ids: &[i64],
    prepared: &PreparedObservation,
) -> Result<(FxRateObservationRow, Vec<FxRateFactRow>), FxRateRepositoryError> {
    if fact_ids.len() != prepared.candidate.facts().len() {
        return Err(integrity("FX fact ID allocation length mismatch"));
    }
    let provider_date = prepared.database_provider_date.to_string();
    let created_at = prepared.fetched_at;
    let parent = FxRateObservationRow {
        id: observation_id,
        kind: prepared.candidate.kind(),
        provider: prepared.database_provider,
        provider_date: provider_date.clone(),
        published_at: prepared.published_at,
        fetched_at: prepared.fetched_at,
        effective_at: prepared.effective_at,
        server_local_date: prepared.candidate.server_local_date().to_string(),
        fingerprint: prepared.identity_fingerprint.clone(),
        raw_sha256: prepared.raw_sha256.clone(),
        manual_reason: prepared.manual_reason.clone(),
        created_at,
    };
    let facts = prepared
        .candidate
        .facts()
        .iter()
        .enumerate()
        .map(|(ordinal, candidate)| {
            let parent_ids = candidate
                .parent_ordinals()
                .iter()
                .map(|ordinal| {
                    fact_ids
                        .get(usize::from(*ordinal))
                        .copied()
                        .ok_or_else(|| integrity("FX parent ordinal is out of bounds"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            let fingerprint = fact_fingerprint(&prepared.identity_fingerprint, ordinal, candidate);
            Ok(FxRateFactRow {
                id: fact_ids[ordinal],
                observation_id,
                base_currency: candidate.pair().base().to_string(),
                quote_currency: candidate.pair().quote().to_string(),
                rate_numerator: candidate.ratio().numerator(),
                rate_denominator: candidate.ratio().denominator(),
                derivation: candidate.derivation(),
                parent_fact_id_a: parent_ids.first().copied(),
                parent_fact_id_b: parent_ids.get(1).copied(),
                provider_date: provider_date.clone(),
                published_at: prepared.published_at,
                effective_at: prepared.effective_at,
                fingerprint,
                created_at,
            })
        })
        .collect::<Result<Vec<_>, FxRateRepositoryError>>()?;
    Ok((parent, facts))
}

fn decode_observation(
    parent: FxRateObservationRow,
    facts: Vec<FxRateFactRow>,
) -> Result<PersistedFxRateObservation, FxRateRepositoryError> {
    validate_fact_count(facts.len()).map_err(|_| {
        integrity(format!(
            "FX observation {} has an out-of-bounds fact count",
            parent.id
        ))
    })?;
    validate_sha256("observation identity fingerprint", &parent.fingerprint).map_err(|_| {
        integrity(format!(
            "FX observation {} has invalid fingerprint",
            parent.id
        ))
    })?;
    if let Some(raw_sha256) = &parent.raw_sha256 {
        validate_sha256("raw response fingerprint", raw_sha256)
            .map_err(|_| integrity(format!("FX observation {} has invalid raw hash", parent.id)))?;
    }
    if parent.id <= 0
        || parent.published_at < 0
        || parent.fetched_at < 0
        || parent.published_at > parent.fetched_at
        || parent.effective_at < 0
        || parent.created_at < 0
        || parent.created_at != parent.fetched_at
    {
        return Err(integrity(format!(
            "FX observation {} has invalid timestamps",
            parent.id
        )));
    }
    let provider_date = parse_date(&parent.provider_date, "provider date")?;
    let server_local_date = parse_date(&parent.server_local_date, "server local date")?;
    let manual_reason = match parent.kind {
        FxObservationKind::Automatic => {
            if parent.manual_reason.is_some() {
                return Err(integrity(format!(
                    "automatic FX observation {} has a manual reason",
                    parent.id
                )));
            }
            None
        }
        FxObservationKind::Manual => {
            if parent.raw_sha256.is_some() {
                return Err(integrity(format!(
                    "manual FX observation {} has a raw response hash",
                    parent.id
                )));
            }
            let reason = parent.manual_reason.as_deref().unwrap_or_default();
            let trimmed = reason.trim();
            if trimmed != reason || !(1..=500).contains(&reason.chars().count()) {
                return Err(integrity(format!(
                    "manual FX observation {} has an invalid reason",
                    parent.id
                )));
            }
            Some(reason.to_string())
        }
    };

    let mut id_to_ordinal = BTreeMap::<i64, u16>::new();
    let mut persisted_facts = Vec::with_capacity(facts.len());
    let mut candidates = Vec::with_capacity(facts.len());
    for (ordinal, fact) in facts.into_iter().enumerate() {
        if fact.observation_id != parent.id
            || fact.id <= 0
            || fact.provider_date != parent.provider_date
            || fact.published_at != parent.published_at
            || fact.effective_at != parent.effective_at
            || fact.created_at != parent.created_at
        {
            return Err(integrity(format!(
                "FX fact {} disagrees with observation {} metadata",
                fact.id, parent.id
            )));
        }
        let pair = FxRatePair::try_new(
            CurrencyCode::parse(&fact.base_currency)
                .map_err(|_| integrity(format!("FX fact {} has invalid base currency", fact.id)))?,
            CurrencyCode::parse(&fact.quote_currency).map_err(|_| {
                integrity(format!("FX fact {} has invalid quote currency", fact.id))
            })?,
        )
        .map_err(|_| integrity(format!("FX fact {} has an invalid pair", fact.id)))?;
        let ratio = FxRatio::try_new(fact.rate_numerator, fact.rate_denominator)
            .map_err(|_| integrity(format!("FX fact {} has an invalid ratio", fact.id)))?;
        if ratio.numerator() != fact.rate_numerator || ratio.denominator() != fact.rate_denominator
        {
            return Err(integrity(format!(
                "FX fact {} ratio is not gcd-normalized",
                fact.id
            )));
        }
        let parent_fact_ids = [fact.parent_fact_id_a, fact.parent_fact_id_b]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let parent_ordinals = parent_fact_ids
            .iter()
            .map(|parent_id| {
                id_to_ordinal.get(parent_id).copied().ok_or_else(|| {
                    integrity(format!(
                        "FX fact {} references a parent outside its earlier observation facts",
                        fact.id
                    ))
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let candidate = FxFactCandidate::try_new(pair, ratio, fact.derivation, parent_ordinals)
            .map_err(|_| {
                integrity(format!(
                    "FX fact {} has invalid derivation parents",
                    fact.id
                ))
            })?;
        let expected_fingerprint = fact_fingerprint(&parent.fingerprint, ordinal, &candidate);
        if fact.fingerprint != expected_fingerprint {
            return Err(integrity(format!(
                "FX fact {} fingerprint does not match canonical content",
                fact.id
            )));
        }
        let ordinal = u16::try_from(ordinal)
            .map_err(|_| integrity("FX observation fact ordinal exceeds u16"))?;
        id_to_ordinal.insert(fact.id, ordinal);
        candidates.push(candidate.clone());
        persisted_facts.push(PersistedFxRateFact {
            id: fact.id,
            observation_id: fact.observation_id,
            candidate,
            parent_fact_ids,
            provider_date,
            published_at: fact.published_at,
            effective_at: fact.effective_at,
            fingerprint: fact.fingerprint,
            created_at: fact.created_at,
        });
    }
    let candidate = match parent.kind {
        FxObservationKind::Automatic => FxObservationCandidate::automatic(
            parent.provider,
            provider_date,
            server_local_date,
            parent.fetched_at,
            candidates,
        ),
        FxObservationKind::Manual => FxObservationCandidate::manual_with_facts(
            server_local_date,
            parent.fetched_at,
            candidates,
        ),
    }
    .map_err(|_| integrity(format!("FX observation {} candidate is invalid", parent.id)))?;
    Ok(PersistedFxRateObservation {
        id: parent.id,
        candidate,
        database_provider: parent.provider,
        database_provider_date: provider_date,
        published_at: parent.published_at,
        fetched_at: parent.fetched_at,
        effective_at: parent.effective_at,
        identity_fingerprint: parent.fingerprint,
        raw_sha256: parent.raw_sha256,
        manual_reason,
        created_at: parent.created_at,
        facts: persisted_facts,
    })
}

fn validate_fact_count(count: usize) -> Result<(), FxRateRepositoryError> {
    if count == 0 || count > MAX_FX_FACTS_PER_OBSERVATION {
        return Err(FxRateRepositoryError::InvalidObservation(
            "FX observation fact count is outside the bounded repository range",
        ));
    }
    Ok(())
}

fn validate_sha256(label: &'static str, value: &str) -> Result<(), FxRateRepositoryError> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(FxRateRepositoryError::InvalidObservation(label));
    }
    Ok(())
}

fn parse_date(value: &str, label: &'static str) -> Result<NaiveDate, FxRateRepositoryError> {
    let parsed = NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| integrity(format!("persisted FX {label} is invalid")))?;
    if parsed.to_string() != value {
        return Err(integrity(format!("persisted FX {label} is not canonical")));
    }
    Ok(parsed)
}

fn automatic_identity_fingerprint(
    provider: FxRateProvider,
    provider_date: NaiveDate,
    server_local_date: NaiveDate,
    source_fingerprint: &str,
) -> String {
    sha256(&format!(
        "fx-observation-key:v1\nsource-instance:1\nkind:AUTOMATIC\nprovider:{}\nprovider-date:{provider_date}\nserver-local-date:{server_local_date}\nsource-fingerprint:{source_fingerprint}",
        provider_name(provider),
    ))
}

fn manual_identity_fingerprint(operation_id: Uuid) -> String {
    sha256(&format!(
        "fx-observation-key:v1\nsource-instance:1\nkind:MANUAL\noperation-id:{operation_id}"
    ))
}

fn fact_fingerprint(
    observation_fingerprint: &str,
    ordinal: usize,
    candidate: &FxFactCandidate,
) -> String {
    let parents = candidate
        .parent_ordinals()
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(",");
    sha256(&format!(
        "fx-fact:v1\nobservation:{observation_fingerprint}\nordinal:{ordinal}\nbase:{}\nquote:{}\nnumerator:{}\ndenominator:{}\nderivation:{}\nparents:{parents}",
        candidate.pair().base(),
        candidate.pair().quote(),
        candidate.ratio().numerator(),
        candidate.ratio().denominator(),
        derivation_name(candidate.derivation()),
    ))
}

fn sha256(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))
}

const fn provider_name(provider: FxRateProvider) -> &'static str {
    match provider {
        FxRateProvider::Ecb => "ECB",
    }
}

const fn derivation_name(derivation: FxRateDerivation) -> &'static str {
    match derivation {
        FxRateDerivation::Direct => "DIRECT",
        FxRateDerivation::Inverse => "INVERSE",
        FxRateDerivation::Triangulated => "TRIANGULATED",
    }
}

#[cfg(test)]
mod tests {
    use futures::future::join_all;

    use super::*;
    use crate::database::TestDatabase;

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 8, day).unwrap()
    }

    fn currency(code: &str) -> CurrencyCode {
        CurrencyCode::parse(code).unwrap()
    }

    fn pair(base: &str, quote: &str) -> FxRatePair {
        FxRatePair::try_new(currency(base), currency(quote)).unwrap()
    }

    fn automatic_input(
        provider_date: NaiveDate,
        local_date: NaiveDate,
        published_at: i64,
        fetched_at: i64,
        effective_at: i64,
        source_fingerprint: char,
    ) -> FxAutomaticObservationInput {
        let facts = vec![
            FxFactCandidate::try_new(
                pair("EUR", "USD"),
                FxRatio::try_new(5, 4).unwrap(),
                FxRateDerivation::Direct,
                vec![],
            )
            .unwrap(),
            FxFactCandidate::try_new(
                pair("USD", "EUR"),
                FxRatio::try_new(4, 5).unwrap(),
                FxRateDerivation::Inverse,
                vec![0],
            )
            .unwrap(),
            FxFactCandidate::try_new(
                pair("EUR", "CNY"),
                FxRatio::try_new(35, 4).unwrap(),
                FxRateDerivation::Direct,
                vec![],
            )
            .unwrap(),
            FxFactCandidate::try_new(
                pair("CNY", "EUR"),
                FxRatio::try_new(4, 35).unwrap(),
                FxRateDerivation::Inverse,
                vec![2],
            )
            .unwrap(),
            FxFactCandidate::try_new(
                pair("USD", "CNY"),
                FxRatio::try_new(7, 1).unwrap(),
                FxRateDerivation::Triangulated,
                vec![0, 2],
            )
            .unwrap(),
            FxFactCandidate::try_new(
                pair("CNY", "USD"),
                FxRatio::try_new(1, 7).unwrap(),
                FxRateDerivation::Triangulated,
                vec![2, 0],
            )
            .unwrap(),
        ];
        let candidate = FxObservationCandidate::automatic(
            FxRateProvider::Ecb,
            provider_date,
            local_date,
            fetched_at,
            facts,
        )
        .unwrap();
        FxAutomaticObservationInput::try_new(
            candidate,
            published_at,
            effective_at,
            source_fingerprint.to_string().repeat(64),
            Some("b".repeat(64)),
        )
        .unwrap()
    }

    async fn exercise_repository(database: &DatabaseRuntime) {
        let input = automatic_input(date(24), date(25), 90, 200, 100, 'a');
        let inserted = FxRateRepository::append_automatic(database, input.clone())
            .await
            .unwrap();
        assert!(inserted.created);
        assert_eq!(inserted.observation.facts.len(), 6);
        let replay = FxRateRepository::append_automatic(database, input)
            .await
            .unwrap();
        assert!(!replay.created);
        assert_eq!(replay.observation, inserted.observation);
        let conflicting_automatic = FxAutomaticObservationInput::try_new(
            FxObservationCandidate::automatic(
                FxRateProvider::Ecb,
                date(24),
                date(25),
                200,
                vec![
                    FxFactCandidate::try_new(
                        pair("USD", "CNY"),
                        FxRatio::try_new(9, 1).unwrap(),
                        FxRateDerivation::Direct,
                        vec![],
                    )
                    .unwrap(),
                ],
            )
            .unwrap(),
            90,
            100,
            "a".repeat(64),
            Some("e".repeat(64)),
        )
        .unwrap();
        assert!(matches!(
            FxRateRepository::append_automatic(database, conflicting_automatic).await,
            Err(FxRateRepositoryError::ContentConflict)
        ));
        assert_eq!(
            FxRateRepository::load_observation(database, inserted.observation.id)
                .await
                .unwrap(),
            Some(inserted.observation.clone())
        );
        let selected_fact = inserted.observation.facts[4].clone();
        assert_eq!(
            FxRateRepository::load_fact(database, selected_fact.id)
                .await
                .unwrap(),
            Some(selected_fact)
        );

        assert!(matches!(
            FxRateRepository::resolve(database, currency("USD"), currency("CNY"), 99).await,
            Err(FxRateRepositoryError::GlobalRateMissing { .. })
        ));
        assert!(matches!(
            FxRateRepository::resolve(database, currency("USD"), currency("CNY"), 199).await,
            Err(FxRateRepositoryError::GlobalRateMissing { .. })
        ));
        let usd_cny = FxRateRepository::resolve(database, currency("USD"), currency("CNY"), 200)
            .await
            .unwrap();
        assert_eq!(usd_cny.ratio, FxRatio::try_new(7, 1).unwrap());
        assert_eq!(usd_cny.derivation, Some(FxRateDerivation::Triangulated));
        assert_eq!(usd_cny.convert_picos(11).unwrap(), 77);
        let same = FxRateRepository::resolve(database, currency("USD"), currency("USD"), 200)
            .await
            .unwrap();
        assert_eq!(same.ratio, FxRatio::same_currency());
        assert!(same.readiness_anchor_only);
        assert_eq!(same.convert_picos(11).unwrap(), 11);
        assert!(matches!(
            FxRateRepository::resolve(database, currency("GBP"), currency("CNY"), 200).await,
            Err(FxRateRepositoryError::PairMissing { .. })
        ));

        let next_day = FxRateRepository::append_automatic(
            database,
            automatic_input(date(24), date(26), 250, 300, 300, 'a'),
        )
        .await
        .unwrap();
        assert!(
            next_day.created,
            "the same rates on a new local day are a new observation"
        );

        let operation = Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040506").unwrap();
        let manual = FxManualObservationInput::try_new(
            operation,
            pair("USD", "CNY"),
            FxRatio::try_new(8, 1).unwrap(),
            " operator correction ",
            400,
            date(26),
        )
        .unwrap();
        let manual_insert = FxRateRepository::append_manual(database, manual.clone())
            .await
            .unwrap();
        assert!(manual_insert.created);
        assert_eq!(
            manual_insert.observation.manual_reason.as_deref(),
            Some("operator correction")
        );
        assert_eq!(manual_insert.observation.facts.len(), 2);
        assert!(
            !FxRateRepository::append_manual(database, manual)
                .await
                .unwrap()
                .created
        );
        let delayed_replay = FxRateRepository::append_manual(
            database,
            FxManualObservationInput::try_new(
                operation,
                pair("USD", "CNY"),
                FxRatio::try_new(8, 1).unwrap(),
                "operator correction",
                999,
                date(27),
            )
            .unwrap(),
        )
        .await
        .unwrap();
        assert!(!delayed_replay.created);
        assert_eq!(delayed_replay.observation.id, manual_insert.observation.id);
        let direct =
            FxRateRepository::resolve(database, currency("USD"), currency("CNY"), i64::MAX)
                .await
                .unwrap();
        assert_eq!(direct.ratio, FxRatio::try_new(8, 1).unwrap());
        let inverse =
            FxRateRepository::resolve(database, currency("CNY"), currency("USD"), i64::MAX)
                .await
                .unwrap();
        assert_eq!(inverse.ratio, FxRatio::try_new(1, 8).unwrap());

        let conflict = FxManualObservationInput::try_new(
            operation,
            pair("USD", "CNY"),
            FxRatio::try_new(9, 1).unwrap(),
            "different",
            400,
            date(26),
        )
        .unwrap();
        assert!(matches!(
            FxRateRepository::append_manual(database, conflict).await,
            Err(FxRateRepositoryError::ContentConflict)
        ));

        let tie_break = FxRateRepository::append_manual(
            database,
            FxManualObservationInput::try_new(
                Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040507").unwrap(),
                pair("USD", "CNY"),
                FxRatio::try_new(9, 1).unwrap(),
                "same millisecond correction",
                400,
                date(26),
            )
            .unwrap(),
        )
        .await
        .unwrap();
        let latest =
            FxRateRepository::resolve(database, currency("USD"), currency("CNY"), i64::MAX)
                .await
                .unwrap();
        assert_eq!(latest.observation_id, tie_break.observation.id);
        assert_eq!(latest.ratio, FxRatio::try_new(9, 1).unwrap());

        let first_page = FxRateRepository::list_facts(database, None, 3)
            .await
            .unwrap();
        assert_eq!(first_page.items.len(), 3);
        assert!(first_page.items.windows(2).all(|items| {
            (items[0].fact.created_at, items[0].fact.id)
                > (items[1].fact.created_at, items[1].fact.id)
        }));
        let cursor = first_page.next_cursor.expect("more FX facts should remain");
        assert_eq!(cursor.created_at, first_page.items[2].fact.created_at);
        assert_eq!(cursor.id, first_page.items[2].fact.id);
        let second_page = FxRateRepository::list_facts(database, Some(cursor), 3)
            .await
            .unwrap();
        assert_eq!(second_page.items.len(), 3);
        assert!(first_page.items.iter().all(|left| {
            second_page
                .items
                .iter()
                .all(|right| left.fact.id != right.fact.id)
        }));
        assert!(matches!(
            FxRateRepository::list_facts(
                database,
                Some(FxRateFactCursor {
                    created_at: cursor.created_at,
                    id: i64::MAX,
                }),
                3,
            )
            .await,
            Err(FxRateRepositoryError::CursorNotFound)
        ));
    }

    #[tokio::test]
    async fn sqlite_fx_repository_is_idempotent_bounded_and_time_deterministic() {
        let database = TestDatabase::new_sqlite_default("r76-fx-rate-repository.sqlite").await;
        exercise_repository(&database).await;
        assert_eq!(FX_OBSERVATION_QUERY_COUNT, 2);
        assert_eq!(FX_SAME_CURRENCY_RESOLVE_QUERY_COUNT, 2);
        assert_eq!(FX_PAIR_RESOLVE_QUERY_COUNT, 3);
        let plan = database.sqlite_query_plan(
            "SELECT * FROM fx_rate_fact INDEXED BY idx_fx_fact_pair_latest
             WHERE base_currency = 'USD' AND quote_currency = 'CNY'
               AND effective_at <= 400 ORDER BY effective_at DESC, id DESC LIMIT 1",
        );
        assert!(
            plan.iter()
                .any(|line| line.contains("idx_fx_fact_pair_latest"))
        );
    }

    #[tokio::test]
    async fn sqlite_fx_resolver_selects_latest_from_one_thousand_facts_with_fixed_query_count() {
        const FACT_COUNT: usize = 1_000;
        let started = std::time::Instant::now();
        let database = TestDatabase::new_sqlite_default("r76-fx-rate-1000-resolver.sqlite").await;
        let observations = (1..=FACT_COUNT)
            .map(|ordinal| {
                let id = 10_000 + ordinal;
                format!(
                    "({id}, 'AUTOMATIC', 'ECB', '2026-08-24', {ordinal}, {ordinal}, \
                     {ordinal}, '2026-08-24', '{:064x}', NULL, NULL, {ordinal})",
                    100_000 + ordinal,
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let facts = (1..=FACT_COUNT)
            .map(|ordinal| {
                let observation_id = 10_000 + ordinal;
                let fact_id = 20_000 + ordinal;
                let observation_fingerprint = format!("{:064x}", 100_000 + ordinal);
                let candidate = FxFactCandidate::try_new(
                    pair("USD", "CNY"),
                    FxRatio::try_new(ordinal as i64, 1).unwrap(),
                    FxRateDerivation::Direct,
                    Vec::new(),
                )
                .unwrap();
                let fingerprint = fact_fingerprint(&observation_fingerprint, 0, &candidate);
                format!(
                    "({fact_id}, {observation_id}, 'USD', 'CNY', {ordinal}, 1, 'DIRECT', \
                     NULL, NULL, '2026-08-24', {ordinal}, {ordinal}, '{fingerprint}', {ordinal})",
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        database
            .execute_unbounded_fixture_batch(format!(
                "INSERT INTO fx_rate_observation (
                    id, kind, provider, provider_date, published_at, fetched_at,
                    effective_at, server_local_date, fingerprint, raw_sha256,
                    manual_reason, created_at
                 ) VALUES {observations};
                 INSERT INTO fx_rate_fact (
                    id, observation_id, base_currency, quote_currency,
                    rate_numerator, rate_denominator, derivation,
                    parent_fact_id_a, parent_fact_id_b, provider_date,
                    published_at, effective_at, fingerprint, created_at
                 ) VALUES {facts};"
            ))
            .await;

        let resolved = FxRateRepository::resolve(
            database.runtime().as_ref(),
            currency("USD"),
            currency("CNY"),
            FACT_COUNT as i64,
        )
        .await
        .expect("latest fact should resolve from the 1,000-fact fixture");
        assert_eq!(resolved.fact_id, 20_000 + FACT_COUNT as i64);
        assert_eq!(resolved.observation_id, 10_000 + FACT_COUNT as i64);
        assert_eq!(
            resolved.ratio,
            FxRatio::try_new(FACT_COUNT as i64, 1).unwrap()
        );
        assert_eq!(FX_PAIR_RESOLVE_QUERY_COUNT, 3);
        let plan = database.sqlite_query_plan(
            "SELECT * FROM fx_rate_fact INDEXED BY idx_fx_fact_pair_latest
             WHERE base_currency = 'USD' AND quote_currency = 'CNY'
               AND effective_at <= 1000 ORDER BY effective_at DESC, id DESC LIMIT 1",
        );
        assert!(
            plan.iter()
                .any(|line| line.contains("idx_fx_fact_pair_latest"))
        );
        eprintln!(
            "R7.6 performance: fixture=1000 FX facts resolver; elapsed_ms={}; query_count={}; peak_rss_kib={}",
            started.elapsed().as_millis(),
            FX_PAIR_RESOLVE_QUERY_COUNT,
            crate::database::test_support::process_peak_resident_kib().unwrap_or(0),
        );
    }

    #[tokio::test]
    async fn sqlite_fx_repository_serializes_duplicate_automatic_writers() {
        let database = TestDatabase::new_sqlite_default("r76-fx-rate-concurrent.sqlite").await;
        let input = automatic_input(date(24), date(25), 90, 200, 100, 'c');
        let writes = (0..8).map(|_| {
            let database = database.runtime();
            let input = input.clone();
            tokio::spawn(async move { FxRateRepository::append_automatic(&database, input).await })
        });
        let results = join_all(writes).await;
        let mut created = 0;
        let mut ids = Vec::new();
        for result in results {
            let result = result.unwrap().unwrap();
            created += usize::from(result.created);
            ids.push(result.observation.id);
        }
        assert_eq!(created, 1);
        assert!(ids.windows(2).all(|pair| pair[0] == pair[1]));
    }

    #[tokio::test]
    async fn sqlite_fx_append_only_and_integrity_corruption_fail_closed() {
        let database = TestDatabase::new_sqlite_default("r76-fx-rate-integrity.sqlite").await;
        let observation = FxRateRepository::append_automatic(
            &database,
            automatic_input(date(24), date(25), 90, 200, 100, 'd'),
        )
        .await
        .unwrap()
        .observation;
        assert!(
            database
                .execute_batch(format!(
                    "UPDATE fx_rate_observation SET fetched_at = 201 WHERE id = {}",
                    observation.id
                ))
                .await
                .is_err()
        );
        assert!(
            database
                .execute_batch(format!(
                    "DELETE FROM fx_rate_fact WHERE observation_id = {}",
                    observation.id
                ))
                .await
                .is_err()
        );
        let corrupt_id = ID_GENERATOR.generate_id();
        database
            .execute_batch(format!(
                "INSERT INTO fx_rate_fact (
                    id, observation_id, base_currency, quote_currency,
                    rate_numerator, rate_denominator, derivation,
                    parent_fact_id_a, parent_fact_id_b, provider_date,
                    published_at, effective_at, fingerprint, created_at
                 ) VALUES (
                    {corrupt_id}, {}, 'GBP', 'USD', 2, 1, 'DIRECT',
                    NULL, NULL, '2026-08-24', 90, 100, '{}', 200
                 )",
                observation.id,
                "f".repeat(64),
            ))
            .await
            .unwrap();
        assert!(matches!(
            FxRateRepository::resolve(&database, currency("GBP"), currency("USD"), 200).await,
            Err(FxRateRepositoryError::Integrity(_))
        ));
    }

    #[tokio::test]
    async fn fx_input_and_conversion_bounds_fail_closed() {
        let candidate = FxObservationCandidate::automatic(
            FxRateProvider::Ecb,
            date(24),
            date(25),
            100,
            vec![
                FxFactCandidate::try_new(
                    pair("USD", "CNY"),
                    FxRatio::try_new(7, 1).unwrap(),
                    FxRateDerivation::Direct,
                    vec![],
                )
                .unwrap(),
            ],
        )
        .unwrap();
        assert!(
            FxAutomaticObservationInput::try_new(candidate, 101, 100, "A".repeat(64), None,)
                .is_err()
        );
        assert!(
            FxManualObservationInput::try_new(
                Uuid::nil(),
                pair("USD", "CNY"),
                FxRatio::try_new(7, 1).unwrap(),
                " ",
                1,
                date(25),
            )
            .is_err()
        );

        let database = TestDatabase::new_sqlite_default("r76-fx-rate-overflow.sqlite").await;
        FxRateRepository::append_manual(
            &database,
            FxManualObservationInput::try_new(
                Uuid::parse_str("018f4f52-b6a1-7b5d-b5a1-010203040508").unwrap(),
                pair("USD", "CNY"),
                FxRatio::try_new(i64::MAX, 1).unwrap(),
                "extreme",
                1,
                date(25),
            )
            .unwrap(),
        )
        .await
        .unwrap();
        let snapshot = FxRateRepository::resolve(&database, currency("USD"), currency("CNY"), 1)
            .await
            .unwrap();
        assert!(matches!(
            snapshot.convert_picos(i64::MAX),
            Err(FxRateRepositoryError::Conversion(
                FxRatioError::ArithmeticOverflow
            ))
        ));
    }

    #[tokio::test]
    #[ignore = "requires the dedicated R7.6 PostgreSQL 17 database"]
    async fn postgres17_fx_repository_matches_sqlite_contract() {
        const URL_ENV: &str = "CYDER_R76_POSTGRES_MIGRATION_TEST_URL";
        const DATABASE_NAME: &str = "cyder_r76_migration_test";
        let url = std::env::var(URL_ENV).expect("PostgreSQL test URL must be configured");
        TestDatabase::reset_dedicated_postgres17_schema(&url, DATABASE_NAME, "postgres");
        let database = TestDatabase::new_postgres(&url).await;
        exercise_repository(&database).await;
    }
}
