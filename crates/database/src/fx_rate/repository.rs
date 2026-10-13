use crate::operation_audit::{
    DatabaseMutationAudit,
    mutation::{MutationAudit, append_mutation_audit},
};
use cyder_domain::operation_audit::{AuditSummary, OperationKind, OperationTarget};

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use diesel::prelude::*;

use super::*;
use crate::{
    fx::{
        _postgres_model, _sqlite_model, FxRateFactRow, FxRateObservationRow, FxRateSourceStateRow,
    },
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, RuntimeConnection,
        db_execute as async_db_execute,
    },
};

macro_rules! fx_snapshot_transaction {
    ($connection:ident as $conn:ident, $block:block) => {{
        match $connection {
            RuntimeConnection::Postgres($conn) => {
                #[allow(unused_imports)]
                use crate::_postgres_schema::*;
                #[allow(unused_imports)]
                use _postgres_model::*;
                (&mut **$conn)
                    .build_transaction()
                    .repeatable_read()
                    .read_only()
                    .run(async move |$conn| $block)
                    .await
            }
            RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use crate::_sqlite_schema::*;
                #[allow(unused_imports)]
                use _sqlite_model::*;
                use diesel_async::AsyncConnection;
                (&mut **$conn).transaction(async move |$conn| $block).await
            }
        }
    }};
}

#[derive(QueryableByName)]
struct FxSourceLockRow {
    #[diesel(sql_type = diesel::sql_types::SmallInt)]
    id: i16,
}

macro_rules! lock_source {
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
                .map_err(|source| db_error("lock FX source state", source))?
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
                .map_err(|source| db_error("acquire SQLite FX write transaction", source))?;
                diesel_async::RunQueryDsl::first::<i16>(
                    fx_rate_source_state::table
                        .filter(fx_rate_source_state::dsl::id.eq(1))
                        .select(fx_rate_source_state::dsl::id),
                    &mut *$conn,
                )
                .await
                .optional()
                .map_err(|source| db_error("load FX source state", source))?
            }
        };
        if singleton != Some(1) {
            return Err(integrity("FX source singleton id=1 is missing"));
        }
    }};
}

macro_rules! load_state {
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

macro_rules! load_aggregate {
    ($conn:expr, $observation_id:expr) => {{
        let observation_id = $observation_id;
        let parent = diesel_async::RunQueryDsl::first::<FxRateObservationRowDb>(
            fx_rate_observation::table
                .filter(fx_rate_observation::dsl::id.eq(observation_id))
                .select(FxRateObservationRowDb::as_select()),
            $conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load FX observation", source))?
        .map(|row| row.from_db());
        match parent {
            Some(parent) => {
                let facts = diesel_async::RunQueryDsl::load::<FxRateFactRowDb>(
                    fx_rate_fact::table
                        .filter(fx_rate_fact::dsl::observation_id.eq(observation_id))
                        .order(fx_rate_fact::dsl::ordinal.asc())
                        .limit((MAX_FX_FACTS_PER_OBSERVATION + 1) as i64)
                        .select(FxRateFactRowDb::as_select()),
                    $conn,
                )
                .await
                .map_err(|source| db_error("load FX observation facts", source))?
                .into_iter()
                .map(|row| row.from_db())
                .collect::<Vec<_>>();
                decode_observation(parent, facts).map(Some)
            }
            None => Ok(None),
        }
    }};
}

macro_rules! replace_state {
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
                fx_rate_source_state::dsl::revision.eq(next.revision),
                fx_rate_source_state::dsl::last_attempt_at.eq(next.last_attempt_at),
                fx_rate_source_state::dsl::last_success_at.eq(next.last_success_at),
                fx_rate_source_state::dsl::last_error_code.eq(next.last_error_code.clone()),
                fx_rate_source_state::dsl::updated_at.eq(next.updated_at),
            )),
            $conn,
        )
        .await
        .map_err(|source| db_error("compare-and-swap FX source state", source))?;
        if affected != 1 {
            return Err(FxRateRepositoryError::SourceRevisionConflict {
                expected: current.revision,
                actual: current.revision.saturating_add(1),
            });
        }
    }};
}

enum FxAppendAudit {
    Automatic,
    Manual(MutationAudit),
}

