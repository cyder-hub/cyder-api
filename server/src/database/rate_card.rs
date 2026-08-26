use std::{collections::BTreeMap, str::FromStr};

use diesel::prelude::*;

use super::{
    DbResult,
    runtime::{
        DatabaseRuntime, DatabaseWorkload, RuntimeConnection, db_execute as async_db_execute,
    },
};
use crate::{
    controller::BaseError,
    cost::rate_card::{
        CardState, ChargeTrigger, CurrencyCode, DraftVersionSnapshot, PriceBandCandidate,
        PriceItemCandidate, PublishedVersionSnapshot, RateCardConfigCandidate, Revision,
        TouWindowCandidate, ValidatedCardMetadata, ValidatedDraftConfig, ValidatedPublishedConfig,
        VersionNumber, VersionState,
    },
    db_object_no_default,
    schema::enum_def::ModelKind,
    usage::UsageMeter,
};

db_object_no_default! {
    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = rate_card)]
    pub struct RateCardRow {
        pub(crate) id: i64,
        pub(crate) name: String,
        pub(crate) name_key: String,
        pub(crate) description: Option<String>,
        pub(crate) model_kind: ModelKind,
        pub(crate) currency_code: String,
        pub(crate) state: String,
        pub(crate) revision: i64,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = rate_card_version)]
    pub struct RateCardVersionRow {
        pub(crate) id: i64,
        pub(crate) rate_card_id: i64,
        pub(crate) version_number: i64,
        pub(crate) state: String,
        pub(crate) revision: i64,
        pub(crate) effective_from: Option<i64>,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = rate_card_price_band)]
    pub struct RateCardPriceBandRow {
        pub(crate) id: i64,
        pub(crate) version_id: i64,
        pub(crate) min_total_input_tokens: i64,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = rate_card_price_item)]
    pub struct RateCardPriceItemRow {
        pub(crate) id: i64,
        pub(crate) price_band_id: i64,
        pub(crate) meter: String,
        pub(crate) amount_picos: i64,
        pub(crate) pricing_quantity: i64,
        pub(crate) charge_trigger: Option<String>,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = rate_card_tou_window)]
    pub struct RateCardTouWindowRow {
        pub(crate) id: i64,
        pub(crate) version_id: i64,
        pub(crate) weekday: i16,
        pub(crate) start_minute: i16,
        pub(crate) end_minute: i16,
        pub(crate) multiplier_ppm: i64,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }

    #[derive(Queryable, Selectable, Insertable, Identifiable, Debug, Clone, PartialEq, Eq)]
    #[diesel(table_name = model_rate_card_binding)]
    #[diesel(primary_key(model_id))]
    pub struct ModelRateCardBindingRow {
        pub(crate) model_id: i64,
        pub(crate) rate_card_id: i64,
        pub(crate) revision: i64,
        pub(crate) created_at: i64,
        pub(crate) updated_at: i64,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedRateCard {
    pub id: i64,
    pub name: String,
    pub name_key: String,
    pub description: Option<String>,
    pub model_kind: ModelKind,
    pub currency: CurrencyCode,
    pub state: CardState,
    pub revision: Revision,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedPriceItem {
    pub id: i64,
    pub meter: UsageMeter,
    pub amount_picos: i64,
    pub pricing_quantity: i64,
    pub charge_trigger: Option<ChargeTrigger>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedPriceBand {
    pub id: i64,
    pub min_total_input_tokens: i64,
    pub items: Vec<PersistedPriceItem>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedTouWindow {
    pub id: i64,
    pub weekday: i16,
    pub start_minute: i16,
    pub end_minute: i16,
    pub multiplier_ppm: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedRateCardVersion {
    pub id: i64,
    pub rate_card_id: i64,
    pub version_number: VersionNumber,
    pub state: VersionState,
    pub revision: Revision,
    pub effective_from: Option<i64>,
    pub bands: Vec<PersistedPriceBand>,
    pub tou_windows: Vec<PersistedTouWindow>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedModelRateCardBinding {
    pub model_id: i64,
    pub rate_card_id: i64,
    pub revision: Revision,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardAggregate {
    pub card: PersistedRateCard,
    pub versions: Vec<PersistedRateCardVersion>,
    pub bindings: Vec<PersistedModelRateCardBinding>,
}

impl RateCardAggregate {
    pub fn draft(&self) -> Option<&PersistedRateCardVersion> {
        self.versions
            .iter()
            .find(|version| version.state == VersionState::Draft)
    }

    pub fn timeline(&self) -> impl Iterator<Item = &PersistedRateCardVersion> {
        self.versions
            .iter()
            .filter(|version| version.state != VersionState::Draft)
    }

    pub fn published_snapshot(&self, version_id: i64) -> Result<PublishedVersionSnapshot, String> {
        let version = self
            .versions
            .iter()
            .find(|version| version.id == version_id)
            .ok_or_else(|| format!("Rate Card version {version_id} is absent from aggregate"))?;
        if version.state != VersionState::Published {
            return Err(format!("Rate Card version {version_id} is not PUBLISHED"));
        }
        let effective_from = version.effective_from.ok_or_else(|| {
            format!("published Rate Card version {version_id} has no effective_from")
        })?;
        let config =
            ValidatedPublishedConfig::try_new(self.card.model_kind, version.config_candidate())
                .map_err(|error| format!("Rate Card version {version_id} is invalid: {error}"))?;
        PublishedVersionSnapshot::try_new(
            self.card.id,
            version.id,
            version.version_number.get(),
            version.revision.get(),
            self.card.model_kind,
            self.card.currency.clone(),
            effective_from,
            config,
        )
        .map_err(|error| format!("Rate Card version {version_id} identity is invalid: {error}"))
    }

    pub fn draft_snapshot(&self) -> Result<Option<DraftVersionSnapshot>, String> {
        let Some(version) = self.draft() else {
            return Ok(None);
        };
        let config =
            ValidatedDraftConfig::try_new(self.card.model_kind, version.config_candidate())
                .map_err(|error| format!("Rate Card draft {} is invalid: {error}", version.id))?;
        DraftVersionSnapshot::try_new(
            self.card.id,
            version.id,
            version.version_number.get(),
            version.revision.get(),
            config,
        )
        .map(Some)
        .map_err(|error| {
            format!(
                "Rate Card draft {} identity is invalid: {error}",
                version.id
            )
        })
    }
}

impl PersistedRateCardVersion {
    pub fn config_candidate(&self) -> RateCardConfigCandidate {
        let mut base = None;
        let mut tiers = Vec::new();
        for band in &self.bands {
            let candidate = PriceBandCandidate {
                min_total_input_tokens: band.min_total_input_tokens,
                items: band
                    .items
                    .iter()
                    .map(|item| PriceItemCandidate {
                        meter: item.meter,
                        amount_picos: item.amount_picos,
                        pricing_quantity: item.pricing_quantity,
                        charge_trigger: item.charge_trigger,
                    })
                    .collect(),
            };
            if band.min_total_input_tokens == 0 {
                base = Some(candidate);
            } else {
                tiers.push(candidate);
            }
        }
        RateCardConfigCandidate {
            effective_from: self.effective_from,
            base,
            tiers,
            tou_windows: self
                .tou_windows
                .iter()
                .map(|window| TouWindowCandidate {
                    weekday: window.weekday,
                    start_minute: window.start_minute,
                    end_minute: window.end_minute,
                    multiplier_ppm: window.multiplier_ppm,
                })
                .collect(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct CreateEmptyRateCardInput {
    pub rate_card_id: i64,
    pub draft_version_id: i64,
    pub metadata: ValidatedCardMetadata,
    pub model_kind: ModelKind,
    pub currency: CurrencyCode,
    pub created_at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RateCardVersionFeature {
    HasDraft,
    HasCurrent,
    HasFuture,
    HasHistory,
    NoPublished,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateCardBindingState {
    Bound,
    Unbound,
}

#[derive(Clone, Debug, Default)]
pub struct RateCardListFilter {
    pub name: Option<String>,
    pub model_kind: Option<ModelKind>,
    pub currency: Option<CurrencyCode>,
    pub state: Option<CardState>,
    pub version_features: Vec<RateCardVersionFeature>,
    pub binding_state: Option<RateCardBindingState>,
    pub model_id: Option<i64>,
    pub offset: i64,
    pub limit: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RateCardPage {
    pub total: i64,
    pub items: Vec<RateCardAggregate>,
}

/// One card aggregate is loaded with one query per persisted relation. The
/// count is independent of the number of cards or children in the aggregate.
pub const RATE_CARD_AGGREGATE_QUERY_COUNT: usize = 6;

/// A list adds its count and page-id queries before the fixed aggregate load.
pub const RATE_CARD_LIST_QUERY_COUNT: usize = 2 + RATE_CARD_AGGREGATE_QUERY_COUNT;

macro_rules! rate_card_snapshot_transaction {
    ($connection:ident as $conn:ident, $block:block) => {{
        match $connection {
            RuntimeConnection::Postgres($conn) => {
                #[allow(unused_imports)]
                use self::_postgres_model::*;
                #[allow(unused_imports)]
                use crate::database::_postgres_schema::*;
                (&mut **$conn)
                    .build_transaction()
                    .repeatable_read()
                    .read_only()
                    .run(async move |$conn| $block)
                    .await
            }
            RuntimeConnection::Sqlite($conn) => {
                #[allow(unused_imports)]
                use self::_sqlite_model::*;
                #[allow(unused_imports)]
                use crate::database::_sqlite_schema::*;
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
    pub async fn create_empty(
        database: &DatabaseRuntime,
        input: CreateEmptyRateCardInput,
    ) -> DbResult<RateCardAggregate> {
        let card = RateCardRow {
            id: input.rate_card_id,
            name: input.metadata.name().to_string(),
            name_key: input.metadata.name_key().to_string(),
            description: input.metadata.description().map(str::to_string),
            model_kind: input.model_kind,
            currency_code: input.currency.as_str().to_string(),
            state: "ACTIVE".into(),
            revision: 0,
            created_at: input.created_at,
            updated_at: input.created_at,
        };
        let draft = RateCardVersionRow {
            id: input.draft_version_id,
            rate_card_id: input.rate_card_id,
            version_number: 1,
            state: "DRAFT".into(),
            revision: 0,
            effective_from: None,
            created_at: input.created_at,
            updated_at: input.created_at,
        };
        let rate_card_id = input.rate_card_id;
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card::table)
                                    .values(RateCardRowDb::to_db(&card)),
                                conn,
                            )
                            .await?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card_version::table)
                                    .values(RateCardVersionRowDb::to_db(&draft)),
                                conn,
                            )
                            .await?;
                            Ok::<_, diesel::result::Error>(())
                        })
                        .await
                        .map_err(|error| {
                            BaseError::DatabaseFatal(Some(format!(
                                "failed to create Rate Card {} with empty draft: {error}",
                                rate_card_id
                            )))
                        })
                    })
                })
            })
            .await?;
        Self::load(database, rate_card_id).await?.ok_or_else(|| {
            BaseError::DatabaseFatal(Some(format!(
                "created Rate Card {} could not be reloaded",
                rate_card_id
            )))
        })
    }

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
                        BaseError::DatabaseFatal(Some(format!(
                            "failed to eager-load Rate Card aggregates: {error}"
                        )))
                    })
                })
            })
            .await?;
        assemble(rows).map_err(|message| BaseError::DatabaseFatal(Some(message)))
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
                            count_query =
                                count_query.filter(rate_card::dsl::model_kind.eq(model_kind));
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
                            page_query =
                                page_query.filter(rate_card::dsl::model_kind.eq(model_kind));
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
                        BaseError::DatabaseFatal(Some(format!(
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
                            BaseError::DatabaseFatal(Some(format!(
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
                            BaseError::DatabaseFatal(Some(format!(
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
            BaseError::DatabaseFatal(Some(format!(
                "Rate Card {rate_card_id} disappeared while loading version {version_id}"
            )))
        })?;
        aggregate
            .published_snapshot(version_id)
            .map(Some)
            .map_err(|message| BaseError::DatabaseFatal(Some(message)))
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
                            BaseError::DatabaseFatal(Some(format!(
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
            .map_err(|message| BaseError::DatabaseFatal(Some(message)))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::rate_card::{MAX_TIERS, MAX_TOU_WINDOWS, MULTIPLIER_SCALE, validate_card_metadata},
        database::{
            TestDatabase,
            model::Model,
            provider::{NewProvider, Provider},
            rate_card_lifecycle::RateCardLifecycleRepository,
            upstream_source::{NewUpstreamSource, UpstreamSource},
        },
        schema::enum_def::{ProviderApiKeyMode, UpstreamProfileType},
    };

    const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
    const POSTGRES_DATABASE: &str = "cyder_r73_migration_test";
    const POSTGRES_USER: &str = "postgres";

    fn create_input(
        id: i64,
        draft_id: i64,
        name: &str,
        timestamp: i64,
    ) -> CreateEmptyRateCardInput {
        CreateEmptyRateCardInput {
            rate_card_id: id,
            draft_version_id: draft_id,
            metadata: validate_card_metadata(name, Some(format!("description {id}"))).unwrap(),
            model_kind: ModelKind::Embedding,
            currency: CurrencyCode::parse(if name.contains("USD") { "USD" } else { "CNY" })
                .unwrap(),
            created_at: timestamp,
        }
    }

    async fn insert_rate_card_bindings(database: &DatabaseRuntime, bindings: &[(i64, i64)]) {
        let statements = bindings
            .iter()
            .map(|(model_id, rate_card_id)| {
                format!(
                    "INSERT INTO model_rate_card_binding (
                        model_id, rate_card_id, revision, created_at, updated_at
                     ) VALUES ({model_id}, {rate_card_id}, 0, 1, 1)"
                )
            })
            .collect::<Vec<_>>();
        database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        for statement in statements {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query(statement),
                                &mut **conn,
                            )
                            .await
                            .map_err(crate::controller::BaseError::from)?;
                        }
                        Ok(())
                    })
                })
            })
            .await
            .unwrap();
    }

    async fn seed_binding_cleanup_provider(
        runtime: &DatabaseRuntime,
        provider_id: i64,
        source_id: i64,
        provider_key: &str,
    ) {
        Provider::create(
            runtime,
            &NewProvider {
                id: provider_id,
                provider_key: provider_key.to_string(),
                name: provider_key.to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &NewUpstreamSource {
                id: source_id,
                provider_id,
                profile_type: UpstreamProfileType::Openai,
                base_url: format!("https://{provider_key}.example/v1"),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .unwrap();
    }

    async fn assert_rate_card_binding_cleanup_contract(database: &TestDatabase) {
        let runtime = database.runtime();
        RateCardRepository::create_empty(
            runtime.as_ref(),
            create_input(60_001, 61_001, "Cleanup shared", 1),
        )
        .await
        .unwrap();
        RateCardRepository::create_empty(
            runtime.as_ref(),
            create_input(60_002, 61_002, "Cleanup unrelated", 1),
        )
        .await
        .unwrap();
        seed_binding_cleanup_provider(&runtime, 62_001, 62_101, "cleanup-one").await;
        seed_binding_cleanup_provider(&runtime, 62_002, 62_102, "cleanup-two").await;
        let model_1 = Model::create(
            &runtime,
            62_001,
            "cleanup-1a",
            None,
            ModelKind::Embedding,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .unwrap();
        let model_2 = Model::create(
            &runtime,
            62_001,
            "cleanup-1b",
            None,
            ModelKind::Embedding,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .unwrap();
        let model_3 = Model::create(
            &runtime,
            62_002,
            "cleanup-2a",
            None,
            ModelKind::Embedding,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .unwrap();
        let model_4 = Model::create(
            &runtime,
            62_002,
            "cleanup-2b",
            None,
            ModelKind::Embedding,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .unwrap();
        insert_rate_card_bindings(
            &runtime,
            &[
                (model_1.id, 60_001),
                (model_2.id, 60_001),
                (model_3.id, 60_001),
                (model_4.id, 60_002),
            ],
        )
        .await;

        UpstreamSource::delete(&runtime, 62_101, 62_001)
            .await
            .unwrap();
        assert_eq!(
            RateCardRepository::load_bindings_for_models(&runtime, &[model_1.id])
                .await
                .unwrap()[&model_1.id]
                .rate_card_id,
            60_001,
            "Source deletion must not alter Rate Card binding"
        );

        let model_result = Model::delete_with_dependents(&runtime, model_1.id)
            .await
            .unwrap();
        assert_eq!(model_result.updated, 1);
        assert_eq!(model_result.affected_rate_card_ids, vec![60_001]);
        let after_model = RateCardRepository::load_bindings_for_models(
            &runtime,
            &[model_1.id, model_2.id, model_3.id, model_4.id],
        )
        .await
        .unwrap();
        assert!(!after_model.contains_key(&model_1.id));
        assert_eq!(after_model.len(), 3);

        let provider_result = Provider::delete_with_dependents(&runtime, 62_001)
            .await
            .unwrap();
        assert_eq!(provider_result.updated, 1);
        assert_eq!(provider_result.affected_rate_card_ids, vec![60_001]);
        assert_eq!(
            provider_result
                .affected_models
                .iter()
                .map(|model| model.id)
                .collect::<Vec<_>>(),
            vec![model_1.id, model_2.id]
        );
        let after_provider = RateCardRepository::load_bindings_for_models(
            &runtime,
            &[model_1.id, model_2.id, model_3.id, model_4.id],
        )
        .await
        .unwrap();
        assert!(!after_provider.contains_key(&model_1.id));
        assert!(!after_provider.contains_key(&model_2.id));
        assert_eq!(after_provider[&model_3.id].rate_card_id, 60_001);
        assert_eq!(after_provider[&model_4.id].rate_card_id, 60_002);
        assert!(Model::get_by_id(&runtime, model_2.id).await.is_err());
        assert!(Model::get_by_id(&runtime, model_3.id).await.is_ok());

        let missing_model = Model::delete_with_dependents(&runtime, i64::MAX)
            .await
            .unwrap();
        assert_eq!(missing_model.updated, 0);
        assert!(missing_model.affected_rate_card_ids.is_empty());
        let missing_provider = Provider::delete_with_dependents(&runtime, i64::MAX)
            .await
            .unwrap();
        assert_eq!(missing_provider.updated, 0);
        assert!(missing_provider.affected_models.is_empty());
        assert!(missing_provider.affected_rate_card_ids.is_empty());
    }

    #[tokio::test]
    async fn repository_creates_card_and_empty_draft_atomically() {
        let database = TestDatabase::new_sqlite_default("rate-card-create.sqlite").await;
        let runtime = database.runtime();
        let aggregate = RateCardRepository::create_empty(
            runtime.as_ref(),
            create_input(1001, 2001, "Shared Embedding", 10),
        )
        .await
        .unwrap();
        assert_eq!(aggregate.card.id, 1001);
        assert_eq!(aggregate.card.name_key, "shared embedding");
        assert_eq!(aggregate.card.state, CardState::Active);
        let draft = aggregate.draft().unwrap();
        assert_eq!(draft.id, 2001);
        assert_eq!(draft.version_number.get(), 1);
        assert!(draft.bands.is_empty());
        assert!(aggregate.timeline().next().is_none());
    }

    #[tokio::test]
    async fn repository_eager_loads_deterministic_aggregate_and_published_snapshot() {
        let database = TestDatabase::new_sqlite_default("rate-card-aggregate.sqlite").await;
        let runtime = database.runtime();
        RateCardRepository::create_empty(
            runtime.as_ref(),
            create_input(1101, 2101, "Snapshot", 10),
        )
        .await
        .unwrap();
        database
            .execute_sqlite_batch(
                "UPDATE rate_card_version
                 SET state = 'PUBLISHED', effective_from = 100, updated_at = 20
                 WHERE id = 2101;
                 INSERT INTO rate_card_price_band VALUES (3102, 2101, 1000, 20, 20);
                 INSERT INTO rate_card_price_band VALUES (3101, 2101, 0, 20, 20);
                 INSERT INTO rate_card_price_item VALUES
                    (4102, 3102, 'token.uncached_input', 80, 1000, NULL, 20, 20),
                    (4101, 3101, 'token.uncached_input', 100, 1000, NULL, 20, 20);
                 INSERT INTO rate_card_tou_window VALUES
                    (5102, 2101, 2, 60, 120, 2000000, 20, 20),
                    (5101, 2101, 1, 60, 120, 1000000, 20, 20);",
            )
            .await
            .unwrap();

        let aggregate = RateCardRepository::load(runtime.as_ref(), 1101)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(aggregate.versions.len(), 1);
        assert_eq!(aggregate.versions[0].bands[0].min_total_input_tokens, 0);
        assert_eq!(aggregate.versions[0].bands[1].min_total_input_tokens, 1000);
        assert_eq!(aggregate.versions[0].tou_windows[0].weekday, 1);

        let snapshot = RateCardRepository::load_published_snapshot(runtime.as_ref(), 2101)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(snapshot.rate_card_id(), 1101);
        assert_eq!(snapshot.effective_from(), 100);
        assert_eq!(snapshot.config().config().tiers.len(), 1);
    }

    #[tokio::test]
    async fn list_filters_and_pages_with_stable_updated_id_order() {
        let database = TestDatabase::new_sqlite_default("rate-card-list.sqlite").await;
        let runtime = database.runtime();
        for (id, name, timestamp) in [
            (1201, "Alpha USD", 10),
            (1202, "Alpha CNY older", 20),
            (1203, "Alpha CNY newer", 20),
            (1204, "Beta CNY", 30),
        ] {
            RateCardRepository::create_empty(
                runtime.as_ref(),
                create_input(id, id + 1000, name, timestamp),
            )
            .await
            .unwrap();
        }
        database
            .execute_sqlite_batch("UPDATE rate_card SET state = 'ARCHIVED' WHERE id = 1204;")
            .await
            .unwrap();

        let page = RateCardRepository::list(
            runtime.as_ref(),
            RateCardListFilter {
                name: Some("alpha".into()),
                model_kind: Some(ModelKind::Embedding),
                currency: Some(CurrencyCode::parse("CNY").unwrap()),
                state: Some(CardState::Active),
                offset: 0,
                limit: 1,
                ..RateCardListFilter::default()
            },
            1_000,
        )
        .await
        .unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].card.id, 1203);

        let second = RateCardRepository::list(
            runtime.as_ref(),
            RateCardListFilter {
                name: Some("alpha".into()),
                currency: Some(CurrencyCode::parse("CNY").unwrap()),
                offset: 1,
                limit: 1,
                ..RateCardListFilter::default()
            },
            1_000,
        )
        .await
        .unwrap();
        assert_eq!(second.items[0].card.id, 1202);
    }

    #[tokio::test]
    async fn list_eager_loads_a_full_hundred_item_page() {
        let database = TestDatabase::new_sqlite_default("rate-card-hundred-page.sqlite").await;
        let runtime = database.runtime();
        let mut fixture = String::new();
        for offset in 0..100_i64 {
            let card_id = 10_000 + offset;
            let version_id = 20_000 + offset;
            fixture.push_str(&format!(
                "INSERT INTO rate_card VALUES (
                    {card_id}, 'Card {offset:03}', 'card {offset:03}', NULL,
                    'EMBEDDING', 'USD', 'ACTIVE', 0, 10, 10
                 );
                 INSERT INTO rate_card_version VALUES (
                    {version_id}, {card_id}, 1, 'DRAFT', 0, NULL, 10, 10
                 );"
            ));
        }
        database.execute_sqlite_batch(&fixture).await.unwrap();

        let page = RateCardRepository::list(
            runtime.as_ref(),
            RateCardListFilter {
                limit: 100,
                ..RateCardListFilter::default()
            },
            1_000,
        )
        .await
        .unwrap();

        assert_eq!(page.total, 100);
        assert_eq!(page.items.len(), 100);
        assert_eq!(page.items.first().unwrap().card.id, 10_099);
        assert_eq!(page.items.last().unwrap().card.id, 10_000);
        assert!(
            page.items
                .iter()
                .all(|aggregate| { aggregate.versions.len() == 1 && aggregate.draft().is_some() })
        );
        assert_eq!(RATE_CARD_AGGREGATE_QUERY_COUNT, 6);
        assert_eq!(RATE_CARD_LIST_QUERY_COUNT, 8);
    }

    #[tokio::test]
    async fn maximum_detail_shape_round_trips_with_fixed_queries_and_indexed_ordering() {
        let database =
            TestDatabase::new_sqlite_default("rate-card-maximum-detail-shape.sqlite").await;
        let runtime = database.runtime();
        let mut input = create_input(11_001, 21_001, "Maximum detail shape", 10);
        input.model_kind = ModelKind::Chat;
        RateCardRepository::create_empty(runtime.as_ref(), input)
            .await
            .unwrap();

        let items = || {
            UsageMeter::ALL
                .into_iter()
                .map(|meter| PriceItemCandidate {
                    meter,
                    amount_picos: meter.index() as i64 + 1,
                    pricing_quantity: 1_000_000,
                    charge_trigger: (meter == UsageMeter::RequestCount)
                        .then_some(ChargeTrigger::UpstreamDispatched),
                })
                .collect::<Vec<_>>()
        };
        let candidate = RateCardConfigCandidate {
            effective_from: None,
            base: Some(PriceBandCandidate {
                min_total_input_tokens: 0,
                items: items(),
            }),
            tiers: (1..=MAX_TIERS)
                .map(|tier| PriceBandCandidate {
                    min_total_input_tokens: tier as i64 * 1_000,
                    items: items(),
                })
                .collect(),
            tou_windows: (0..MAX_TOU_WINDOWS)
                .map(|window| TouWindowCandidate {
                    weekday: (window / 10 + 1) as i16,
                    start_minute: ((window % 10) * 60) as i16,
                    end_minute: ((window % 10 + 1) * 60) as i16,
                    multiplier_ppm: MULTIPLIER_SCALE,
                })
                .collect(),
        };
        RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            11_001,
            Revision::new(0).unwrap(),
            candidate,
        )
        .await
        .unwrap();

        let aggregate = RateCardRepository::load(runtime.as_ref(), 11_001)
            .await
            .unwrap()
            .unwrap();
        let draft = aggregate.draft().unwrap();
        assert_eq!(draft.bands.len(), MAX_TIERS + 1);
        assert!(
            draft
                .bands
                .iter()
                .all(|band| band.items.len() == UsageMeter::ALL.len())
        );
        assert_eq!(draft.tou_windows.len(), MAX_TOU_WINDOWS);
        assert_eq!(RATE_CARD_AGGREGATE_QUERY_COUNT, 6);

        for (query, expected_index) in [
            (
                "SELECT id FROM rate_card ORDER BY updated_at DESC, id DESC LIMIT 100",
                "idx_rate_card_updated",
            ),
            (
                "SELECT id FROM rate_card_version WHERE rate_card_id = 11001 \
                 ORDER BY rate_card_id, version_number, id",
                "sqlite_autoindex_rate_card_version_2",
            ),
            (
                "SELECT id FROM rate_card_price_band WHERE version_id = 21001 \
                 ORDER BY version_id, min_total_input_tokens, id",
                "idx_rate_card_price_band_version_threshold",
            ),
            (
                "SELECT id FROM rate_card_tou_window WHERE version_id = 21001 \
                 ORDER BY version_id, weekday, start_minute, end_minute, id",
                "idx_rate_card_tou_window_version_time",
            ),
        ] {
            let plan = database.sqlite_query_plan(query);
            assert!(
                plan.iter().any(|step| step.contains(expected_index)),
                "query did not use {expected_index}: {plan:?}"
            );
        }
    }

    #[tokio::test]
    async fn binding_batch_query_is_deterministic_and_does_not_synthesize_rows() {
        let database = TestDatabase::new_sqlite_default("rate-card-bindings.sqlite").await;
        let runtime = database.runtime();
        RateCardRepository::create_empty(runtime.as_ref(), create_input(1301, 2301, "Bound", 10))
            .await
            .unwrap();
        database
            .execute_sqlite_batch(
                "INSERT INTO provider (
                    id, provider_key, name, provider_api_key_mode,
                    is_enabled, created_at, updated_at
                 ) VALUES (1, 'provider', 'Provider', 'QUEUE', 1, 1, 1);
                 INSERT INTO model (
                    id, provider_id, model_name, model_kind,
                    source_selection_mode, is_enabled, created_at, updated_at
                 ) VALUES
                    (31, 1, 'model-31', 'EMBEDDING', 'INHERIT_ALL', 1, 1, 1),
                    (32, 1, 'model-32', 'EMBEDDING', 'INHERIT_ALL', 1, 1, 1);
                 INSERT INTO model_rate_card_binding VALUES (32, 1301, 0, 2, 2);
                 INSERT INTO model_rate_card_binding VALUES (31, 1301, 2, 1, 3);",
            )
            .await
            .unwrap();
        let bindings =
            RateCardRepository::load_bindings_for_models(runtime.as_ref(), &[32, 999, 31])
                .await
                .unwrap();
        assert_eq!(bindings.keys().copied().collect::<Vec<_>>(), vec![31, 32]);
        assert_eq!(bindings[&31].revision.get(), 2);
        assert!(!bindings.contains_key(&999));

        let aggregate = RateCardRepository::load(runtime.as_ref(), 1301)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            aggregate
                .bindings
                .iter()
                .map(|binding| binding.model_id)
                .collect::<Vec<_>>(),
            vec![31, 32]
        );
    }

    #[tokio::test]
    async fn rate_card_binding_cleanup_is_exact_for_model_provider_and_source_deletes() {
        let database = TestDatabase::new_sqlite_default("rate-card-binding-cleanup.sqlite").await;
        assert_rate_card_binding_cleanup_contract(&database).await;
    }

    #[tokio::test]
    async fn rate_card_binding_cleanup_failure_rolls_back_model_and_provider_deletes() {
        let database =
            TestDatabase::new_sqlite_default("rate-card-binding-cleanup-rollback.sqlite").await;
        let runtime = database.runtime();
        RateCardRepository::create_empty(
            runtime.as_ref(),
            create_input(63_001, 63_101, "Cleanup rollback", 1),
        )
        .await
        .unwrap();
        seed_binding_cleanup_provider(&runtime, 63_201, 63_301, "cleanup-rollback").await;
        let model = Model::create(
            &runtime,
            63_201,
            "cleanup-rollback",
            None,
            ModelKind::Embedding,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .unwrap();
        insert_rate_card_bindings(&runtime, &[(model.id, 63_001)]).await;
        database
            .execute_sqlite_batch(format!(
                "CREATE TRIGGER fail_rate_card_binding_cleanup
                 BEFORE DELETE ON model_rate_card_binding
                 WHEN OLD.model_id = {}
                 BEGIN
                    SELECT RAISE(ABORT, 'injected Rate Card binding cleanup failure');
                 END;",
                model.id
            ))
            .await
            .unwrap();

        assert!(
            Model::delete_with_dependents(&runtime, model.id)
                .await
                .is_err()
        );
        assert!(Model::get_by_id(&runtime, model.id).await.is_ok());
        assert!(
            RateCardRepository::load_bindings_for_models(&runtime, &[model.id])
                .await
                .unwrap()
                .contains_key(&model.id)
        );

        assert!(
            Provider::delete_with_dependents(&runtime, 63_201)
                .await
                .is_err()
        );
        assert!(Provider::get_by_id(&runtime, 63_201).await.is_ok());
        assert!(Model::get_by_id(&runtime, model.id).await.is_ok());
        assert!(
            RateCardRepository::load_bindings_for_models(&runtime, &[model.id])
                .await
                .unwrap()
                .contains_key(&model.id)
        );
    }

    #[tokio::test]
    #[ignore = "requires the destructive dedicated R7.3 PostgreSQL 17 database"]
    async fn rate_card_binding_cleanup_postgres_matches_sqlite_contract() {
        let database_url = std::env::var(POSTGRES_URL_ENV).unwrap_or_else(|_| {
            panic!("{POSTGRES_URL_ENV} must point to the dedicated R7.3 PostgreSQL 17 database")
        });
        let version = TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            POSTGRES_DATABASE,
            POSTGRES_USER,
        );
        assert!(version.starts_with("170"));
        let database = TestDatabase::new_postgres(&database_url).await;
        assert_rate_card_binding_cleanup_contract(&database).await;

        let runtime = database.runtime();
        RateCardRepository::create_empty(
            runtime.as_ref(),
            create_input(70_001, 70_101, "Postgres cleanup rollback", 1),
        )
        .await
        .unwrap();
        seed_binding_cleanup_provider(&runtime, 70_201, 70_301, "pg-cleanup-rollback").await;
        let model = Model::create(
            &runtime,
            70_201,
            "pg-cleanup-rollback",
            None,
            ModelKind::Embedding,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .unwrap();
        insert_rate_card_bindings(&runtime, &[(model.id, 70_001)]).await;
        let model_id = model.id;
        runtime
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let statements = [
                            "CREATE FUNCTION fail_rate_card_binding_cleanup()
                             RETURNS trigger LANGUAGE plpgsql AS $$
                             BEGIN
                                RAISE EXCEPTION 'injected Rate Card binding cleanup failure';
                             END
                             $$"
                            .to_string(),
                            format!(
                                "CREATE TRIGGER fail_rate_card_binding_cleanup
                                 BEFORE DELETE ON model_rate_card_binding
                                 FOR EACH ROW WHEN (OLD.model_id = {model_id})
                                 EXECUTE FUNCTION fail_rate_card_binding_cleanup()"
                            ),
                        ];
                        for statement in statements {
                            diesel_async::RunQueryDsl::execute(
                                diesel::sql_query(statement),
                                &mut **conn,
                            )
                            .await
                            .map_err(crate::controller::BaseError::from)?;
                        }
                        Ok(())
                    })
                })
            })
            .await
            .unwrap();

        assert!(
            Model::delete_with_dependents(&runtime, model.id)
                .await
                .is_err()
        );
        assert!(Model::get_by_id(&runtime, model.id).await.is_ok());
        assert!(
            Provider::delete_with_dependents(&runtime, 70_201)
                .await
                .is_err()
        );
        assert!(Provider::get_by_id(&runtime, 70_201).await.is_ok());
        assert!(
            RateCardRepository::load_bindings_for_models(&runtime, &[model.id])
                .await
                .unwrap()
                .contains_key(&model.id)
        );
    }

    #[tokio::test]
    #[ignore = "requires the destructive dedicated R7.3 PostgreSQL 17 database"]
    async fn postgres_repository_matches_sqlite_aggregate_contract() {
        let database_url = std::env::var(POSTGRES_URL_ENV).unwrap_or_else(|_| {
            panic!("{POSTGRES_URL_ENV} must point to the dedicated R7.3 PostgreSQL 17 database")
        });
        let version = TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            POSTGRES_DATABASE,
            POSTGRES_USER,
        );
        assert!(version.starts_with("170"));
        let database = TestDatabase::new_postgres(&database_url).await;
        let runtime = database.runtime();

        RateCardRepository::create_empty(
            runtime.as_ref(),
            create_input(14_001, 24_001, "Postgres older", 10),
        )
        .await
        .unwrap();
        let newest = RateCardRepository::create_empty(
            runtime.as_ref(),
            create_input(14_002, 24_002, "Postgres newer", 20),
        )
        .await
        .unwrap();
        assert_eq!(newest.draft().unwrap().version_number.get(), 1);

        let page = RateCardRepository::list(
            runtime.as_ref(),
            RateCardListFilter {
                name: Some("postgres".into()),
                currency: Some(CurrencyCode::parse("CNY").unwrap()),
                limit: 100,
                ..RateCardListFilter::default()
            },
            1_000,
        )
        .await
        .unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(
            page.items
                .iter()
                .map(|aggregate| aggregate.card.id)
                .collect::<Vec<_>>(),
            vec![14_002, 14_001]
        );
        assert!(
            page.items
                .iter()
                .all(|aggregate| aggregate.draft().is_some())
        );

        runtime
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::execute(
                            diesel::sql_query(
                                "UPDATE rate_card_version
                                 SET state = 'PUBLISHED', revision = 1,
                                     effective_from = 100
                                 WHERE id = 24002",
                            ),
                            &mut **conn,
                        )
                        .await
                        .map_err(crate::controller::BaseError::from)?;
                        Ok(())
                    })
                })
            })
            .await
            .unwrap();
        seed_binding_cleanup_provider(&runtime, 34_001, 34_101, "postgres-list").await;
        let model = Model::create(
            &runtime,
            34_001,
            "postgres-list-model",
            None,
            ModelKind::Embedding,
            crate::schema::enum_def::BillingMode::Metered,
            true,
        )
        .await
        .unwrap();
        insert_rate_card_bindings(runtime.as_ref(), &[(model.id, 14_002)]).await;

        for (filter, expected_id) in [
            (
                RateCardListFilter {
                    version_features: vec![RateCardVersionFeature::HasCurrent],
                    limit: 100,
                    ..RateCardListFilter::default()
                },
                14_002,
            ),
            (
                RateCardListFilter {
                    version_features: vec![RateCardVersionFeature::NoPublished],
                    limit: 100,
                    ..RateCardListFilter::default()
                },
                14_001,
            ),
            (
                RateCardListFilter {
                    binding_state: Some(RateCardBindingState::Bound),
                    limit: 100,
                    ..RateCardListFilter::default()
                },
                14_002,
            ),
            (
                RateCardListFilter {
                    model_id: Some(model.id),
                    limit: 100,
                    ..RateCardListFilter::default()
                },
                14_002,
            ),
        ] {
            let page = RateCardRepository::list(runtime.as_ref(), filter, 1_000)
                .await
                .unwrap();
            assert_eq!(page.total, 1);
            assert_eq!(page.items[0].card.id, expected_id);
        }
    }
}
