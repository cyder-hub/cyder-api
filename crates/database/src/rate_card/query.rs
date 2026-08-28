use std::{collections::BTreeMap, str::FromStr};

use diesel::prelude::*;

use super::*;
use crate::{
    DbResult,
    error::PersistenceError,
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
};

macro_rules! rate_card_snapshot_transaction {
    ($connection:ident as $conn:ident, $block:block) => {{
        match $connection {
            RuntimeConnection::Postgres($conn) => {
                #[allow(unused_imports)]
                use super::_postgres_model::*;
                #[allow(unused_imports)]
                use crate::_postgres_schema::*;
                (&mut **$conn)
                    .build_transaction()
                    .repeatable_read()
                    .read_only()
                    .run(async move |$conn| $block)
                    .await
            }
            RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use super::_sqlite_model::*;
                #[allow(unused_imports)]
                use crate::_sqlite_schema::*;
                use diesel_async::AsyncConnection;
                (&mut **$conn).transaction(async move |$conn| $block).await
            }
        }
    }};
}

fn version_feature_filter_sql(features: &[RateCardVersionFeature], now: i64) -> Option<String> {
    let now = now.max(0);
    let mut features = features.to_vec();
    features.sort_unstable();
    features.dedup();
    let clauses = features
        .into_iter()
        .map(|feature| match feature {
            RateCardVersionFeature::HasDraft => format!(
                "EXISTS (SELECT 1 FROM rate_card_version AS feature_version \
                 WHERE feature_version.rate_card_id = rate_card.id \
                 AND feature_version.state = 'DRAFT')"
            ),
            RateCardVersionFeature::HasCurrent => format!(
                "EXISTS (SELECT 1 FROM rate_card_version AS feature_version \
                 WHERE feature_version.rate_card_id = rate_card.id \
                 AND feature_version.state = 'PUBLISHED' \
                 AND feature_version.effective_from <= {now})"
            ),
            RateCardVersionFeature::HasFuture => format!(
                "EXISTS (SELECT 1 FROM rate_card_version AS feature_version \
                 WHERE feature_version.rate_card_id = rate_card.id \
                 AND feature_version.state = 'PUBLISHED' \
                 AND feature_version.effective_from > {now})"
            ),
            RateCardVersionFeature::HasHistory => format!(
                "(SELECT COUNT(*) FROM rate_card_version AS feature_version \
                 WHERE feature_version.rate_card_id = rate_card.id \
                 AND feature_version.state = 'PUBLISHED' \
                 AND feature_version.effective_from <= {now}) >= 2"
            ),
            RateCardVersionFeature::NoPublished => format!(
                "NOT EXISTS (SELECT 1 FROM rate_card_version AS feature_version \
                 WHERE feature_version.rate_card_id = rate_card.id \
                 AND feature_version.state = 'PUBLISHED')"
            ),
        })
        .collect::<Vec<_>>();
    (!clauses.is_empty()).then(|| format!("({})", clauses.join(" OR ")))
}

fn binding_filter_sql(
    binding_state: Option<RateCardBindingState>,
    model_id: Option<i64>,
) -> Option<String> {
    if let Some(model_id) = model_id {
        return Some(format!(
            "EXISTS (SELECT 1 FROM model_rate_card_binding AS filter_binding \
             WHERE filter_binding.rate_card_id = rate_card.id \
             AND filter_binding.model_id = {model_id})"
        ));
    }
    binding_state.map(|state| match state {
        RateCardBindingState::Bound => {
            "EXISTS (SELECT 1 FROM model_rate_card_binding AS filter_binding \
             WHERE filter_binding.rate_card_id = rate_card.id)"
                .to_string()
        }
        RateCardBindingState::Unbound => {
            "NOT EXISTS (SELECT 1 FROM model_rate_card_binding AS filter_binding \
             WHERE filter_binding.rate_card_id = rate_card.id)"
                .to_string()
        }
    })
}

pub struct RateCardRepository;

impl RateCardRepository {
    pub async fn load(
        database: &DatabaseRuntime,
        rate_card_id: i64,
    ) -> DbResult<Option<RateCardAggregate>> {
        Ok(Self::load_many(database, &[rate_card_id])
            .await?
            .into_iter()
            .next())
    }