impl FxRateRepository {
    /// Resolve the same visible pair as `resolve`, on the terminal's connection.
    /// Missing evidence is distinct from any database or integrity failure.
    pub(crate) async fn resolve_usd_ratio_in_transaction<C>(
        conn: &mut C,
        source_currency: CurrencyCode,
        pricing_at: i64,
    ) -> Result<Option<(i64, FxRatio)>, FxRateRepositoryError>
    where
        C: diesel_async::AsyncConnection + Send,
        C::Backend: 'static
            + diesel::backend::DieselReserveSpecialization
            + diesel::sql_types::HasSqlType<diesel::sql_types::BigInt>
            + diesel::sql_types::HasSqlType<diesel::sql_types::Text>,
        i64: diesel::serialize::ToSql<diesel::sql_types::BigInt, C::Backend>
            + diesel::deserialize::FromSql<diesel::sql_types::BigInt, C::Backend>,
        str: diesel::serialize::ToSql<diesel::sql_types::Text, C::Backend>,
        String: diesel::deserialize::FromSql<diesel::sql_types::Text, C::Backend>,
    {
        use crate::terminal_v19::statement::Statement;
        use diesel::sql_types::{BigInt, Nullable, Text};
        #[derive(QueryableByName)]
        struct Row {
            #[diesel(sql_type = BigInt)]
            id: i64,
            #[diesel(sql_type = BigInt)]
            rate_numerator: i64,
            #[diesel(sql_type = BigInt)]
            rate_denominator: i64,
            #[diesel(sql_type = Nullable<Text>)]
            provider_date: Option<String>,
            #[diesel(sql_type = Nullable<Text>)]
            provider: Option<String>,
            #[diesel(sql_type = Text)]
            derivation: String,
        }
        if pricing_at < 0 {
            return Err(FxRateRepositoryError::InvalidObservation(
                "FX lookup currency or pricing time is invalid",
            ));
        }
        // Rate Cards accept the full currency registry; FX facts cover five
        // currencies. A permitted cost-only call outside that subset has no
        // applicable USD evidence, rather than an invalid terminal graph.
        if !SUPPORTED_FX_CURRENCIES.contains(&source_currency.as_str()) {
            return Ok(None);
        }
        let row = diesel_async::RunQueryDsl::get_result::<Row>(Statement::new(
            "SELECT f.id,f.rate_numerator,f.rate_denominator,o.provider_date,o.provider,f.derivation FROM fx_rate_fact f JOIN fx_rate_observation o ON o.id=f.observation_id WHERE f.base_currency=$1 AND f.quote_currency='USD' AND f.effective_at<=$2 AND o.observed_at<=$2 ORDER BY f.effective_at DESC,f.id DESC LIMIT 1"
        ).bind::<Text,_>(source_currency.as_str()).bind::<BigInt,_>(pricing_at), &mut *conn)
            .await.optional().map_err(|source| db_error("resolve visible FX fact", source))?;
        let Some(row) = row else {
            return Ok(None);
        };
        parse_optional_date(row.provider_date.as_deref())?;
        serde_json::from_value::<FxRateDerivation>(serde_json::Value::String(row.derivation))
            .map_err(|_| integrity("FX derivation is invalid"))?;
        if let Some(provider) = row.provider {
            serde_json::from_value::<FxRateProvider>(serde_json::Value::String(provider))
                .map_err(|_| integrity("FX provider is invalid"))?;
        }
        Ok(Some((
            row.id,
            normalized_ratio_values(row.rate_numerator, row.rate_denominator)?,
        )))
    }

