use std::collections::{BTreeMap, BTreeSet};

use diesel::prelude::*;

use super::{
    mapping::{
        PreparedObservation, decode_observation, decode_source_state, encode_observation,
        ensure_automatic_source_accepts, next_source_revision, snapshot_from_observation,
        source_state_after_success,
    },
    *,
};
use crate::{
    fx::{_postgres_model, _sqlite_model, FxRateFactRow, FxRateSourceStateRow},
    runtime::{
        DatabaseBackendKind, DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute,
    },
};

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
                fx_rate_source_state::dsl::active_provider
                    .eq(DbFxRateProvider::from(next.active_provider)),
                fx_rate_source_state::dsl::pending_provider
                    .eq(DbNullableFxRateProvider::from(next.pending_provider)),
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