    pub async fn load_many(
        database: &DatabaseRuntime,
        rate_card_ids: &[i64],
    ) -> DbResult<Vec<RateCardAggregate>> {
        if rate_card_ids.is_empty() {
            return Ok(Vec::new());
        }
        let rate_card_ids = rate_card_ids.to_vec();
        let rows = database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    rate_card_snapshot_transaction!(connection as conn, {
                        let cards = diesel_async::RunQueryDsl::load::<RateCardRowDb>(
                            rate_card::table
                                .filter(rate_card::dsl::id.eq_any(&rate_card_ids))
                                .order((
                                    rate_card::dsl::updated_at.desc(),
                                    rate_card::dsl::id.desc(),
                                ))
                                .select(RateCardRowDb::as_select()),
                            &mut *conn,
                        )
                        .await?;
                        let versions = diesel_async::RunQueryDsl::load::<RateCardVersionRowDb>(
                            rate_card_version::table
                                .filter(rate_card_version::dsl::rate_card_id.eq_any(&rate_card_ids))
                                .order((
                                    rate_card_version::dsl::rate_card_id.asc(),
                                    rate_card_version::dsl::version_number.asc(),
                                    rate_card_version::dsl::id.asc(),
                                ))
                                .select(RateCardVersionRowDb::as_select()),
                            &mut *conn,
                        )
                        .await?;
                        let version_ids = versions.iter().map(|row| row.id()).collect::<Vec<_>>();
                        let bands = diesel_async::RunQueryDsl::load::<RateCardPriceBandRowDb>(
                            rate_card_price_band::table
                                .filter(rate_card_price_band::dsl::version_id.eq_any(&version_ids))
                                .order((
                                    rate_card_price_band::dsl::version_id.asc(),
                                    rate_card_price_band::dsl::min_total_input_tokens.asc(),
                                    rate_card_price_band::dsl::id.asc(),
                                ))
                                .select(RateCardPriceBandRowDb::as_select()),
                            &mut *conn,
                        )
                        .await?;
                        let band_ids = bands.iter().map(|row| row.id()).collect::<Vec<_>>();
                        let items = diesel_async::RunQueryDsl::load::<RateCardPriceItemRowDb>(
                            rate_card_price_item::table
                                .filter(rate_card_price_item::dsl::price_band_id.eq_any(&band_ids))
                                .order((
                                    rate_card_price_item::dsl::price_band_id.asc(),
                                    rate_card_price_item::dsl::meter.asc(),
                                    rate_card_price_item::dsl::id.asc(),
                                ))
                                .select(RateCardPriceItemRowDb::as_select()),
                            &mut *conn,
                        )
                        .await?;
                        let windows = diesel_async::RunQueryDsl::load::<RateCardTouWindowRowDb>(
                            rate_card_tou_window::table
                                .filter(rate_card_tou_window::dsl::version_id.eq_any(&version_ids))
                                .order((
                                    rate_card_tou_window::dsl::version_id.asc(),
                                    rate_card_tou_window::dsl::weekday.asc(),
                                    rate_card_tou_window::dsl::start_minute.asc(),
                                    rate_card_tou_window::dsl::end_minute.asc(),
                                    rate_card_tou_window::dsl::id.asc(),
                                ))
                                .select(RateCardTouWindowRowDb::as_select()),
                            &mut *conn,
                        )
                        .await?;
                        let bindings =
                            diesel_async::RunQueryDsl::load::<ModelRateCardBindingRowDb>(
                                model_rate_card_binding::table
                                    .filter(
                                        model_rate_card_binding::dsl::rate_card_id
                                            .eq_any(&rate_card_ids),
                                    )
                                    .order((
                                        model_rate_card_binding::dsl::rate_card_id.asc(),
                                        model_rate_card_binding::dsl::model_id.asc(),
                                    ))
                                    .select(ModelRateCardBindingRowDb::as_select()),
                                &mut *conn,
                            )
                            .await?;
                        Ok::<_, diesel::result::Error>((
                            cards.into_iter().map(|row| row.from_db()).collect(),
                            versions.into_iter().map(|row| row.from_db()).collect(),
                            bands.into_iter().map(|row| row.from_db()).collect(),
                            items.into_iter().map(|row| row.from_db()).collect(),
                            windows.into_iter().map(|row| row.from_db()).collect(),
                            bindings.into_iter().map(|row| row.from_db()).collect(),
                        ))
                    })
                    .map_err(|error| {
                        PersistenceError::DatabaseFatal(Some(format!(
                            "failed to eager-load Rate Card aggregates: {error}"
                        )))
                    })
                })
            })
            .await?;
        assemble(rows).map_err(|message| PersistenceError::DatabaseFatal(Some(message)))
    }

    pub async fn list(
        database: &DatabaseRuntime,
        filter: RateCardListFilter,
        now: i64,
    ) -> DbResult<RateCardPage> {
        let state = filter.state.map(encode_card_state).map(str::to_string);
        let currency = filter.currency.map(|currency| currency.to_string());
        let name = filter
            .name
            .map(|name| format!("%{}%", name.trim().to_lowercase()));
        let offset = filter.offset.max(0);
        let limit = filter.limit.clamp(1, 100);
        let model_kind = filter.model_kind;
        let version_feature_sql = version_feature_filter_sql(&filter.version_features, now);
        let binding_filter_sql = binding_filter_sql(filter.binding_state, filter.model_id);
        let (total, ids) = database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let mut count_query = rate_card::table.into_boxed();
                        if let Some(name) = &name {
                            count_query = count_query.filter(rate_card::dsl::name_key.like(name));
                        }
                        if let Some(model_kind) = model_kind {
                            count_query = count_query.filter(
                                rate_card::dsl::model_kind.eq(DbModelKind::from(model_kind)),
                            );
                        }
                        if let Some(currency) = &currency {
                            count_query =
                                count_query.filter(rate_card::dsl::currency_code.eq(currency));
                        }
                        if let Some(state) = &state {
                            count_query = count_query.filter(rate_card::dsl::state.eq(state));
                        }
                        if let Some(version_feature_sql) = &version_feature_sql {
                            count_query =
                                count_query.filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                                    version_feature_sql,
                                ));
                        }
                        if let Some(binding_filter_sql) = &binding_filter_sql {
                            count_query =
                                count_query.filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                                    binding_filter_sql,
                                ));
                        }
                        let total = diesel_async::RunQueryDsl::get_result::<i64>(
                            count_query.count(),
                            &mut **conn,
                        )
                        .await?;

                        let mut page_query = rate_card::table.into_boxed();
                        if let Some(name) = &name {
                            page_query = page_query.filter(rate_card::dsl::name_key.like(name));
                        }
                        if let Some(model_kind) = model_kind {
                            page_query = page_query.filter(
                                rate_card::dsl::model_kind.eq(DbModelKind::from(model_kind)),
                            );
                        }
                        if let Some(currency) = &currency {
                            page_query =
                                page_query.filter(rate_card::dsl::currency_code.eq(currency));
                        }
                        if let Some(state) = &state {
                            page_query = page_query.filter(rate_card::dsl::state.eq(state));
                        }
                        if let Some(version_feature_sql) = &version_feature_sql {
                            page_query =
                                page_query.filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                                    version_feature_sql,
                                ));
                        }
                        if let Some(binding_filter_sql) = &binding_filter_sql {
                            page_query =
                                page_query.filter(diesel::dsl::sql::<diesel::sql_types::Bool>(
                                    binding_filter_sql,
                                ));
                        }
                        let ids = diesel_async::RunQueryDsl::load::<i64>(
                            page_query
                                .order((
                                    rate_card::dsl::updated_at.desc(),
                                    rate_card::dsl::id.desc(),
                                ))
                                .offset(offset)
                                .limit(limit)
                                .select(rate_card::dsl::id),
                            &mut **conn,
                        )
                        .await?;
                        Ok::<_, diesel::result::Error>((total, ids))
                    })
                    .map_err(|error| {
                        PersistenceError::DatabaseFatal(Some(format!(
                            "failed to list Rate Cards: {error}"
                        )))
                    })
                })
            })
            .await?;
        let loaded = Self::load_many(database, &ids).await?;
        let mut by_id = loaded
            .into_iter()
            .map(|aggregate| (aggregate.card.id, aggregate))
            .collect::<BTreeMap<_, _>>();
        let items = ids.into_iter().filter_map(|id| by_id.remove(&id)).collect();
        Ok(RateCardPage { total, items })
    }

    pub async fn load_timeline(
        database: &DatabaseRuntime,
        rate_card_id: i64,
    ) -> DbResult<Vec<PersistedRateCardVersion>> {
        Ok(Self::load(database, rate_card_id)
            .await?
            .map(|aggregate| aggregate.timeline().cloned().collect())
            .unwrap_or_default())
    }

    pub async fn load_by_version_id(
        database: &DatabaseRuntime,
        version_id: i64,
    ) -> DbResult<Option<RateCardAggregate>> {
        let rate_card_id = database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<i64>(
                            rate_card_version::table
                                .filter(rate_card_version::dsl::id.eq(version_id))
                                .select(rate_card_version::dsl::rate_card_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "failed to locate Rate Card version {version_id}: {error}"
                            )))
                        })
                    })
                })
            })
            .await?;
        match rate_card_id {
            Some(rate_card_id) => Self::load(database, rate_card_id).await,
            None => Ok(None),
        }
    }

    pub async fn load_published_snapshot(
        database: &DatabaseRuntime,
        version_id: i64,
    ) -> DbResult<Option<PublishedVersionSnapshot>> {
        let rate_card_id = database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<i64>(
                            rate_card_version::table
                                .filter(rate_card_version::dsl::id.eq(version_id))
                                .select(rate_card_version::dsl::rate_card_id),
                            &mut **conn,
                        )
                        .await
                        .optional()
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "failed to locate Rate Card version {version_id}: {error}"
                            )))
                        })
                    })
                })
            })
            .await?;
        let Some(rate_card_id) = rate_card_id else {
            return Ok(None);
        };
        let aggregate = Self::load(database, rate_card_id).await?.ok_or_else(|| {
            PersistenceError::DatabaseFatal(Some(format!(
                "Rate Card {rate_card_id} disappeared while loading version {version_id}"
            )))
        })?;
        aggregate
            .published_snapshot(version_id)
            .map(Some)
            .map_err(|message| PersistenceError::DatabaseFatal(Some(message)))
    }

    pub async fn load_bindings_for_models(
        database: &DatabaseRuntime,
        model_ids: &[i64],
    ) -> DbResult<BTreeMap<i64, PersistedModelRateCardBinding>> {
        if model_ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let model_ids = model_ids.to_vec();
        let rows = database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::load::<ModelRateCardBindingRowDb>(
                            model_rate_card_binding::table
                                .filter(model_rate_card_binding::dsl::model_id.eq_any(&model_ids))
                                .order(model_rate_card_binding::dsl::model_id.asc())
                                .select(ModelRateCardBindingRowDb::as_select()),
                            &mut **conn,
                        )
                        .await
                        .map(|rows| {
                            rows.into_iter()
                                .map(|row| row.from_db())
                                .collect::<Vec<_>>()
                        })
                        .map_err(|error| {
                            PersistenceError::DatabaseFatal(Some(format!(
                                "failed to load model Rate Card bindings: {error}"
                            )))
                        })
                    })
                })
            })
            .await?;
        rows.into_iter()
            .map(decode_binding)
            .map(|result| result.map(|binding| (binding.model_id, binding)))
            .collect::<Result<_, _>>()
            .map_err(|message| PersistenceError::DatabaseFatal(Some(message)))
    }
}