    pub async fn append_automatic(
        database: &DatabaseRuntime,
        input: FxAutomaticObservationInput,
    ) -> Result<AppendFxObservationResult, FxRateRepositoryError> {
        Self::append(
            database,
            PreparedObservation::automatic(input),
            DatabaseWorkload::Background,
            FxAppendAudit::Automatic,
        )
        .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn append_manual(
        database: &DatabaseRuntime,
        input: FxManualObservationInput,
    ) -> Result<AppendFxObservationResult, FxRateRepositoryError> {
        Self::append(
            database,
            PreparedObservation::manual(input),
            DatabaseWorkload::Foreground,
            FxAppendAudit::Manual(MutationAudit::HistoricalFixture),
        )
        .await
    }

    pub async fn append_manual_audited(
        database: &DatabaseRuntime,
        input: FxManualObservationInput,
        audit: DatabaseMutationAudit,
    ) -> Result<AppendFxObservationResult, FxRateRepositoryError> {
        Self::append(
            database,
            PreparedObservation::manual(input),
            DatabaseWorkload::Foreground,
            FxAppendAudit::Manual(MutationAudit::Required(audit)),
        )
        .await
    }

    async fn append(
        database: &DatabaseRuntime,
        prepared: PreparedObservation,
        workload: DatabaseWorkload,
        audit: FxAppendAudit,
    ) -> Result<AppendFxObservationResult, FxRateRepositoryError> {
        let observation_id = database.id_generator().generate_id();
        let fact_ids = prepared
            .candidate
            .facts()
            .iter()
            .map(|_| database.id_generator().generate_id())
            .collect::<Vec<_>>();
        let backend = database.backend();
        database
            .run_domain_error(workload, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_source!(conn, backend);
                            let existing_id = diesel_async::RunQueryDsl::first::<i64>(
                                fx_rate_observation::table
                                    .filter(
                                        fx_rate_observation::dsl::idempotency_sha256
                                            .eq(prepared.candidate.business_sha256().as_slice()),
                                    )
                                    .select(fx_rate_observation::dsl::id),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("find FX idempotency key", source))?;
                            if let Some(existing_id) = existing_id {
                                let observation = load_aggregate!(&mut *conn, existing_id)?
                                    .ok_or_else(|| integrity("FX idempotency row disappeared"))?;
                                if !prepared.equivalent_to(&observation) {
                                    return Err(FxRateRepositoryError::ContentConflict);
                                }
                                let current = load_state!(&mut *conn)?;
                                let source_state =
                                    if prepared.candidate.kind() == FxObservationKind::Automatic {
                                        let next = state_after_success(&current, &prepared)?;
                                        replace_state!(&mut *conn, &current, &next);
                                        next
                                    } else {
                                        current
                                    };
                                return Ok(AppendFxObservationResult {
                                    observation,
                                    source_state: decode_state(source_state)?,
                                    created: false,
                                });
                            }

                            let (parent, facts) =
                                encode_observation(observation_id, &fact_ids, &prepared)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(fx_rate_observation::table)
                                    .values(FxRateObservationRowDb::to_db(&parent)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert FX observation", source))?;
                            for fact in &facts {
                                diesel_async::RunQueryDsl::execute(
                                    diesel::insert_into(fx_rate_fact::table)
                                        .values(FxRateFactRowDb::to_db(fact)),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("insert FX fact", source))?;
                            }

                            if let FxAppendAudit::Manual(audit) = &audit {
                                let fact = prepared
                                    .candidate
                                    .facts()
                                    .first()
                                    .ok_or_else(|| integrity("manual FX fact missing"))?;
                                audit
                                    .require(
                                        OperationKind::FxManualRecord,
                                        OperationTarget::Fx {},
                                        None,
                                    )
                                    .map_err(FxRateRepositoryError::Persistence)?;
                                audit
                                    .require_summary(&AuditSummary::Fx {
                                        base_currency: Some(fact.pair().base().clone()),
                                        quote_currency: Some(fact.pair().quote().clone()),
                                        rate_numerator: Some(fact.ratio().numerator()),
                                        rate_denominator: Some(fact.ratio().denominator()),
                                        automatic_enabled: None,
                                    })
                                    .map_err(FxRateRepositoryError::Persistence)?;
                                append_mutation_audit!(conn, audit);
                            }
                            let observation = decode_observation(parent, facts)?;
                            let current = load_state!(&mut *conn)?;
                            let next = state_after_success(&current, &prepared)?;
                            replace_state!(&mut *conn, &current, &next);
                            Ok(AppendFxObservationResult {
                                observation,
                                source_state: decode_state(next)?,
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
                        decode_state(load_state!(&mut **conn)?)
                    })
                })
            })
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn configure_automatic_source(
        database: &DatabaseRuntime,
        expected_revision: i64,
        enabled: bool,
        updated_at: i64,
    ) -> Result<PersistedFxRateSourceState, FxRateRepositoryError> {
        Self::configure_automatic_source_with_audit(
            database,
            expected_revision,
            enabled,
            updated_at,
            MutationAudit::HistoricalFixture,
        )
        .await
    }

    pub async fn configure_automatic_source_audited(
        database: &DatabaseRuntime,
        expected_revision: i64,
        enabled: bool,
        updated_at: i64,
        audit: DatabaseMutationAudit,
    ) -> Result<PersistedFxRateSourceState, FxRateRepositoryError> {
        Self::configure_automatic_source_with_audit(
            database,
            expected_revision,
            enabled,
            updated_at,
            MutationAudit::Required(audit),
        )
        .await
    }

    async fn configure_automatic_source_with_audit(
        database: &DatabaseRuntime,
        expected_revision: i64,
        enabled: bool,
        updated_at: i64,
        audit: MutationAudit,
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
                            lock_source!(conn, backend);
                            let current = load_state!(&mut *conn)?;
                            if current.revision != expected_revision {
                                return Err(FxRateRepositoryError::SourceRevisionConflict {
                                    expected: expected_revision,
                                    actual: current.revision,
                                });
                            }
                            if current.automatic_enabled == enabled {
                                return decode_state(current);
                            }
                            let next = FxRateSourceStateRow {
                                id: 1,
                                automatic_enabled: enabled,
                                revision: next_revision(current.revision)?,
                                last_attempt_at: current.last_attempt_at,
                                last_success_at: current.last_success_at,
                                last_error_code: current.last_error_code.clone(),
                                updated_at: updated_at.max(current.updated_at),
                            };
                            replace_state!(&mut *conn, &current, &next);
                            audit
                                .require(
                                    OperationKind::FxSourceConfigure,
                                    OperationTarget::Fx {},
                                    Some(next.revision),
                                )
                                .map_err(FxRateRepositoryError::Persistence)?;
                            audit
                                .require_summary(&AuditSummary::Fx {
                                    base_currency: None,
                                    quote_currency: None,
                                    rate_numerator: None,
                                    rate_denominator: None,
                                    automatic_enabled: Some(enabled),
                                })
                                .map_err(FxRateRepositoryError::Persistence)?;
                            append_mutation_audit!(conn, audit);
                            decode_state(next)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn record_automatic_failure(
        database: &DatabaseRuntime,
        attempted_at: i64,
        error_code: &'static str,
    ) -> Result<PersistedFxRateSourceState, FxRateRepositoryError> {
        if attempted_at < 0 || !(1..=64).contains(&error_code.len()) {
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
                            lock_source!(conn, backend);
                            let current = load_state!(&mut *conn)?;
                            if !current.automatic_enabled {
                                return Err(FxRateRepositoryError::AutomaticSourceDisabled);
                            }
                            if current
                                .last_attempt_at
                                .is_some_and(|last| last > attempted_at)
                                || (current.last_attempt_at == Some(attempted_at)
                                    && current.last_error_code.as_deref() == Some(error_code))
                            {
                                return decode_state(current);
                            }
                            let next = FxRateSourceStateRow {
                                id: 1,
                                automatic_enabled: true,
                                revision: next_revision(current.revision)?,
                                last_attempt_at: Some(attempted_at),
                                last_success_at: current.last_success_at,
                                last_error_code: Some(error_code.to_string()),
                                updated_at: attempted_at.max(current.updated_at),
                            };
                            replace_state!(&mut *conn, &current, &next);
                            decode_state(next)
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
                        load_aggregate!(&mut **conn, observation_id)
                    })
                })
            })
            .await
    }

    pub async fn load_fact(
        database: &DatabaseRuntime,
        fact_id: i64,
    ) -> Result<Option<FxRateFactListItem>, FxRateRepositoryError> {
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
            .iter()
            .find(|fact| fact.id == fact_id)
            .cloned()
            .map(|fact| FxRateFactListItem { fact, observation })
            .map(Some)
            .ok_or_else(|| integrity("located FX fact disappeared from its observation"))
    }

    pub async fn list_facts(
        database: &DatabaseRuntime,
        cursor: Option<FxRateFactCursor>,
        limit: i64,
    ) -> Result<FxRateFactListPage, FxRateRepositoryError> {
        if !(1..=MAX_FX_FACT_LIST_LIMIT).contains(&limit)
            || cursor.is_some_and(|cursor| cursor.observed_at < 0 || cursor.id <= 0)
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
                            let persisted = diesel_async::RunQueryDsl::first::<i64>(
                                fx_rate_fact::table
                                    .inner_join(fx_rate_observation::table)
                                    .filter(fx_rate_fact::dsl::id.eq(cursor.id))
                                    .select(fx_rate_observation::dsl::observed_at),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("validate FX fact cursor", source))?;
                            if persisted != Some(cursor.observed_at) {
                                return Err(FxRateRepositoryError::CursorNotFound);
                            }
                        }

                        let mut query = fx_rate_fact::table
                            .inner_join(fx_rate_observation::table)
                            .into_boxed();
                        if let Some(cursor) = cursor {
                            query = query.filter(
                                fx_rate_observation::dsl::observed_at
                                    .lt(cursor.observed_at)
                                    .or(fx_rate_observation::dsl::observed_at
                                        .eq(cursor.observed_at)
                                        .and(fx_rate_fact::dsl::id.lt(cursor.id))),
                            );
                        }
                        let selected = diesel_async::RunQueryDsl::load::<(
                            FxRateFactRowDb,
                            FxRateObservationRowDb,
                        )>(
                            query
                                .order((
                                    fx_rate_observation::dsl::observed_at.desc(),
                                    fx_rate_fact::dsl::id.desc(),
                                ))
                                .limit(limit + 1)
                                .select((
                                    FxRateFactRowDb::as_select(),
                                    FxRateObservationRowDb::as_select(),
                                )),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("list FX facts", source))?
                        .into_iter()
                        .map(|(fact, observation)| (fact.from_db(), observation.from_db()))
                        .collect::<Vec<_>>();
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
                            .map(|(_, observation)| observation.id)
                            .collect::<BTreeSet<_>>();
                        let all_facts = diesel_async::RunQueryDsl::load::<FxRateFactRowDb>(
                            fx_rate_fact::table
                                .filter(
                                    fx_rate_fact::dsl::observation_id
                                        .eq_any(observation_ids.iter().copied()),
                                )
                                .order((
                                    fx_rate_fact::dsl::observation_id.asc(),
                                    fx_rate_fact::dsl::ordinal.asc(),
                                ))
                                .select(FxRateFactRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map_err(|source| db_error("load listed FX graphs", source))?
                        .into_iter()
                        .map(|row| row.from_db())
                        .fold(
                            BTreeMap::<i64, Vec<FxRateFactRow>>::new(),
                            |mut groups, row| {
                                groups.entry(row.observation_id).or_default().push(row);
                                groups
                            },
                        );
                        let mut observations = BTreeMap::new();
                        for (_, parent) in &selected {
                            if observations.contains_key(&parent.id) {
                                continue;
                            }
                            observations.insert(
                                parent.id,
                                decode_observation(
                                    parent.clone(),
                                    all_facts.get(&parent.id).cloned().unwrap_or_default(),
                                )?,
                            );
                        }
                        let mut items = Vec::with_capacity(selected.len());
                        for (selected_fact, parent) in selected {
                            let observation = observations
                                .get(&parent.id)
                                .cloned()
                                .ok_or_else(|| integrity("listed FX observation disappeared"))?;
                            let fact = observation
                                .facts
                                .iter()
                                .find(|fact| fact.id == selected_fact.id)
                                .cloned()
                                .ok_or_else(|| integrity("listed FX fact disappeared"))?;
                            items.push(FxRateFactListItem { fact, observation });
                        }
                        let next_cursor = has_more.then(|| {
                            let last = items.last().expect("non-empty page has a final item");
                            FxRateFactCursor {
                                observed_at: last.observation.candidate.observed_at_ms(),
                                id: last.fact.id,
                            }
                        });
                        Ok(FxRateFactListPage { items, next_cursor })
                    })
                })
            })
            .await
    }

    /// Load the bounded valid history for both orientations of one display pair.
    ///
    /// Each orientation is selected independently at one database snapshot. A
    /// caller can therefore prefer a direct USD quote and fall back to the
    /// inverse fact without depending on the global fact list or its cursor.
    pub async fn load_pair_history(
        database: &DatabaseRuntime,
        target_currency: CurrencyCode,
        as_of: i64,
    ) -> Result<FxRatePairHistory, FxRateRepositoryError> {
        if as_of < 0
            || target_currency.as_str() == "USD"
            || !SUPPORTED_FX_CURRENCIES.contains(&target_currency.as_str())
        {
            return Err(FxRateRepositoryError::InvalidObservation(
                "FX current pair or as-of time is invalid",
            ));
        }
        let target = target_currency.to_string();
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    fx_snapshot_transaction!(connection as conn, {
                        let orientations = [
                            (true, "USD".to_string(), target.clone()),
                            (false, target.clone(), "USD".to_string()),
                        ];
                        let mut selected = Vec::new();
                        for (direct, base, quote) in orientations {
                            let rows = diesel_async::RunQueryDsl::load::<(
                                FxRateFactRowDb,
                                FxRateObservationRowDb,
                            )>(
                                fx_rate_fact::table
                                    .inner_join(fx_rate_observation::table)
                                    .filter(fx_rate_fact::dsl::base_currency.eq(base))
                                    .filter(fx_rate_fact::dsl::quote_currency.eq(quote))
                                    .filter(fx_rate_fact::dsl::effective_at.le(as_of))
                                    .filter(fx_rate_observation::dsl::observed_at.le(as_of))
                                    .order((
                                        fx_rate_fact::dsl::effective_at.desc(),
                                        fx_rate_observation::dsl::observed_at.desc(),
                                        fx_rate_fact::dsl::id.desc(),
                                    ))
                                    .limit(FX_CURRENT_HISTORY_LIMIT)
                                    .select((
                                        FxRateFactRowDb::as_select(),
                                        FxRateObservationRowDb::as_select(),
                                    )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("load visible FX pair history", source))?;
                            selected.extend(rows.into_iter().map(|(fact, observation)| {
                                (direct, fact.from_db(), observation.from_db())
                            }));
                        }

                        if selected.is_empty() {
                            return Ok(FxRatePairHistory {
                                direct: Vec::new(),
                                inverse: Vec::new(),
                            });
                        }
                        let observation_ids = selected
                            .iter()
                            .map(|(_, _, observation)| observation.id)
                            .collect::<BTreeSet<_>>();
                        let all_facts = diesel_async::RunQueryDsl::load::<FxRateFactRowDb>(
                            fx_rate_fact::table
                                .filter(
                                    fx_rate_fact::dsl::observation_id
                                        .eq_any(observation_ids.iter().copied()),
                                )
                                .order((
                                    fx_rate_fact::dsl::observation_id.asc(),
                                    fx_rate_fact::dsl::ordinal.asc(),
                                ))
                                .select(FxRateFactRowDb::as_select()),
                            &mut *conn,
                        )
                        .await
                        .map_err(|source| db_error("load visible FX pair graphs", source))?
                        .into_iter()
                        .map(|row| row.from_db())
                        .fold(
                            BTreeMap::<i64, Vec<FxRateFactRow>>::new(),
                            |mut groups, row| {
                                groups.entry(row.observation_id).or_default().push(row);
                                groups
                            },
                        );
                        let mut direct = Vec::new();
                        let mut inverse = Vec::new();
                        for (is_direct, fact, observation) in selected {
                            let observation_id = observation.id;
                            let observation = decode_observation(
                                observation,
                                all_facts.get(&observation_id).cloned().unwrap_or_default(),
                            )?;
                            let fact = observation
                                .facts
                                .iter()
                                .find(|candidate| candidate.id == fact.id)
                                .cloned()
                                .ok_or_else(|| integrity("visible FX pair fact disappeared"))?;
                            let item = FxRateFactListItem { fact, observation };
                            if is_direct {
                                direct.push(item);
                            } else {
                                inverse.push(item);
                            }
                        }
                        Ok(FxRatePairHistory { direct, inverse })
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
        if pricing_at < 0
            || !SUPPORTED_FX_CURRENCIES.contains(&source_currency.as_str())
            || !["CNY", "USD"].contains(&account_currency.as_str())
        {
            return Err(FxRateRepositoryError::InvalidObservation(
                "FX lookup currency or pricing time is invalid",
            ));
        }
        let same_currency = source_currency == account_currency;
        let pair = (!same_currency).then(|| {
            (
                source_currency.as_str().to_string(),
                account_currency.as_str().to_string(),
            )
        });
        let selected = load_visible_fact(database, pair, pricing_at).await?;
        let Some((fact, observation)) = selected else {
            return Err(if same_currency {
                FxRateRepositoryError::GlobalRateMissing { pricing_at }
            } else {
                FxRateRepositoryError::PairMissing {
                    base_currency: source_currency.to_string(),
                    quote_currency: account_currency.to_string(),
                    pricing_at,
                }
            });
        };
        let ratio = if same_currency {
            FxRatio::same_currency()
        } else {
            normalized_ratio(&fact)?
        };
        Ok(FxRateSnapshot {
            source_currency,
            account_currency,
            ratio,
            fact_id: fact.id,
            observation_id: observation.id,
            derivation: (!same_currency).then_some(fact.derivation),
            readiness_anchor_only: same_currency,
            provider: observation.provider,
            provider_date: parse_optional_date(observation.provider_date.as_deref())?,
            published_at: observation.published_at,
            observed_at: observation.observed_at,
            effective_at: fact.effective_at,
        })
    }
}

async fn load_visible_fact(
    database: &DatabaseRuntime,
    pair: Option<(String, String)>,
    pricing_at: i64,
) -> Result<Option<(FxRateFactRow, FxRateObservationRow)>, FxRateRepositoryError> {
    database
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let mut query = fx_rate_fact::table
                        .inner_join(fx_rate_observation::table)
                        .filter(fx_rate_fact::dsl::effective_at.le(pricing_at))
                        .filter(fx_rate_observation::dsl::observed_at.le(pricing_at))
                        .into_boxed();
                    if let Some((base, quote)) = pair {
                        query = query
                            .filter(fx_rate_fact::dsl::base_currency.eq(base))
                            .filter(fx_rate_fact::dsl::quote_currency.eq(quote));
                    }
                    diesel_async::RunQueryDsl::first::<(FxRateFactRowDb, FxRateObservationRowDb)>(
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
                    .map(|selected| {
                        selected.map(|(fact, observation)| (fact.from_db(), observation.from_db()))
                    })
                    .map_err(|source| db_error("resolve visible FX fact", source))
                })
            })
        })
        .await
}