fn assemble(
    rows: (
        Vec<RateCardRow>,
        Vec<RateCardVersionRow>,
        Vec<RateCardPriceBandRow>,
        Vec<RateCardPriceItemRow>,
        Vec<RateCardTouWindowRow>,
        Vec<ModelRateCardBindingRow>,
    ),
) -> Result<Vec<RateCardAggregate>, String> {
    let (cards, versions, bands, items, windows, bindings) = rows;
    let mut items_by_band = BTreeMap::<i64, Vec<PersistedPriceItem>>::new();
    for row in items {
        let item = decode_item(row.clone())?;
        items_by_band
            .entry(row.price_band_id)
            .or_default()
            .push(item);
    }
    let mut bands_by_version = BTreeMap::<i64, Vec<PersistedPriceBand>>::new();
    for row in bands {
        let band = PersistedPriceBand {
            id: row.id,
            min_total_input_tokens: row.min_total_input_tokens,
            items: items_by_band.remove(&row.id).unwrap_or_default(),
            created_at: row.created_at,
            updated_at: row.updated_at,
        };
        bands_by_version
            .entry(row.version_id)
            .or_default()
            .push(band);
    }
    let mut windows_by_version = BTreeMap::<i64, Vec<PersistedTouWindow>>::new();
    for row in windows {
        windows_by_version
            .entry(row.version_id)
            .or_default()
            .push(PersistedTouWindow {
                id: row.id,
                weekday: row.weekday,
                start_minute: row.start_minute,
                end_minute: row.end_minute,
                multiplier_ppm: row.multiplier_ppm,
                created_at: row.created_at,
                updated_at: row.updated_at,
            });
    }
    let mut versions_by_card = BTreeMap::<i64, Vec<PersistedRateCardVersion>>::new();
    for row in versions {
        let version = PersistedRateCardVersion {
            id: row.id,
            rate_card_id: row.rate_card_id,
            version_number: VersionNumber::new(row.version_number)
                .map_err(|error| format!("invalid version {}: {error}", row.id))?,
            state: decode_version_state(&row.state)?,
            revision: Revision::new(row.revision)
                .map_err(|error| format!("invalid version {} revision: {error}", row.id))?,
            effective_from: row.effective_from,
            bands: bands_by_version.remove(&row.id).unwrap_or_default(),
            tou_windows: windows_by_version.remove(&row.id).unwrap_or_default(),
            created_at: row.created_at,
            updated_at: row.updated_at,
        };
        versions_by_card
            .entry(row.rate_card_id)
            .or_default()
            .push(version);
    }
    let mut bindings_by_card = BTreeMap::<i64, Vec<PersistedModelRateCardBinding>>::new();
    for row in bindings {
        let rate_card_id = row.rate_card_id;
        bindings_by_card
            .entry(rate_card_id)
            .or_default()
            .push(decode_binding(row)?);
    }

    cards
        .into_iter()
        .map(|row| {
            let id = row.id;
            Ok(RateCardAggregate {
                card: PersistedRateCard {
                    id,
                    name: row.name,
                    name_key: row.name_key,
                    description: row.description,
                    model_kind: row.model_kind,
                    currency: CurrencyCode::parse(&row.currency_code)
                        .map_err(|error| format!("invalid Rate Card {id} currency: {error}"))?,
                    state: decode_card_state(&row.state)?,
                    revision: Revision::new(row.revision)
                        .map_err(|error| format!("invalid Rate Card {id} revision: {error}"))?,
                    created_at: row.created_at,
                    updated_at: row.updated_at,
                },
                versions: versions_by_card.remove(&id).unwrap_or_default(),
                bindings: bindings_by_card.remove(&id).unwrap_or_default(),
            })
        })
        .collect()
}