#[derive(Clone)]
struct PreparedObservation {
    candidate: FxObservationCandidate,
    published_at: Option<i64>,
    raw_sha256: Option<[u8; 32]>,
    manual_reason: Option<String>,
    effective_at: i64,
}

impl PreparedObservation {
    fn automatic(input: FxAutomaticObservationInput) -> Self {
        Self {
            candidate: input.candidate,
            published_at: Some(input.published_at),
            raw_sha256: Some(input.raw_sha256),
            manual_reason: None,
            effective_at: input.effective_at,
        }
    }

    fn manual(input: FxManualObservationInput) -> Self {
        let effective_at = input.candidate.observed_at_ms();
        Self {
            candidate: input.candidate,
            published_at: None,
            raw_sha256: None,
            manual_reason: Some(input.reason),
            effective_at,
        }
    }

    fn equivalent_to(&self, persisted: &PersistedFxRateObservation) -> bool {
        self.candidate.kind() == persisted.candidate.kind()
            && self.candidate.provider() == persisted.candidate.provider()
            && self.candidate.provider_date() == persisted.candidate.provider_date()
            && self.candidate.business_sha256() == persisted.candidate.business_sha256()
            && self.candidate.facts() == persisted.candidate.facts()
            && self.manual_reason == persisted.manual_reason
    }
}

fn encode_observation(
    observation_id: i64,
    fact_ids: &[i64],
    prepared: &PreparedObservation,
) -> Result<(FxRateObservationRow, Vec<FxRateFactRow>), FxRateRepositoryError> {
    if fact_ids.len() != prepared.candidate.facts().len() {
        return Err(integrity("FX Fact ID allocation does not match the graph"));
    }
    let parent = FxRateObservationRow {
        id: observation_id,
        kind: prepared.candidate.kind(),
        provider: prepared.candidate.provider(),
        provider_date: prepared
            .candidate
            .provider_date()
            .map(|date| date.to_string()),
        published_at: prepared.published_at,
        observed_at: prepared.candidate.observed_at_ms(),
        server_local_date: prepared.candidate.server_local_date().to_string(),
        idempotency_sha256: prepared.candidate.business_sha256().to_vec(),
        raw_sha256: prepared.raw_sha256.map(|hash| hash.to_vec()),
        manual_reason: prepared.manual_reason.clone(),
    };
    let facts = prepared
        .candidate
        .facts()
        .iter()
        .enumerate()
        .map(|(ordinal, fact)| {
            let parents = fact
                .parent_ordinals()
                .iter()
                .map(|parent| {
                    fact_ids
                        .get(usize::from(*parent))
                        .copied()
                        .ok_or_else(|| integrity("FX parent ordinal is outside the graph"))
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(FxRateFactRow {
                id: fact_ids[ordinal],
                observation_id,
                ordinal: i16::try_from(ordinal).map_err(|_| integrity("FX ordinal exceeds i16"))?,
                base_currency: fact.pair().base().to_string(),
                quote_currency: fact.pair().quote().to_string(),
                rate_numerator: fact.ratio().numerator(),
                rate_denominator: fact.ratio().denominator(),
                derivation: fact.derivation(),
                parent_fact_id_a: parents.first().copied(),
                parent_fact_id_b: parents.get(1).copied(),
                effective_at: prepared.effective_at,
            })
        })
        .collect::<Result<Vec<_>, FxRateRepositoryError>>()?;
    Ok((parent, facts))
}

pub(crate) fn decode_observation(
    parent: FxRateObservationRow,
    mut rows: Vec<FxRateFactRow>,
) -> Result<PersistedFxRateObservation, FxRateRepositoryError> {
    rows.sort_by_key(|row| row.ordinal);
    let expected_count = match parent.kind {
        FxObservationKind::Automatic => 10,
        FxObservationKind::Manual => 2,
    };
    if rows.len() != expected_count
        || parent.idempotency_sha256.len() != 32
        || rows
            .iter()
            .enumerate()
            .any(|(ordinal, row)| row.observation_id != parent.id || row.ordinal != ordinal as i16)
    {
        return Err(integrity(
            "FX observation graph cardinality or ordinals are invalid",
        ));
    }
    let mut id_to_ordinal = BTreeMap::new();
    let mut candidates = Vec::with_capacity(rows.len());
    let mut persisted = Vec::with_capacity(rows.len());
    for (ordinal, row) in rows.into_iter().enumerate() {
        let pair = FxRatePair::try_new(
            CurrencyCode::parse(&row.base_currency)
                .map_err(|_| integrity("FX base currency is invalid"))?,
            CurrencyCode::parse(&row.quote_currency)
                .map_err(|_| integrity("FX quote currency is invalid"))?,
        )
        .map_err(|_| integrity("FX pair is outside the closed graph"))?;
        let ratio = normalized_ratio(&row)?;
        let parent_fact_ids = [row.parent_fact_id_a, row.parent_fact_id_b]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let parent_ordinals = parent_fact_ids
            .iter()
            .map(|parent_id| {
                id_to_ordinal
                    .get(parent_id)
                    .copied()
                    .ok_or_else(|| integrity("FX parent is not an earlier Fact in the graph"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let candidate = FxFactCandidate::try_new(pair, ratio, row.derivation, parent_ordinals)
            .map_err(|_| integrity("FX derivation parent shape is invalid"))?;
        id_to_ordinal.insert(row.id, ordinal as u16);
        candidates.push(candidate.clone());
        persisted.push(PersistedFxRateFact {
            id: row.id,
            observation_id: row.observation_id,
            ordinal: ordinal as u16,
            candidate,
            parent_fact_ids,
            effective_at: row.effective_at,
        });
    }

    let digest: [u8; 32] = parent
        .idempotency_sha256
        .as_slice()
        .try_into()
        .map_err(|_| integrity("FX idempotency digest length is invalid"))?;
    let local_date = parse_date(&parent.server_local_date)?;
    let candidate = match parent.kind {
        FxObservationKind::Automatic => {
            let provider = parent
                .provider
                .ok_or_else(|| integrity("automatic FX provider is missing"))?;
            let provider_date = parse_date(
                parent
                    .provider_date
                    .as_deref()
                    .ok_or_else(|| integrity("automatic FX provider date is missing"))?,
            )?;
            let candidate = FxObservationCandidate::automatic(
                provider,
                provider_date,
                local_date,
                parent.observed_at,
                candidates,
            )
            .map_err(|_| integrity("automatic FX graph is noncanonical"))?;
            if candidate.business_sha256() != &digest {
                return Err(integrity("automatic FX business digest is invalid"));
            }
            candidate
        }
        FxObservationKind::Manual => FxObservationCandidate::manual_with_facts(
            local_date,
            parent.observed_at,
            candidates,
            digest,
        )
        .map_err(|_| integrity("manual FX graph is noncanonical"))?,
    };
    let raw_sha256 = parent
        .raw_sha256
        .map(|raw| {
            raw.as_slice()
                .try_into()
                .map_err(|_| integrity("FX raw digest length is invalid"))
        })
        .transpose()?;
    Ok(PersistedFxRateObservation {
        id: parent.id,
        candidate,
        published_at: parent.published_at,
        raw_sha256,
        manual_reason: parent.manual_reason,
        facts: persisted,
    })
}

fn normalized_ratio(row: &FxRateFactRow) -> Result<FxRatio, FxRateRepositoryError> {
    normalized_ratio_values(row.rate_numerator, row.rate_denominator)
}

fn normalized_ratio_values(
    numerator: i64,
    denominator: i64,
) -> Result<FxRatio, FxRateRepositoryError> {
    let ratio =
        FxRatio::try_new(numerator, denominator).map_err(|_| integrity("FX ratio is invalid"))?;
    if ratio.numerator() != numerator || ratio.denominator() != denominator {
        return Err(integrity("FX ratio is not gcd-normalized"));
    }
    Ok(ratio)
}

fn parse_date(value: &str) -> Result<NaiveDate, FxRateRepositoryError> {
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| integrity("FX date is invalid"))?;
    if date.to_string() != value {
        return Err(integrity("FX date is not canonical"));
    }
    Ok(date)
}

fn parse_optional_date(value: Option<&str>) -> Result<Option<NaiveDate>, FxRateRepositoryError> {
    value.map(parse_date).transpose()
}

pub(crate) fn decode_state(
    row: FxRateSourceStateRow,
) -> Result<PersistedFxRateSourceState, FxRateRepositoryError> {
    if row.id != 1
        || row.revision < 0
        || row.updated_at < 0
        || row
            .last_attempt_at
            .is_some_and(|value| value < 0 || value > row.updated_at)
        || row
            .last_success_at
            .is_some_and(|value| value < 0 || value > row.updated_at)
        || row
            .last_error_code
            .as_ref()
            .is_some_and(|value| !(1..=64).contains(&value.len()))
    {
        return Err(integrity("FX source state is invalid"));
    }
    Ok(PersistedFxRateSourceState {
        automatic_enabled: row.automatic_enabled,
        revision: row.revision,
        last_attempt_at: row.last_attempt_at,
        last_success_at: row.last_success_at,
        last_error_code: row.last_error_code,
        updated_at: row.updated_at,
    })
}

fn state_after_success(
    current: &FxRateSourceStateRow,
    prepared: &PreparedObservation,
) -> Result<FxRateSourceStateRow, FxRateRepositoryError> {
    let observed_at = prepared.candidate.observed_at_ms();
    match prepared.candidate.kind() {
        FxObservationKind::Automatic => {
            if !current.automatic_enabled {
                return Err(FxRateRepositoryError::AutomaticSourceDisabled);
            }
            Ok(FxRateSourceStateRow {
                id: 1,
                automatic_enabled: true,
                revision: next_revision(current.revision)?,
                last_attempt_at: Some(current.last_attempt_at.unwrap_or(0).max(observed_at)),
                last_success_at: Some(current.last_success_at.unwrap_or(0).max(observed_at)),
                last_error_code: None,
                updated_at: current.updated_at.max(observed_at),
            })
        }
        FxObservationKind::Manual => Ok(FxRateSourceStateRow {
            id: 1,
            automatic_enabled: false,
            revision: next_revision(current.revision)?,
            last_attempt_at: current.last_attempt_at,
            last_success_at: current.last_success_at,
            last_error_code: current.last_error_code.clone(),
            updated_at: current.updated_at.max(observed_at),
        }),
    }
}

fn next_revision(revision: i64) -> Result<i64, FxRateRepositoryError> {
    revision
        .checked_add(1)
        .ok_or(FxRateRepositoryError::InvalidObservation(
            "FX source revision overflowed",
        ))
}