fn decode_item(row: RateCardPriceItemRow) -> Result<PersistedPriceItem, String> {
    let meter = UsageMeter::from_str(&row.meter).map_err(|error| error.to_string())?;
    let charge_trigger = match row.charge_trigger.as_deref() {
        None => None,
        Some("UPSTREAM_SUCCESS") => Some(ChargeTrigger::UpstreamSuccess),
        Some("UPSTREAM_DISPATCHED") => Some(ChargeTrigger::UpstreamDispatched),
        Some(value) => return Err(format!("invalid Rate Card charge trigger {value}")),
    };
    Ok(PersistedPriceItem {
        id: row.id,
        meter,
        amount_picos: row.amount_picos,
        pricing_quantity: row.pricing_quantity,
        charge_trigger,
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

fn decode_binding(row: ModelRateCardBindingRow) -> Result<PersistedModelRateCardBinding, String> {
    Ok(PersistedModelRateCardBinding {
        model_id: row.model_id,
        rate_card_id: row.rate_card_id,
        revision: Revision::new(row.revision)
            .map_err(|error| format!("invalid model {} binding revision: {error}", row.model_id))?,
        created_at: row.created_at,
        updated_at: row.updated_at,
    })
}

fn decode_card_state(value: &str) -> Result<CardState, String> {
    match value {
        "ACTIVE" => Ok(CardState::Active),
        "ARCHIVED" => Ok(CardState::Archived),
        _ => Err(format!("invalid Rate Card state {value}")),
    }
}

fn encode_card_state(value: CardState) -> &'static str {
    match value {
        CardState::Active => "ACTIVE",
        CardState::Archived => "ARCHIVED",
    }
}

fn decode_version_state(value: &str) -> Result<VersionState, String> {
    match value {
        "DRAFT" => Ok(VersionState::Draft),
        "PUBLISHED" => Ok(VersionState::Published),
        "CANCELLED" => Ok(VersionState::Cancelled),
        _ => Err(format!("invalid Rate Card version state {value}")),
    }
}
