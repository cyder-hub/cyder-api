use std::{collections::BTreeMap, str::FromStr};

use chrono::Utc;
use diesel::result::DatabaseErrorKind;
use thiserror::Error;

use super::{
    rate_card::{
        _postgres_model, _sqlite_model, RateCardPriceBandRow, RateCardPriceItemRow, RateCardRow,
        RateCardTouWindowRow, RateCardVersionRow,
    },
    runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute},
};
use crate::{
    cost::rate_card::{
        BindingExpectation, CardState, ChargeTrigger, CurrencyCode, RateCardConfigCandidate,
        RateCardValidationIssues, Revision, ValidatedCardMetadata, ValidatedDraftConfig,
        ValidatedPublishedConfig,
    },
    database::error::PersistenceError,
    database::rate_card::CreateEmptyRateCardInput,
    usage::UsageMeter,
    utils::ID_GENERATOR,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateCardRevisionTarget {
    Card(i64),
    Draft(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateCardMissingTarget {
    Card(i64),
    Version(i64),
    Draft(i64),
    Model(i64),
}

#[derive(Debug, Error)]
pub enum RateCardLifecycleError {
    #[error("invalid Rate Card configuration: {0}")]
    Validation(#[from] RateCardValidationIssues),
    #[error("Rate Card resource not found: {0:?}")]
    NotFound(RateCardMissingTarget),
    #[error("Rate Card revision conflict: {target:?}, expected {expected}")]
    RateCardRevisionConflict {
        target: RateCardRevisionTarget,
        expected: i64,
    },
    #[error("Rate Card name is already in use")]
    NameConflict,
    #[error("Rate Card timeline effective time is already in use")]
    TimelineConflict,
    #[error("Rate Card state conflict during {operation}: {reason}")]
    StateConflict {
        operation: &'static str,
        reason: &'static str,
    },
    #[error("Model {model_id} Rate Card binding conflicts with expectation {expected:?}")]
    BindingConflict {
        model_id: i64,
        expected: BindingExpectation,
    },
    #[error("Model {model_id} kind does not match Rate Card {rate_card_id}")]
    ModelKindMismatch { model_id: i64, rate_card_id: i64 },
    #[error("Rate Card {rate_card_id} has no effective Published Version")]
    NoEffectiveVersion { rate_card_id: i64 },
    #[error("Rate Card database operation {operation} failed: {source}")]
    Database {
        operation: &'static str,
        #[source]
        source: diesel::result::Error,
    },
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
}

impl From<diesel::result::Error> for RateCardLifecycleError {
    fn from(source: diesel::result::Error) -> Self {
        Self::Database {
            operation: "transaction",
            source,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateCardWriteReceipt {
    pub rate_card_id: i64,
    pub card_revision: i64,
    pub version_id: Option<i64>,
    pub version_revision: Option<i64>,
    pub effective_from: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct CopyRateCardInput {
    pub source_version_id: i64,
    pub expected_source_draft_revision: Option<Revision>,
    pub target_rate_card_id: i64,
    pub target_draft_version_id: i64,
    pub metadata: ValidatedCardMetadata,
}

#[derive(Clone, Debug)]
pub struct SetModelRateCardBindingInput {
    pub model_id: i64,
    pub rate_card_id: i64,
    pub expected_binding: BindingExpectation,
    pub allow_no_effective_version: bool,
}

#[derive(Clone, Debug)]
pub struct UnbindModelRateCardInput {
    pub model_id: i64,
    pub expected_binding: BindingExpectation,
}

#[derive(Clone, Debug)]
pub struct QuickCreatePublishedRateCardAndBindInput {
    pub model_id: i64,
    pub expected_binding: BindingExpectation,
    pub rate_card_id: i64,
    pub version_id: i64,
    pub metadata: ValidatedCardMetadata,
    pub currency: CurrencyCode,
    pub config: RateCardConfigCandidate,
}

#[derive(Clone, Debug)]
pub struct PublishDraftAndBindInput {
    pub model_id: i64,
    pub rate_card_id: i64,
    pub expected_card_revision: Revision,
    pub expected_draft_revision: Revision,
    pub expected_binding: BindingExpectation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelRateCardBindingWriteReceipt {
    pub model_id: i64,
    pub previous_rate_card_id: Option<i64>,
    pub rate_card_id: Option<i64>,
    pub binding_revision: Option<i64>,
    pub binding_changed: bool,
    pub no_effective_version_warning: bool,
    pub card_receipt: Option<RateCardWriteReceipt>,
}

pub struct RateCardLifecycleRepository;

macro_rules! load_card_async {
    ($conn:expr, $rate_card_id:expr) => {{
        diesel_async::RunQueryDsl::first::<RateCardRowDb>(
            rate_card::table
                .filter(rate_card::dsl::id.eq($rate_card_id))
                .select(RateCardRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load card", source))?
        .map(|row| row.from_db())
        .ok_or(RateCardLifecycleError::NotFound(
            RateCardMissingTarget::Card($rate_card_id),
        ))?
    }};
}

macro_rules! load_version_async {
    ($conn:expr, $version_id:expr) => {{
        diesel_async::RunQueryDsl::first::<RateCardVersionRowDb>(
            rate_card_version::table
                .filter(rate_card_version::dsl::id.eq($version_id))
                .select(RateCardVersionRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load version", source))?
        .map(|row| row.from_db())
        .ok_or(RateCardLifecycleError::NotFound(
            RateCardMissingTarget::Version($version_id),
        ))?
    }};
}

macro_rules! load_draft_async {
    ($conn:expr, $rate_card_id:expr) => {{
        diesel_async::RunQueryDsl::first::<RateCardVersionRowDb>(
            rate_card_version::table
                .filter(rate_card_version::dsl::rate_card_id.eq($rate_card_id))
                .filter(rate_card_version::dsl::state.eq("DRAFT"))
                .select(RateCardVersionRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load draft", source))?
        .map(|row| row.from_db())
        .ok_or(RateCardLifecycleError::NotFound(
            RateCardMissingTarget::Draft($rate_card_id),
        ))?
    }};
}

macro_rules! claim_card_revision_async {
    ($conn:expr, $rate_card_id:expr, $expected:expr, $now:expr, $operation:expr) => {{
        let new_revision = next_revision($expected.get())?;
        let affected = diesel_async::RunQueryDsl::execute(
            diesel::update(
                rate_card::table
                    .filter(rate_card::dsl::id.eq($rate_card_id))
                    .filter(rate_card::dsl::revision.eq($expected.get())),
            )
            .set((
                rate_card::dsl::revision.eq(new_revision),
                rate_card::dsl::updated_at.eq($now),
            )),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error($operation, source))?;
        if affected != 1 {
            let _ = load_card_async!($conn, $rate_card_id);
            return Err(RateCardLifecycleError::RateCardRevisionConflict {
                target: RateCardRevisionTarget::Card($rate_card_id),
                expected: $expected.get(),
            });
        }
        (load_card_async!($conn, $rate_card_id), new_revision)
    }};
}

macro_rules! lock_card_revision_async {
    ($conn:expr, $rate_card_id:expr, $expected:expr, $operation:expr) => {{
        let affected = diesel_async::RunQueryDsl::execute(
            diesel::update(
                rate_card::table
                    .filter(rate_card::dsl::id.eq($rate_card_id))
                    .filter(rate_card::dsl::revision.eq($expected.get())),
            )
            .set(rate_card::dsl::revision.eq($expected.get())),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error($operation, source))?;
        if affected != 1 {
            let _ = load_card_async!($conn, $rate_card_id);
            return Err(RateCardLifecycleError::RateCardRevisionConflict {
                target: RateCardRevisionTarget::Card($rate_card_id),
                expected: $expected.get(),
            });
        }
        load_card_async!($conn, $rate_card_id)
    }};
}

macro_rules! lock_card_async {
    ($conn:expr, $rate_card_id:expr, $operation:expr) => {{
        let affected = diesel_async::RunQueryDsl::execute(
            diesel::update(rate_card::table.filter(rate_card::dsl::id.eq($rate_card_id)))
                .set(rate_card::dsl::revision.eq(rate_card::dsl::revision)),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error($operation, source))?;
        if affected != 1 {
            return Err(RateCardLifecycleError::NotFound(
                RateCardMissingTarget::Card($rate_card_id),
            ));
        }
        load_card_async!($conn, $rate_card_id)
    }};
}

macro_rules! load_model_kind_async {
    ($conn:expr, $model_id:expr) => {{
        diesel_async::RunQueryDsl::first::<crate::schema::enum_def::ModelKind>(
            model::table
                .inner_join(provider::table.on(provider::dsl::id.eq(model::dsl::provider_id)))
                .filter(model::dsl::id.eq($model_id))
                .filter(model::dsl::deleted_at.is_null())
                .filter(provider::dsl::deleted_at.is_null())
                .select(model::dsl::model_kind),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load binding Model", source))?
        .ok_or(RateCardLifecycleError::NotFound(
            RateCardMissingTarget::Model($model_id),
        ))?
    }};
}

macro_rules! lock_model_binding_owner_async {
    ($conn:expr, $model_id:expr) => {{
        diesel_async::RunQueryDsl::execute(
            diesel::update(model::table.filter(model::dsl::id.eq($model_id)))
                .set(model::dsl::id.eq($model_id)),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("lock binding Model", source))?;
    }};
}

macro_rules! load_binding_async {
    ($conn:expr, $model_id:expr) => {{
        diesel_async::RunQueryDsl::first::<(i64, i64, i64)>(
            model_rate_card_binding::table
                .filter(model_rate_card_binding::dsl::model_id.eq($model_id))
                .select((
                    model_rate_card_binding::dsl::model_id,
                    model_rate_card_binding::dsl::rate_card_id,
                    model_rate_card_binding::dsl::revision,
                )),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("load Model Rate Card binding", source))?
    }};
}

macro_rules! ensure_current_version_async {
    ($conn:expr, $rate_card_id:expr, $now:expr, $allow:expr) => {{
        let current_version_id = diesel_async::RunQueryDsl::first::<i64>(
            rate_card_version::table
                .filter(rate_card_version::dsl::rate_card_id.eq($rate_card_id))
                .filter(rate_card_version::dsl::state.eq("PUBLISHED"))
                .filter(rate_card_version::dsl::effective_from.le($now))
                .order((
                    rate_card_version::dsl::effective_from.desc(),
                    rate_card_version::dsl::id.desc(),
                ))
                .select(rate_card_version::dsl::id),
            &mut *$conn,
        )
        .await
        .optional()
        .map_err(|source| db_error("resolve current Rate Card version", source))?;
        if current_version_id.is_none() && !$allow {
            return Err(RateCardLifecycleError::NoEffectiveVersion {
                rate_card_id: $rate_card_id,
            });
        }
        current_version_id.is_none()
    }};
}

macro_rules! write_binding_async {
    ($conn:expr, $model_id:expr, $rate_card_id:expr, $current:expr, $expected:expr, $now:expr) => {{
        ensure_binding_expectation($model_id, $current.as_ref(), $expected)?;
        let previous_rate_card_id = $current.as_ref().map(|(_, card_id, _)| *card_id);
        if previous_rate_card_id == Some($rate_card_id) {
            (
                previous_rate_card_id,
                $current.as_ref().map(|(_, _, revision)| *revision),
                false,
            )
        } else if let Some((_, _, current_revision)) = $current {
            let new_revision = next_revision(current_revision)?;
            let updated = diesel_async::RunQueryDsl::execute(
                diesel::update(
                    model_rate_card_binding::table
                        .filter(model_rate_card_binding::dsl::model_id.eq($model_id))
                        .filter(model_rate_card_binding::dsl::revision.eq(current_revision)),
                )
                .set((
                    model_rate_card_binding::dsl::rate_card_id.eq($rate_card_id),
                    model_rate_card_binding::dsl::revision.eq(new_revision),
                    model_rate_card_binding::dsl::updated_at.eq($now),
                )),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("switch Model Rate Card binding", source))?;
            if updated != 1 {
                return Err(RateCardLifecycleError::BindingConflict {
                    model_id: $model_id,
                    expected: $expected,
                });
            }
            (previous_rate_card_id, Some(new_revision), true)
        } else {
            let inserted = diesel_async::RunQueryDsl::execute(
                diesel::insert_into(model_rate_card_binding::table).values((
                    model_rate_card_binding::dsl::model_id.eq($model_id),
                    model_rate_card_binding::dsl::rate_card_id.eq($rate_card_id),
                    model_rate_card_binding::dsl::revision.eq(0_i64),
                    model_rate_card_binding::dsl::created_at.eq($now),
                    model_rate_card_binding::dsl::updated_at.eq($now),
                )),
                &mut *$conn,
            )
            .await;
            match inserted {
                Ok(1) => {}
                Ok(_) => {
                    return Err(RateCardLifecycleError::StateConflict {
                        operation: "bind Model",
                        reason: "binding insert did not affect one row",
                    });
                }
                Err(source) if is_unique_violation(&source) => {
                    return Err(RateCardLifecycleError::BindingConflict {
                        model_id: $model_id,
                        expected: $expected,
                    });
                }
                Err(source) => return Err(db_error("bind Model to Rate Card", source)),
            }
            (None, Some(0), true)
        }
    }};
}

macro_rules! load_config_async {
    ($conn:expr, $version:expr) => {{
        let version_id = $version.id;
        let bands = diesel_async::RunQueryDsl::load::<RateCardPriceBandRowDb>(
            rate_card_price_band::table
                .filter(rate_card_price_band::dsl::version_id.eq(version_id))
                .order((
                    rate_card_price_band::dsl::min_total_input_tokens.asc(),
                    rate_card_price_band::dsl::id.asc(),
                ))
                .select(RateCardPriceBandRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("load price bands", source))?
        .into_iter()
        .map(|row| row.from_db())
        .collect::<Vec<_>>();
        let band_ids = bands.iter().map(|row| row.id).collect::<Vec<_>>();
        let items = diesel_async::RunQueryDsl::load::<RateCardPriceItemRowDb>(
            rate_card_price_item::table
                .filter(rate_card_price_item::dsl::price_band_id.eq_any(&band_ids))
                .order((
                    rate_card_price_item::dsl::price_band_id.asc(),
                    rate_card_price_item::dsl::meter.asc(),
                    rate_card_price_item::dsl::id.asc(),
                ))
                .select(RateCardPriceItemRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("load price items", source))?
        .into_iter()
        .map(|row| row.from_db())
        .collect::<Vec<_>>();
        let windows = diesel_async::RunQueryDsl::load::<RateCardTouWindowRowDb>(
            rate_card_tou_window::table
                .filter(rate_card_tou_window::dsl::version_id.eq(version_id))
                .order((
                    rate_card_tou_window::dsl::weekday.asc(),
                    rate_card_tou_window::dsl::start_minute.asc(),
                    rate_card_tou_window::dsl::end_minute.asc(),
                    rate_card_tou_window::dsl::id.asc(),
                ))
                .select(RateCardTouWindowRowDb::as_select()),
            &mut *$conn,
        )
        .await
        .map_err(|source| db_error("load TOU windows", source))?
        .into_iter()
        .map(|row| row.from_db())
        .collect::<Vec<_>>();
        config_from_rows($version.effective_from, bands, items, windows)?
    }};
}

macro_rules! insert_config_async {
    ($conn:expr, $version_id:expr, $config:expr, $now:expr) => {{
        let children = build_child_rows($version_id, $config, $now);
        for row in &children.bands {
            diesel_async::RunQueryDsl::execute(
                diesel::insert_into(rate_card_price_band::table)
                    .values(RateCardPriceBandRowDb::to_db(row)),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("insert price bands", source))?;
        }
        for row in &children.items {
            diesel_async::RunQueryDsl::execute(
                diesel::insert_into(rate_card_price_item::table)
                    .values(RateCardPriceItemRowDb::to_db(row)),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("insert price items", source))?;
        }
        for row in &children.windows {
            diesel_async::RunQueryDsl::execute(
                diesel::insert_into(rate_card_tou_window::table)
                    .values(RateCardTouWindowRowDb::to_db(row)),
                &mut *$conn,
            )
            .await
            .map_err(|source| db_error("insert TOU windows", source))?;
        }
    }};
}

fn db_error(operation: &'static str, source: diesel::result::Error) -> RateCardLifecycleError {
    RateCardLifecycleError::Database { operation, source }
}

fn is_unique_violation(error: &diesel::result::Error) -> bool {
    matches!(
        error,
        diesel::result::Error::DatabaseError(DatabaseErrorKind::UniqueViolation, _)
    )
}

fn ensure_draft_revision(
    draft: &RateCardVersionRow,
    expected: Revision,
) -> Result<(), RateCardLifecycleError> {
    if draft.revision != expected.get() {
        return Err(RateCardLifecycleError::RateCardRevisionConflict {
            target: RateCardRevisionTarget::Draft(draft.id),
            expected: expected.get(),
        });
    }
    Ok(())
}

fn ensure_binding_expectation(
    model_id: i64,
    current: Option<&(i64, i64, i64)>,
    expected: BindingExpectation,
) -> Result<(), RateCardLifecycleError> {
    let matches = match (expected, current) {
        (BindingExpectation::Unbound, None) => true,
        (BindingExpectation::Bound { revision }, Some((_, _, current_revision))) => {
            revision.get() == *current_revision
        }
        _ => false,
    };
    if matches {
        Ok(())
    } else {
        Err(RateCardLifecycleError::BindingConflict { model_id, expected })
    }
}

fn next_revision(value: i64) -> Result<i64, RateCardLifecycleError> {
    value
        .checked_add(1)
        .ok_or(RateCardLifecycleError::StateConflict {
            operation: "increment revision",
            reason: "revision exhausted",
        })
}

fn encode_card_state(state: CardState) -> &'static str {
    match state {
        CardState::Active => "ACTIVE",
        CardState::Archived => "ARCHIVED",
    }
}

fn encode_trigger(trigger: Option<ChargeTrigger>) -> Option<String> {
    trigger.map(|trigger| match trigger {
        ChargeTrigger::UpstreamSuccess => "UPSTREAM_SUCCESS".to_string(),
        ChargeTrigger::UpstreamDispatched => "UPSTREAM_DISPATCHED".to_string(),
    })
}

fn decode_trigger(value: Option<&str>) -> Result<Option<ChargeTrigger>, RateCardLifecycleError> {
    match value {
        None => Ok(None),
        Some("UPSTREAM_SUCCESS") => Ok(Some(ChargeTrigger::UpstreamSuccess)),
        Some("UPSTREAM_DISPATCHED") => Ok(Some(ChargeTrigger::UpstreamDispatched)),
        Some(_) => Err(RateCardLifecycleError::StateConflict {
            operation: "decode persisted configuration",
            reason: "unknown charge trigger",
        }),
    }
}

struct ConfigChildRows {
    bands: Vec<RateCardPriceBandRow>,
    items: Vec<RateCardPriceItemRow>,
    windows: Vec<RateCardTouWindowRow>,
}

fn build_child_rows(
    version_id: i64,
    config: &RateCardConfigCandidate,
    now: i64,
) -> ConfigChildRows {
    let mut bands = Vec::new();
    let mut items = Vec::new();
    for candidate in config.base.iter().chain(config.tiers.iter()) {
        let band_id = ID_GENERATOR.generate_id();
        bands.push(RateCardPriceBandRow {
            id: band_id,
            version_id,
            min_total_input_tokens: candidate.min_total_input_tokens,
            created_at: now,
            updated_at: now,
        });
        items.extend(candidate.items.iter().map(|item| RateCardPriceItemRow {
            id: ID_GENERATOR.generate_id(),
            price_band_id: band_id,
            meter: item.meter.as_str().to_string(),
            amount_picos: item.amount_picos,
            pricing_quantity: item.pricing_quantity,
            charge_trigger: encode_trigger(item.charge_trigger),
            created_at: now,
            updated_at: now,
        }));
    }
    let windows = config
        .tou_windows
        .iter()
        .map(|window| RateCardTouWindowRow {
            id: ID_GENERATOR.generate_id(),
            version_id,
            weekday: window.weekday,
            start_minute: window.start_minute,
            end_minute: window.end_minute,
            multiplier_ppm: window.multiplier_ppm,
            created_at: now,
            updated_at: now,
        })
        .collect();
    ConfigChildRows {
        bands,
        items,
        windows,
    }
}

fn config_from_rows(
    effective_from: Option<i64>,
    bands: Vec<RateCardPriceBandRow>,
    items: Vec<RateCardPriceItemRow>,
    windows: Vec<RateCardTouWindowRow>,
) -> Result<RateCardConfigCandidate, RateCardLifecycleError> {
    let mut items_by_band = BTreeMap::<i64, Vec<_>>::new();
    for item in items {
        let meter = UsageMeter::from_str(&item.meter).map_err(|_| {
            RateCardLifecycleError::StateConflict {
                operation: "decode persisted configuration",
                reason: "unknown usage meter",
            }
        })?;
        items_by_band.entry(item.price_band_id).or_default().push(
            crate::cost::rate_card::PriceItemCandidate {
                meter,
                amount_picos: item.amount_picos,
                pricing_quantity: item.pricing_quantity,
                charge_trigger: decode_trigger(item.charge_trigger.as_deref())?,
            },
        );
    }
    let mut base = None;
    let mut tiers = Vec::new();
    for band in bands {
        let candidate = crate::cost::rate_card::PriceBandCandidate {
            min_total_input_tokens: band.min_total_input_tokens,
            items: items_by_band.remove(&band.id).unwrap_or_default(),
        };
        if band.min_total_input_tokens == 0 {
            base = Some(candidate);
        } else {
            tiers.push(candidate);
        }
    }
    Ok(RateCardConfigCandidate {
        effective_from,
        base,
        tiers,
        tou_windows: windows
            .into_iter()
            .map(|window| crate::cost::rate_card::TouWindowCandidate {
                weekday: window.weekday,
                start_minute: window.start_minute,
                end_minute: window.end_minute,
                multiplier_ppm: window.multiplier_ppm,
            })
            .collect(),
    })
}

fn receipt(
    rate_card_id: i64,
    card_revision: i64,
    version_id: Option<i64>,
    version_revision: Option<i64>,
    effective_from: Option<i64>,
) -> RateCardWriteReceipt {
    RateCardWriteReceipt {
        rate_card_id,
        card_revision,
        version_id,
        version_revision,
        effective_from,
    }
}

impl RateCardLifecycleRepository {
    pub async fn create_empty(
        database: &DatabaseRuntime,
        input: CreateEmptyRateCardInput,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let card = RateCardRow {
                                id: input.rate_card_id,
                                name: input.metadata.name().to_string(),
                                name_key: input.metadata.name_key().to_string(),
                                description: input.metadata.description().map(str::to_string),
                                model_kind: input.model_kind,
                                currency_code: input.currency.as_str().to_string(),
                                state: "ACTIVE".to_string(),
                                revision: 0,
                                created_at: input.created_at,
                                updated_at: input.created_at,
                            };
                            let draft = RateCardVersionRow {
                                id: input.draft_version_id,
                                rate_card_id: input.rate_card_id,
                                version_number: 1,
                                state: "DRAFT".to_string(),
                                revision: 0,
                                effective_from: None,
                                created_at: input.created_at,
                                updated_at: input.created_at,
                            };
                            let inserted = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card::table)
                                    .values(RateCardRowDb::to_db(&card)),
                                &mut *conn,
                            )
                            .await;
                            match inserted {
                                Ok(1) => {}
                                Ok(_) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "create card",
                                        reason: "card insert did not affect one row",
                                    });
                                }
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::NameConflict);
                                }
                                Err(source) => return Err(db_error("insert card", source)),
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card_version::table)
                                    .values(RateCardVersionRowDb::to_db(&draft)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert initial draft", source))?;
                            Ok(receipt(
                                input.rate_card_id,
                                0,
                                Some(input.draft_version_id),
                                Some(0),
                                None,
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn update_metadata(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_card_revision: Revision,
        metadata: ValidatedCardMetadata,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let new_revision = next_revision(expected_card_revision.get())?;
                            let now = Utc::now().timestamp_millis().max(0);
                            let result = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card::table
                                        .filter(rate_card::dsl::id.eq(rate_card_id))
                                        .filter(
                                            rate_card::dsl::revision
                                                .eq(expected_card_revision.get()),
                                        )
                                        .filter(rate_card::dsl::state.eq("ACTIVE")),
                                )
                                .set((
                                    rate_card::dsl::name.eq(metadata.name()),
                                    rate_card::dsl::name_key.eq(metadata.name_key()),
                                    rate_card::dsl::description.eq(metadata.description()),
                                    rate_card::dsl::revision.eq(new_revision),
                                    rate_card::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await;
                            let affected = match result {
                                Ok(affected) => affected,
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::NameConflict);
                                }
                                Err(source) => {
                                    return Err(db_error("update card metadata", source));
                                }
                            };
                            if affected != 1 {
                                let card = load_card_async!(conn, rate_card_id);
                                if card.revision != expected_card_revision.get() {
                                    return Err(RateCardLifecycleError::RateCardRevisionConflict {
                                        target: RateCardRevisionTarget::Card(rate_card_id),
                                        expected: expected_card_revision.get(),
                                    });
                                }
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "update metadata",
                                    reason: "card is archived",
                                });
                            }
                            Ok(receipt(rate_card_id, new_revision, None, None, None))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn set_archived(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_card_revision: Revision,
        archived: bool,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        let operation = if archived { "archive" } else { "restore" };
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            let (card, new_revision) = claim_card_revision_async!(
                                conn,
                                rate_card_id,
                                expected_card_revision,
                                now,
                                operation
                            );
                            let expected_state = if archived { "ACTIVE" } else { "ARCHIVED" };
                            if card.state != expected_state {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation,
                                    reason: if archived {
                                        "card is already archived"
                                    } else {
                                        "card is already active"
                                    },
                                });
                            }
                            if archived {
                                let has_draft = diesel_async::RunQueryDsl::first::<i64>(
                                    rate_card_version::table
                                        .filter(
                                            rate_card_version::dsl::rate_card_id.eq(rate_card_id),
                                        )
                                        .filter(rate_card_version::dsl::state.eq("DRAFT"))
                                        .select(rate_card_version::dsl::id),
                                    &mut *conn,
                                )
                                .await
                                .optional()
                                .map_err(|source| db_error("check draft before archive", source))?
                                .is_some();
                                if has_draft {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation,
                                        reason: "card still has a draft",
                                    });
                                }
                            }
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card::table
                                        .filter(rate_card::dsl::id.eq(rate_card_id))
                                        .filter(rate_card::dsl::revision.eq(new_revision))
                                        .filter(rate_card::dsl::state.eq(expected_state)),
                                )
                                .set(rate_card::dsl::state.eq(
                                    encode_card_state(if archived {
                                        CardState::Archived
                                    } else {
                                        CardState::Active
                                    }),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error(operation, source))?;
                            if affected != 1 {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation,
                                    reason: "card state changed unexpectedly while locked",
                                });
                            }
                            Ok(receipt(rate_card_id, new_revision, None, None, None))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn replace_draft(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_draft_revision: Revision,
        candidate: RateCardConfigCandidate,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let card = lock_card_async!(
                                conn,
                                rate_card_id,
                                "lock card for draft replacement"
                            );
                            if card.state != "ACTIVE" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "replace draft",
                                    reason: "card is archived",
                                });
                            }
                            let new_revision = next_revision(expected_draft_revision.get())?;
                            let now = Utc::now().timestamp_millis().max(0);
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card_version::table
                                        .filter(
                                            rate_card_version::dsl::rate_card_id.eq(rate_card_id),
                                        )
                                        .filter(
                                            rate_card_version::dsl::revision
                                                .eq(expected_draft_revision.get()),
                                        )
                                        .filter(rate_card_version::dsl::state.eq("DRAFT")),
                                )
                                .set((
                                    rate_card_version::dsl::effective_from
                                        .eq(candidate.effective_from),
                                    rate_card_version::dsl::revision.eq(new_revision),
                                    rate_card_version::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("condition draft replacement", source))?;
                            if affected != 1 {
                                let draft = load_draft_async!(conn, rate_card_id);
                                return Err(RateCardLifecycleError::RateCardRevisionConflict {
                                    target: RateCardRevisionTarget::Draft(draft.id),
                                    expected: expected_draft_revision.get(),
                                });
                            }
                            let draft = load_draft_async!(conn, rate_card_id);
                            let validated =
                                ValidatedDraftConfig::try_new(card.model_kind, candidate)?;
                            let candidate = validated.into_config();
                            diesel_async::RunQueryDsl::execute(
                                diesel::delete(
                                    rate_card_price_band::table
                                        .filter(rate_card_price_band::dsl::version_id.eq(draft.id)),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("clear draft price bands", source))?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::delete(
                                    rate_card_tou_window::table
                                        .filter(rate_card_tou_window::dsl::version_id.eq(draft.id)),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("clear draft TOU windows", source))?;
                            insert_config_async!(conn, draft.id, &candidate, now);
                            Ok(receipt(
                                rate_card_id,
                                card.revision,
                                Some(draft.id),
                                Some(new_revision),
                                candidate.effective_from,
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn create_draft_from_version(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        source_version_id: i64,
        new_draft_version_id: i64,
        expected_card_revision: Revision,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            let (card, new_card_revision) = claim_card_revision_async!(
                                conn,
                                rate_card_id,
                                expected_card_revision,
                                now,
                                "condition draft creation"
                            );
                            if card.state != "ACTIVE" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "create draft",
                                    reason: "card is archived",
                                });
                            }
                            let existing_draft = diesel_async::RunQueryDsl::first::<i64>(
                                rate_card_version::table
                                    .filter(rate_card_version::dsl::rate_card_id.eq(rate_card_id))
                                    .filter(rate_card_version::dsl::state.eq("DRAFT"))
                                    .select(rate_card_version::dsl::id),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("check existing draft", source))?;
                            if existing_draft.is_some() {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "create draft",
                                    reason: "card already has a draft",
                                });
                            }
                            let source = load_version_async!(conn, source_version_id);
                            if source.rate_card_id != rate_card_id {
                                return Err(RateCardLifecycleError::NotFound(
                                    RateCardMissingTarget::Version(source_version_id),
                                ));
                            }
                            if !matches!(source.state.as_str(), "PUBLISHED" | "CANCELLED") {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "create draft",
                                    reason: "source version is not immutable history",
                                });
                            }
                            let config = load_config_async!(conn, source);
                            let config = ValidatedDraftConfig::try_new(card.model_kind, config)?
                                .into_config();
                            let max_version_number =
                                diesel_async::RunQueryDsl::first::<Option<i64>>(
                                    rate_card_version::table
                                        .filter(
                                            rate_card_version::dsl::rate_card_id.eq(rate_card_id),
                                        )
                                        .select(diesel::dsl::max(
                                            rate_card_version::dsl::version_number,
                                        )),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("load maximum version number", source))?
                                .unwrap_or(0);
                            let revision_sequence = new_card_revision.checked_add(1).ok_or(
                                RateCardLifecycleError::StateConflict {
                                    operation: "create draft",
                                    reason: "version number exhausted",
                                },
                            )?;
                            let next_persisted = max_version_number.checked_add(1).ok_or(
                                RateCardLifecycleError::StateConflict {
                                    operation: "create draft",
                                    reason: "version number exhausted",
                                },
                            )?;
                            let version_number = revision_sequence.max(next_persisted);
                            let draft = RateCardVersionRow {
                                id: new_draft_version_id,
                                rate_card_id,
                                version_number,
                                state: "DRAFT".to_string(),
                                revision: 0,
                                effective_from: config.effective_from,
                                created_at: now,
                                updated_at: now,
                            };
                            let insert = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card_version::table)
                                    .values(RateCardVersionRowDb::to_db(&draft)),
                                &mut *conn,
                            )
                            .await;
                            match insert {
                                Ok(1) => {}
                                Ok(_) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "create draft",
                                        reason: "draft insert did not affect one row",
                                    });
                                }
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "create draft",
                                        reason: "card already has a draft or version number",
                                    });
                                }
                                Err(source) => {
                                    return Err(db_error("insert draft", source));
                                }
                            }
                            insert_config_async!(conn, new_draft_version_id, &config, now);
                            Ok(receipt(
                                rate_card_id,
                                new_card_revision,
                                Some(new_draft_version_id),
                                Some(0),
                                config.effective_from,
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn discard_draft(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_card_revision: Revision,
        expected_draft_revision: Revision,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            let (card, new_card_revision) = claim_card_revision_async!(
                                conn,
                                rate_card_id,
                                expected_card_revision,
                                now,
                                "condition draft discard"
                            );
                            if card.state != "ACTIVE" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "discard draft",
                                    reason: "card is archived",
                                });
                            }
                            let draft = load_draft_async!(conn, rate_card_id);
                            ensure_draft_revision(&draft, expected_draft_revision)?;
                            let deleted = diesel_async::RunQueryDsl::execute(
                                diesel::delete(
                                    rate_card_version::table
                                        .filter(rate_card_version::dsl::id.eq(draft.id))
                                        .filter(rate_card_version::dsl::revision.eq(draft.revision))
                                        .filter(rate_card_version::dsl::state.eq("DRAFT")),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("delete draft", source))?;
                            if deleted != 1 {
                                return Err(RateCardLifecycleError::RateCardRevisionConflict {
                                    target: RateCardRevisionTarget::Draft(draft.id),
                                    expected: draft.revision,
                                });
                            }
                            Ok(receipt(
                                rate_card_id,
                                new_card_revision,
                                Some(draft.id),
                                None,
                                None,
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn publish_draft(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_card_revision: Revision,
        expected_draft_revision: Revision,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            let (card, new_card_revision) = claim_card_revision_async!(
                                conn,
                                rate_card_id,
                                expected_card_revision,
                                now,
                                "condition draft publish"
                            );
                            if card.state != "ACTIVE" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "publish draft",
                                    reason: "card is archived",
                                });
                            }
                            let draft = load_draft_async!(conn, rate_card_id);
                            ensure_draft_revision(&draft, expected_draft_revision)?;
                            let mut config = load_config_async!(conn, draft);
                            let effective_from = match config.effective_from {
                                None => now,
                                Some(effective_from) if effective_from > now => effective_from,
                                Some(_) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "publish draft",
                                        reason: "explicit effective time is not in the future",
                                    });
                                }
                            };
                            config.effective_from = Some(effective_from);
                            ValidatedPublishedConfig::try_new(card.model_kind, config)?;
                            let duplicate = diesel_async::RunQueryDsl::first::<i64>(
                                rate_card_version::table
                                    .filter(rate_card_version::dsl::rate_card_id.eq(rate_card_id))
                                    .filter(rate_card_version::dsl::state.eq("PUBLISHED"))
                                    .filter(
                                        rate_card_version::dsl::effective_from.eq(effective_from),
                                    )
                                    .select(rate_card_version::dsl::id),
                                &mut *conn,
                            )
                            .await
                            .optional()
                            .map_err(|source| db_error("check effective time", source))?;
                            if duplicate.is_some() {
                                return Err(RateCardLifecycleError::TimelineConflict);
                            }
                            let new_version_revision = next_revision(draft.revision)?;
                            let result = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card_version::table
                                        .filter(rate_card_version::dsl::id.eq(draft.id))
                                        .filter(rate_card_version::dsl::revision.eq(draft.revision))
                                        .filter(rate_card_version::dsl::state.eq("DRAFT")),
                                )
                                .set((
                                    rate_card_version::dsl::state.eq("PUBLISHED"),
                                    rate_card_version::dsl::revision.eq(new_version_revision),
                                    rate_card_version::dsl::effective_from.eq(effective_from),
                                    rate_card_version::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await;
                            let affected = match result {
                                Ok(affected) => affected,
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::TimelineConflict);
                                }
                                Err(source) => {
                                    return Err(db_error("publish draft", source));
                                }
                            };
                            if affected != 1 {
                                return Err(RateCardLifecycleError::RateCardRevisionConflict {
                                    target: RateCardRevisionTarget::Draft(draft.id),
                                    expected: draft.revision,
                                });
                            }
                            Ok(receipt(
                                rate_card_id,
                                new_card_revision,
                                Some(draft.id),
                                Some(new_version_revision),
                                Some(effective_from),
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn cancel_future_version(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        version_id: i64,
        expected_card_revision: Revision,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        Self::cancel_future_version_at(
            database,
            rate_card_id,
            version_id,
            expected_card_revision,
            Utc::now().timestamp_millis().max(0),
        )
        .await
    }

    async fn cancel_future_version_at(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        version_id: i64,
        expected_card_revision: Revision,
        now: i64,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let (_card, new_card_revision) = claim_card_revision_async!(
                                conn,
                                rate_card_id,
                                expected_card_revision,
                                now,
                                "condition version cancel"
                            );
                            let version = load_version_async!(conn, version_id);
                            if version.rate_card_id != rate_card_id {
                                return Err(RateCardLifecycleError::NotFound(
                                    RateCardMissingTarget::Version(version_id),
                                ));
                            }
                            if version.state != "PUBLISHED" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "cancel version",
                                    reason: "version is not published",
                                });
                            }
                            if !version.effective_from.is_some_and(|at| at > now) {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "cancel version",
                                    reason: "version is already effective",
                                });
                            }
                            let new_version_revision = next_revision(version.revision)?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card_version::table
                                        .filter(rate_card_version::dsl::id.eq(version_id))
                                        .filter(
                                            rate_card_version::dsl::revision.eq(version.revision),
                                        )
                                        .filter(rate_card_version::dsl::state.eq("PUBLISHED"))
                                        .filter(rate_card_version::dsl::effective_from.gt(now)),
                                )
                                .set((
                                    rate_card_version::dsl::state.eq("CANCELLED"),
                                    rate_card_version::dsl::revision.eq(new_version_revision),
                                    rate_card_version::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("cancel future version", source))?;
                            if affected != 1 {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "cancel version",
                                    reason: "version became effective or changed concurrently",
                                });
                            }
                            Ok(receipt(
                                rate_card_id,
                                new_card_revision,
                                Some(version_id),
                                Some(new_version_revision),
                                version.effective_from,
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn copy_version_to_new_card(
        database: &DatabaseRuntime,
        input: CopyRateCardInput,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            if let Some(expected) = input.expected_source_draft_revision {
                                let locked = diesel_async::RunQueryDsl::execute(
                                    diesel::update(
                                        rate_card_version::table
                                            .filter(
                                                rate_card_version::dsl::id
                                                    .eq(input.source_version_id),
                                            )
                                            .filter(
                                                rate_card_version::dsl::revision.eq(expected.get()),
                                            )
                                            .filter(rate_card_version::dsl::state.eq("DRAFT")),
                                    )
                                    .set(rate_card_version::dsl::revision.eq(expected.get())),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("lock source draft", source))?;
                                if locked != 1 {
                                    let source =
                                        load_version_async!(conn, input.source_version_id);
                                    if source.state == "DRAFT" {
                                        return Err(
                                            RateCardLifecycleError::RateCardRevisionConflict {
                                                target: RateCardRevisionTarget::Draft(source.id),
                                                expected: expected.get(),
                                            },
                                        );
                                    }
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "copy version",
                                        reason: "immutable source does not accept a draft revision",
                                    });
                                }
                            }
                            let source_version =
                                load_version_async!(conn, input.source_version_id);
                            let source_card =
                                load_card_async!(conn, source_version.rate_card_id);
                            match source_version.state.as_str() {
                                "DRAFT" => {
                                    input.expected_source_draft_revision.ok_or(
                                        RateCardLifecycleError::StateConflict {
                                            operation: "copy version",
                                            reason: "source draft revision is required",
                                        },
                                    )?;
                                }
                                "PUBLISHED" | "CANCELLED" => {
                                    if input.expected_source_draft_revision.is_some() {
                                        return Err(RateCardLifecycleError::StateConflict {
                                            operation: "copy version",
                                            reason: "immutable source does not accept a draft revision",
                                        });
                                    }
                                }
                                _ => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "copy version",
                                        reason: "source version state is invalid",
                                    });
                                }
                            }
                            let mut config = load_config_async!(conn, source_version);
                            config.effective_from = None;
                            let config = ValidatedDraftConfig::try_new(
                                source_card.model_kind,
                                config,
                            )?
                            .into_config();
                            let now = Utc::now().timestamp_millis().max(0);
                            let card = RateCardRow {
                                id: input.target_rate_card_id,
                                name: input.metadata.name().to_string(),
                                name_key: input.metadata.name_key().to_string(),
                                description: input.metadata.description().map(str::to_string),
                                model_kind: source_card.model_kind,
                                currency_code: source_card.currency_code,
                                state: "ACTIVE".to_string(),
                                revision: 0,
                                created_at: now,
                                updated_at: now,
                            };
                            let draft = RateCardVersionRow {
                                id: input.target_draft_version_id,
                                rate_card_id: input.target_rate_card_id,
                                version_number: 1,
                                state: "DRAFT".to_string(),
                                revision: 0,
                                effective_from: None,
                                created_at: now,
                                updated_at: now,
                            };
                            let insert = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card::table)
                                    .values(RateCardRowDb::to_db(&card)),
                                &mut *conn,
                            )
                            .await;
                            match insert {
                                Ok(1) => {}
                                Ok(_) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "copy version",
                                        reason: "target card insert did not affect one row",
                                    });
                                }
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::NameConflict);
                                }
                                Err(source) => {
                                    return Err(db_error("insert copied card", source));
                                }
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card_version::table)
                                    .values(RateCardVersionRowDb::to_db(&draft)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert copied draft", source))?;
                            insert_config_async!(
                                conn,
                                input.target_draft_version_id,
                                &config,
                                now
                            );
                            Ok(receipt(
                                input.target_rate_card_id,
                                0,
                                Some(input.target_draft_version_id),
                                Some(0),
                                None,
                            ))
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn set_model_binding(
        database: &DatabaseRuntime,
        input: SetModelRateCardBindingInput,
    ) -> Result<ModelRateCardBindingWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            lock_model_binding_owner_async!(conn, input.model_id);
                            let model_kind = load_model_kind_async!(conn, input.model_id);
                            let current = load_binding_async!(conn, input.model_id);
                            ensure_binding_expectation(
                                input.model_id,
                                current.as_ref(),
                                input.expected_binding,
                            )?;
                            let card = lock_card_async!(
                                conn,
                                input.rate_card_id,
                                "lock Rate Card for binding"
                            );
                            if card.state != "ACTIVE" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "bind Model",
                                    reason: "Rate Card is archived",
                                });
                            }
                            if card.model_kind != model_kind {
                                return Err(RateCardLifecycleError::ModelKindMismatch {
                                    model_id: input.model_id,
                                    rate_card_id: input.rate_card_id,
                                });
                            }
                            let no_effective_version = ensure_current_version_async!(
                                conn,
                                input.rate_card_id,
                                now,
                                input.allow_no_effective_version
                            );
                            let (previous_rate_card_id, binding_revision, binding_changed) =
                                write_binding_async!(
                                    conn,
                                    input.model_id,
                                    input.rate_card_id,
                                    current,
                                    input.expected_binding,
                                    now
                                );
                            Ok(ModelRateCardBindingWriteReceipt {
                                model_id: input.model_id,
                                previous_rate_card_id,
                                rate_card_id: Some(input.rate_card_id),
                                binding_revision,
                                binding_changed,
                                no_effective_version_warning: no_effective_version,
                                card_receipt: None,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn unbind_model(
        database: &DatabaseRuntime,
        input: UnbindModelRateCardInput,
    ) -> Result<ModelRateCardBindingWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            lock_model_binding_owner_async!(conn, input.model_id);
                            let _ = load_model_kind_async!(conn, input.model_id);
                            let current = load_binding_async!(conn, input.model_id);
                            ensure_binding_expectation(
                                input.model_id,
                                current.as_ref(),
                                input.expected_binding,
                            )?;
                            let previous_rate_card_id =
                                current.as_ref().map(|(_, card_id, _)| *card_id);
                            let binding_changed = if let Some((_, _, current_revision)) = current {
                                let deleted = diesel_async::RunQueryDsl::execute(
                                    diesel::delete(
                                        model_rate_card_binding::table
                                            .filter(
                                                model_rate_card_binding::dsl::model_id
                                                    .eq(input.model_id),
                                            )
                                            .filter(
                                                model_rate_card_binding::dsl::revision
                                                    .eq(current_revision),
                                            ),
                                    ),
                                    &mut *conn,
                                )
                                .await
                                .map_err(|source| db_error("unbind Model", source))?;
                                if deleted != 1 {
                                    return Err(RateCardLifecycleError::BindingConflict {
                                        model_id: input.model_id,
                                        expected: input.expected_binding,
                                    });
                                }
                                true
                            } else {
                                false
                            };
                            Ok(ModelRateCardBindingWriteReceipt {
                                model_id: input.model_id,
                                previous_rate_card_id,
                                rate_card_id: None,
                                binding_revision: None,
                                binding_changed,
                                no_effective_version_warning: false,
                                card_receipt: None,
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn quick_create_published_and_bind(
        database: &DatabaseRuntime,
        input: QuickCreatePublishedRateCardAndBindInput,
    ) -> Result<ModelRateCardBindingWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            lock_model_binding_owner_async!(conn, input.model_id);
                            let model_kind = load_model_kind_async!(conn, input.model_id);
                            if model_kind != crate::schema::enum_def::ModelKind::Chat {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "quick create and bind",
                                    reason: "quick create only supports CHAT Models",
                                });
                            }
                            let current = load_binding_async!(conn, input.model_id);
                            ensure_binding_expectation(
                                input.model_id,
                                current.as_ref(),
                                input.expected_binding,
                            )?;
                            let mut config = input.config;
                            config.effective_from = Some(now);
                            let config =
                                ValidatedPublishedConfig::try_new(model_kind, config)?.into_config();
                            let card = RateCardRow {
                                id: input.rate_card_id,
                                name: input.metadata.name().to_string(),
                                name_key: input.metadata.name_key().to_string(),
                                description: input.metadata.description().map(str::to_string),
                                model_kind,
                                currency_code: input.currency.as_str().to_string(),
                                state: "ACTIVE".to_string(),
                                revision: 1,
                                created_at: now,
                                updated_at: now,
                            };
                            let version = RateCardVersionRow {
                                id: input.version_id,
                                rate_card_id: input.rate_card_id,
                                version_number: 1,
                                state: "PUBLISHED".to_string(),
                                revision: 1,
                                effective_from: Some(now),
                                created_at: now,
                                updated_at: now,
                            };
                            let inserted = diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card::table)
                                    .values(RateCardRowDb::to_db(&card)),
                                &mut *conn,
                            )
                            .await;
                            match inserted {
                                Ok(1) => {}
                                Ok(_) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "quick create and bind",
                                        reason: "card insert did not affect one row",
                                    });
                                }
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::NameConflict);
                                }
                                Err(source) => {
                                    return Err(db_error("insert quick Rate Card", source));
                                }
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card_version::table)
                                    .values(RateCardVersionRowDb::to_db(&version)),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("insert quick Published Version", source))?;
                            insert_config_async!(conn, input.version_id, &config, now);
                            let (previous_rate_card_id, binding_revision, binding_changed) =
                                write_binding_async!(
                                    conn,
                                    input.model_id,
                                    input.rate_card_id,
                                    current,
                                    input.expected_binding,
                                    now
                                );
                            Ok(ModelRateCardBindingWriteReceipt {
                                model_id: input.model_id,
                                previous_rate_card_id,
                                rate_card_id: Some(input.rate_card_id),
                                binding_revision,
                                binding_changed,
                                no_effective_version_warning: false,
                                card_receipt: Some(receipt(
                                    input.rate_card_id,
                                    1,
                                    Some(input.version_id),
                                    Some(1),
                                    Some(now),
                                )),
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn publish_draft_and_bind(
        database: &DatabaseRuntime,
        input: PublishDraftAndBindInput,
    ) -> Result<ModelRateCardBindingWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let now = Utc::now().timestamp_millis().max(0);
                            lock_model_binding_owner_async!(conn, input.model_id);
                            let model_kind = load_model_kind_async!(conn, input.model_id);
                            let current = load_binding_async!(conn, input.model_id);
                            ensure_binding_expectation(
                                input.model_id,
                                current.as_ref(),
                                input.expected_binding,
                            )?;
                            let (card, new_card_revision) = claim_card_revision_async!(
                                conn,
                                input.rate_card_id,
                                input.expected_card_revision,
                                now,
                                "condition atomic publish and bind"
                            );
                            if card.state != "ACTIVE" {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "publish and bind",
                                    reason: "Rate Card is archived",
                                });
                            }
                            if card.model_kind != model_kind {
                                return Err(RateCardLifecycleError::ModelKindMismatch {
                                    model_id: input.model_id,
                                    rate_card_id: input.rate_card_id,
                                });
                            }
                            let draft = load_draft_async!(conn, input.rate_card_id);
                            ensure_draft_revision(&draft, input.expected_draft_revision)?;
                            let mut config = load_config_async!(conn, draft);
                            config.effective_from = Some(now);
                            ValidatedPublishedConfig::try_new(card.model_kind, config)?;
                            let new_version_revision = next_revision(draft.revision)?;
                            let updated = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card_version::table
                                        .filter(rate_card_version::dsl::id.eq(draft.id))
                                        .filter(
                                            rate_card_version::dsl::revision.eq(draft.revision),
                                        )
                                        .filter(rate_card_version::dsl::state.eq("DRAFT")),
                                )
                                .set((
                                    rate_card_version::dsl::state.eq("PUBLISHED"),
                                    rate_card_version::dsl::revision.eq(new_version_revision),
                                    rate_card_version::dsl::effective_from.eq(now),
                                    rate_card_version::dsl::updated_at.eq(now),
                                )),
                                &mut *conn,
                            )
                            .await;
                            let updated = match updated {
                                Ok(updated) => updated,
                                Err(source) if is_unique_violation(&source) => {
                                    return Err(RateCardLifecycleError::TimelineConflict);
                                }
                                Err(source) => {
                                    return Err(db_error("publish Draft for binding", source));
                                }
                            };
                            if updated != 1 {
                                return Err(RateCardLifecycleError::RateCardRevisionConflict {
                                    target: RateCardRevisionTarget::Draft(draft.id),
                                    expected: draft.revision,
                                });
                            }
                            let (previous_rate_card_id, binding_revision, binding_changed) =
                                write_binding_async!(
                                    conn,
                                    input.model_id,
                                    input.rate_card_id,
                                    current,
                                    input.expected_binding,
                                    now
                                );
                            Ok(ModelRateCardBindingWriteReceipt {
                                model_id: input.model_id,
                                previous_rate_card_id,
                                rate_card_id: Some(input.rate_card_id),
                                binding_revision,
                                binding_changed,
                                no_effective_version_warning: false,
                                card_receipt: Some(receipt(
                                    input.rate_card_id,
                                    new_card_revision,
                                    Some(draft.id),
                                    Some(new_version_revision),
                                    Some(now),
                                )),
                            })
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn delete_never_published_card(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_card_revision: Revision,
    ) -> Result<RateCardWriteReceipt, RateCardLifecycleError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let card = lock_card_revision_async!(
                                conn,
                                rate_card_id,
                                expected_card_revision,
                                "lock card for delete"
                            );
                            let history_count = diesel_async::RunQueryDsl::get_result::<i64>(
                                rate_card_version::table
                                    .filter(rate_card_version::dsl::rate_card_id.eq(rate_card_id))
                                    .filter(rate_card_version::dsl::state.ne("DRAFT"))
                                    .count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("check card history", source))?;
                            if history_count != 0 {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "delete card",
                                    reason: "card has published or cancelled history",
                                });
                            }
                            let binding_count = diesel_async::RunQueryDsl::get_result::<i64>(
                                model_rate_card_binding::table
                                    .filter(
                                        model_rate_card_binding::dsl::rate_card_id.eq(rate_card_id),
                                    )
                                    .count(),
                                &mut *conn,
                            )
                            .await
                            .map_err(|source| db_error("check card bindings", source))?;
                            if binding_count != 0 {
                                return Err(RateCardLifecycleError::StateConflict {
                                    operation: "delete card",
                                    reason: "card is bound to a model",
                                });
                            }
                            let deleted = diesel_async::RunQueryDsl::execute(
                                diesel::delete(
                                    rate_card::table
                                        .filter(rate_card::dsl::id.eq(rate_card_id))
                                        .filter(
                                            rate_card::dsl::revision
                                                .eq(expected_card_revision.get()),
                                        ),
                                ),
                                &mut *conn,
                            )
                            .await;
                            let deleted = match deleted {
                                Ok(deleted) => deleted,
                                Err(diesel::result::Error::DatabaseError(
                                    DatabaseErrorKind::ForeignKeyViolation,
                                    _,
                                )) => {
                                    return Err(RateCardLifecycleError::StateConflict {
                                        operation: "delete card",
                                        reason: "card acquired a dependent record concurrently",
                                    });
                                }
                                Err(source) => return Err(db_error("delete card", source)),
                            };
                            if deleted != 1 {
                                return Err(RateCardLifecycleError::RateCardRevisionConflict {
                                    target: RateCardRevisionTarget::Card(rate_card_id),
                                    expected: expected_card_revision.get(),
                                });
                            }
                            Ok(receipt(rate_card_id, card.revision, None, None, None))
                        })
                        .await
                    })
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cost::rate_card::{
            CurrencyCode, PriceBandCandidate, PriceItemCandidate, TouWindowCandidate,
            validate_card_metadata,
        },
        database::{
            TestDatabase,
            rate_card::{CreateEmptyRateCardInput, RateCardRepository},
        },
        schema::enum_def::ModelKind,
    };

    const POSTGRES_URL_ENV: &str = "CYDER_TEST_POSTGRES_URL";
    const POSTGRES_DATABASE: &str = "cyder_r73_migration_test";
    const POSTGRES_USER: &str = "postgres";

    fn revision(value: i64) -> Revision {
        Revision::new(value).unwrap()
    }

    fn config(effective_from: Option<i64>, amount_picos: i64) -> RateCardConfigCandidate {
        RateCardConfigCandidate {
            effective_from,
            base: Some(PriceBandCandidate {
                min_total_input_tokens: 0,
                items: vec![PriceItemCandidate {
                    meter: UsageMeter::TokenUncachedInput,
                    amount_picos,
                    pricing_quantity: 1_000,
                    charge_trigger: None,
                }],
            }),
            tiers: vec![PriceBandCandidate {
                min_total_input_tokens: 10_000,
                items: vec![PriceItemCandidate {
                    meter: UsageMeter::TokenUncachedInput,
                    amount_picos: amount_picos / 2,
                    pricing_quantity: 1_000,
                    charge_trigger: None,
                }],
            }],
            tou_windows: vec![TouWindowCandidate {
                weekday: 1,
                start_minute: 60,
                end_minute: 120,
                multiplier_ppm: 2_000_000,
            }],
        }
    }

    fn empty_input(card_id: i64, draft_id: i64, name: &str) -> CreateEmptyRateCardInput {
        empty_input_for_kind(card_id, draft_id, name, ModelKind::Embedding)
    }

    fn empty_input_for_kind(
        card_id: i64,
        draft_id: i64,
        name: &str,
        model_kind: ModelKind,
    ) -> CreateEmptyRateCardInput {
        CreateEmptyRateCardInput {
            rate_card_id: card_id,
            draft_version_id: draft_id,
            metadata: validate_card_metadata(name, Some(format!("{name} description"))).unwrap(),
            model_kind,
            currency: CurrencyCode::parse("USD").unwrap(),
            created_at: 1,
        }
    }

    fn chat_config(effective_from: Option<i64>, amount_picos: i64) -> RateCardConfigCandidate {
        RateCardConfigCandidate {
            effective_from,
            base: Some(PriceBandCandidate {
                min_total_input_tokens: 0,
                items: vec![
                    PriceItemCandidate {
                        meter: UsageMeter::TokenUncachedInput,
                        amount_picos,
                        pricing_quantity: 1_000_000,
                        charge_trigger: None,
                    },
                    PriceItemCandidate {
                        meter: UsageMeter::TokenOutput,
                        amount_picos: amount_picos * 2,
                        pricing_quantity: 1_000_000,
                        charge_trigger: None,
                    },
                ],
            }),
            tiers: Vec::new(),
            tou_windows: Vec::new(),
        }
    }

    async fn create_card(database: &TestDatabase, card_id: i64, draft_id: i64, name: &str) {
        RateCardRepository::create_empty(
            database.runtime().as_ref(),
            empty_input(card_id, draft_id, name),
        )
        .await
        .unwrap();
    }

    async fn create_card_for_kind(
        database: &TestDatabase,
        card_id: i64,
        draft_id: i64,
        name: &str,
        model_kind: ModelKind,
    ) {
        RateCardRepository::create_empty(
            database.runtime().as_ref(),
            empty_input_for_kind(card_id, draft_id, name, model_kind),
        )
        .await
        .unwrap();
    }

    async fn create_published_card_for_race(
        database: &TestDatabase,
        card_id: i64,
        draft_id: i64,
        name: &str,
        effective_from: Option<i64>,
    ) {
        create_card(database, card_id, draft_id, name).await;
        RateCardLifecycleRepository::replace_draft(
            database.runtime().as_ref(),
            card_id,
            revision(0),
            config(effective_from, 100),
        )
        .await
        .unwrap();
        RateCardLifecycleRepository::publish_draft(
            database.runtime().as_ref(),
            card_id,
            revision(0),
            revision(1),
        )
        .await
        .unwrap();
    }

    async fn load(
        database: &TestDatabase,
        card_id: i64,
    ) -> crate::database::rate_card::RateCardAggregate {
        RateCardRepository::load(database.runtime().as_ref(), card_id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn insert_binding_fixture(
        database: &TestDatabase,
        provider_id: i64,
        model_id: i64,
        card_id: i64,
    ) {
        let statements = vec![
            format!(
                "INSERT INTO provider (
                id, provider_key, name, provider_api_key_mode,
                is_enabled, created_at, updated_at
             ) VALUES (
                {provider_id}, 'provider-{provider_id}', 'Provider {provider_id}',
                'QUEUE', TRUE, 1, 1
             )"
            ),
            format!(
                "INSERT INTO model (
                id, provider_id, model_name, real_model_name, model_kind,
                source_selection_mode, is_enabled, created_at, updated_at
             ) VALUES (
                {model_id}, {provider_id}, 'model-{model_id}', 'real-{model_id}',
                'EMBEDDING', 'INHERIT_ALL', TRUE, 1, 1
             )"
            ),
            format!(
                "INSERT INTO model_rate_card_binding VALUES (
                {model_id}, {card_id}, 0, 1, 1
             )"
            ),
        ];
        database
            .runtime()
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

    async fn insert_model_fixture(
        database: &TestDatabase,
        provider_id: i64,
        model_id: i64,
        model_kind: ModelKind,
    ) {
        let model_kind = match model_kind {
            ModelKind::Chat => "CHAT",
            ModelKind::Embedding => "EMBEDDING",
            ModelKind::Rerank => "RERANK",
        };
        let statements = vec![
            format!(
                "INSERT INTO provider (
                    id, provider_key, name, provider_api_key_mode,
                    is_enabled, created_at, updated_at
                 ) VALUES (
                    {provider_id}, 'provider-{provider_id}', 'Provider {provider_id}',
                    'QUEUE', TRUE, 1, 1
                 )"
            ),
            format!(
                "INSERT INTO model (
                    id, provider_id, model_name, real_model_name, model_kind,
                    source_selection_mode, is_enabled, created_at, updated_at
                 ) VALUES (
                    {model_id}, {provider_id}, 'model-{model_id}', 'real-{model_id}',
                    '{model_kind}', 'INHERIT_ALL', TRUE, 1, 1
                 )"
            ),
        ];
        database
            .runtime()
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

    async fn binding(
        database: &TestDatabase,
        model_id: i64,
    ) -> Option<crate::database::rate_card::PersistedModelRateCardBinding> {
        RateCardRepository::load_bindings_for_models(database.runtime().as_ref(), &[model_id])
            .await
            .unwrap()
            .remove(&model_id)
    }

    async fn assert_primary_lifecycle(database: &TestDatabase, id_base: i64) {
        let runtime = database.runtime();
        let card_id = id_base + 1;
        let version_1 = id_base + 101;
        let version_2 = id_base + 102;
        let version_3 = id_base + 103;
        let version_4 = id_base + 104;
        create_card(database, card_id, version_1, "Lifecycle").await;

        let archive_error =
            RateCardLifecycleRepository::set_archived(runtime.as_ref(), card_id, revision(0), true)
                .await
                .unwrap_err();
        assert!(matches!(
            archive_error,
            RateCardLifecycleError::StateConflict {
                operation: "archive",
                reason: "card still has a draft"
            }
        ));

        let mut invalid = config(None, 100);
        invalid.base.as_mut().unwrap().items[0].amount_picos = -1;
        assert!(matches!(
            RateCardLifecycleRepository::replace_draft(
                runtime.as_ref(),
                card_id,
                revision(0),
                invalid,
            )
            .await,
            Err(RateCardLifecycleError::Validation(_))
        ));
        let untouched = load(database, card_id).await;
        assert_eq!(untouched.card.revision.get(), 0);
        assert_eq!(untouched.draft().unwrap().revision.get(), 0);
        assert!(untouched.draft().unwrap().bands.is_empty());

        let replaced = RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            card_id,
            revision(0),
            config(None, 100),
        )
        .await
        .unwrap();
        assert_eq!(replaced.card_revision, 0);
        assert_eq!(replaced.version_revision, Some(1));
        let stale = RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            card_id,
            revision(0),
            config(None, 999),
        )
        .await
        .unwrap_err();
        assert!(matches!(
            stale,
            RateCardLifecycleError::RateCardRevisionConflict {
                target: RateCardRevisionTarget::Draft(id),
                expected: 0,
            } if id == version_1
        ));
        let after_stale = load(database, card_id).await;
        assert_eq!(after_stale.draft().unwrap().revision.get(), 1);
        assert_eq!(
            after_stale.draft().unwrap().bands[0].items[0].amount_picos,
            100
        );

        let before_publish = Utc::now().timestamp_millis();
        let published = RateCardLifecycleRepository::publish_draft(
            runtime.as_ref(),
            card_id,
            revision(0),
            revision(1),
        )
        .await
        .unwrap();
        let after_publish = Utc::now().timestamp_millis();
        assert_eq!(published.card_revision, 1);
        assert_eq!(published.version_revision, Some(2));
        assert!((before_publish..=after_publish).contains(&published.effective_from.unwrap()));
        assert!(matches!(
            RateCardLifecycleRepository::cancel_future_version(
                runtime.as_ref(),
                card_id,
                version_1,
                revision(1),
            )
            .await,
            Err(RateCardLifecycleError::StateConflict {
                operation: "cancel version",
                reason: "version is already effective",
            })
        ));

        let created = RateCardLifecycleRepository::create_draft_from_version(
            runtime.as_ref(),
            card_id,
            version_1,
            version_2,
            revision(1),
        )
        .await
        .unwrap();
        assert_eq!(created.card_revision, 2);
        let aggregate = load(database, card_id).await;
        let draft = aggregate.draft().unwrap();
        assert_eq!(draft.id, version_2);
        assert_eq!(draft.version_number.get(), 3);
        assert_eq!(draft.effective_from, published.effective_from);
        assert!(matches!(
            RateCardLifecycleRepository::publish_draft(
                runtime.as_ref(),
                card_id,
                revision(2),
                revision(0),
            )
            .await,
            Err(RateCardLifecycleError::StateConflict {
                operation: "publish draft",
                reason: "explicit effective time is not in the future",
            })
        ));

        let future = Utc::now().timestamp_millis() + 600_000;
        RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            card_id,
            revision(0),
            config(Some(future), 200),
        )
        .await
        .unwrap();
        RateCardLifecycleRepository::publish_draft(
            runtime.as_ref(),
            card_id,
            revision(2),
            revision(1),
        )
        .await
        .unwrap();
        let created = RateCardLifecycleRepository::create_draft_from_version(
            runtime.as_ref(),
            card_id,
            version_2,
            version_3,
            revision(3),
        )
        .await
        .unwrap();
        assert_eq!(created.card_revision, 4);
        assert_eq!(
            load(database, card_id)
                .await
                .draft()
                .unwrap()
                .version_number
                .get(),
            5
        );
        assert!(matches!(
            RateCardLifecycleRepository::publish_draft(
                runtime.as_ref(),
                card_id,
                revision(4),
                revision(0),
            )
            .await,
            Err(RateCardLifecycleError::TimelineConflict)
        ));
        let after_duplicate = load(database, card_id).await;
        assert_eq!(after_duplicate.card.revision.get(), 4);
        assert_eq!(after_duplicate.draft().unwrap().revision.get(), 0);

        RateCardLifecycleRepository::discard_draft(
            runtime.as_ref(),
            card_id,
            revision(4),
            revision(0),
        )
        .await
        .unwrap();
        RateCardLifecycleRepository::cancel_future_version(
            runtime.as_ref(),
            card_id,
            version_2,
            revision(5),
        )
        .await
        .unwrap();
        let reused = RateCardLifecycleRepository::create_draft_from_version(
            runtime.as_ref(),
            card_id,
            version_2,
            version_4,
            revision(6),
        )
        .await
        .unwrap();
        assert_eq!(reused.card_revision, 7);
        let reused_draft = load(database, card_id).await;
        assert_eq!(reused_draft.draft().unwrap().version_number.get(), 8);
        assert_eq!(reused_draft.draft().unwrap().effective_from, Some(future));
        RateCardLifecycleRepository::publish_draft(
            runtime.as_ref(),
            card_id,
            revision(7),
            revision(0),
        )
        .await
        .unwrap();

        let archived =
            RateCardLifecycleRepository::set_archived(runtime.as_ref(), card_id, revision(8), true)
                .await
                .unwrap();
        assert_eq!(archived.card_revision, 9);
        assert_eq!(
            load(database, card_id).await.card.state,
            CardState::Archived
        );
        assert!(matches!(
            RateCardLifecycleRepository::update_metadata(
                runtime.as_ref(),
                card_id,
                revision(9),
                validate_card_metadata("Archived rename", None).unwrap(),
            )
            .await,
            Err(RateCardLifecycleError::StateConflict {
                operation: "update metadata",
                reason: "card is archived",
            })
        ));
        RateCardLifecycleRepository::cancel_future_version(
            runtime.as_ref(),
            card_id,
            version_4,
            revision(9),
        )
        .await
        .unwrap();
        RateCardLifecycleRepository::set_archived(runtime.as_ref(), card_id, revision(10), false)
            .await
            .unwrap();
        assert_eq!(load(database, card_id).await.card.state, CardState::Active);
        assert!(matches!(
            RateCardLifecycleRepository::delete_never_published_card(
                runtime.as_ref(),
                card_id,
                revision(11),
            )
            .await,
            Err(RateCardLifecycleError::StateConflict {
                operation: "delete card",
                reason: "card has published or cancelled history",
            })
        ));
    }

    async fn assert_copy_and_delete(database: &TestDatabase, id_base: i64) {
        let runtime = database.runtime();
        let source_card_id = id_base + 1;
        let source_draft_id = id_base + 101;
        create_card(database, source_card_id, source_draft_id, "Copy source").await;
        RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            source_card_id,
            revision(0),
            config(Some(Utc::now().timestamp_millis() + 600_000), 700),
        )
        .await
        .unwrap();
        let source_before = load(database, source_card_id).await;
        assert!(matches!(
            RateCardLifecycleRepository::copy_version_to_new_card(
                runtime.as_ref(),
                CopyRateCardInput {
                    source_version_id: source_draft_id,
                    expected_source_draft_revision: Some(revision(0)),
                    target_rate_card_id: id_base + 2,
                    target_draft_version_id: id_base + 102,
                    metadata: validate_card_metadata("Stale target", None).unwrap(),
                },
            )
            .await,
            Err(RateCardLifecycleError::RateCardRevisionConflict {
                target: RateCardRevisionTarget::Draft(id),
                expected: 0,
            }) if id == source_draft_id
        ));
        assert!(
            RateCardRepository::load(runtime.as_ref(), id_base + 2)
                .await
                .unwrap()
                .is_none()
        );
        RateCardLifecycleRepository::copy_version_to_new_card(
            runtime.as_ref(),
            CopyRateCardInput {
                source_version_id: source_draft_id,
                expected_source_draft_revision: Some(revision(1)),
                target_rate_card_id: id_base + 3,
                target_draft_version_id: id_base + 103,
                metadata: validate_card_metadata("Copied target", Some("fresh".into())).unwrap(),
            },
        )
        .await
        .unwrap();
        assert_eq!(load(database, source_card_id).await, source_before);
        let copied = load(database, id_base + 3).await;
        assert_eq!(copied.card.name, "Copied target");
        assert_eq!(copied.card.description.as_deref(), Some("fresh"));
        assert_eq!(copied.card.model_kind, ModelKind::Embedding);
        assert_eq!(copied.card.currency.as_str(), "USD");
        let copied_draft = copied.draft().unwrap();
        assert_eq!(copied_draft.version_number.get(), 1);
        assert_eq!(copied_draft.revision.get(), 0);
        assert_eq!(copied_draft.effective_from, None);
        assert_eq!(copied_draft.bands[0].items[0].amount_picos, 700);

        RateCardLifecycleRepository::publish_draft(
            runtime.as_ref(),
            source_card_id,
            revision(0),
            revision(1),
        )
        .await
        .unwrap();
        RateCardLifecycleRepository::copy_version_to_new_card(
            runtime.as_ref(),
            CopyRateCardInput {
                source_version_id: source_draft_id,
                expected_source_draft_revision: None,
                target_rate_card_id: id_base + 5,
                target_draft_version_id: id_base + 105,
                metadata: validate_card_metadata("Published copy", None).unwrap(),
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            RateCardLifecycleRepository::copy_version_to_new_card(
                runtime.as_ref(),
                CopyRateCardInput {
                    source_version_id: source_draft_id,
                    expected_source_draft_revision: Some(revision(2)),
                    target_rate_card_id: id_base + 6,
                    target_draft_version_id: id_base + 106,
                    metadata: validate_card_metadata("Bad immutable copy", None).unwrap(),
                },
            )
            .await,
            Err(RateCardLifecycleError::StateConflict {
                operation: "copy version",
                reason: "immutable source does not accept a draft revision",
            })
        ));
        RateCardLifecycleRepository::cancel_future_version(
            runtime.as_ref(),
            source_card_id,
            source_draft_id,
            revision(1),
        )
        .await
        .unwrap();
        RateCardLifecycleRepository::copy_version_to_new_card(
            runtime.as_ref(),
            CopyRateCardInput {
                source_version_id: source_draft_id,
                expected_source_draft_revision: None,
                target_rate_card_id: id_base + 7,
                target_draft_version_id: id_base + 107,
                metadata: validate_card_metadata("Cancelled copy", None).unwrap(),
            },
        )
        .await
        .unwrap();
        assert!(matches!(
            RateCardLifecycleRepository::update_metadata(
                runtime.as_ref(),
                source_card_id,
                revision(2),
                validate_card_metadata("Copied target", None).unwrap(),
            )
            .await,
            Err(RateCardLifecycleError::NameConflict)
        ));
        assert_eq!(load(database, source_card_id).await.card.revision.get(), 2);

        let delete_card_id = id_base + 4;
        create_card(database, delete_card_id, id_base + 104, "Delete me").await;
        RateCardLifecycleRepository::delete_never_published_card(
            runtime.as_ref(),
            delete_card_id,
            revision(0),
        )
        .await
        .unwrap();
        assert!(
            RateCardRepository::load(runtime.as_ref(), delete_card_id)
                .await
                .unwrap()
                .is_none()
        );

        let bound_card_id = id_base + 8;
        create_card(database, bound_card_id, id_base + 108, "Bound draft").await;
        insert_binding_fixture(database, id_base + 208, id_base + 308, bound_card_id).await;
        let bound_delete = RateCardLifecycleRepository::delete_never_published_card(
            runtime.as_ref(),
            bound_card_id,
            revision(0),
        )
        .await;
        assert!(
            matches!(
                bound_delete,
                Err(RateCardLifecycleError::StateConflict {
                    operation: "delete card",
                    reason: "card is bound to a model",
                })
            ),
            "unexpected bound delete result: {bound_delete:?}"
        );
        assert!(
            RateCardRepository::load(runtime.as_ref(), bound_card_id)
                .await
                .unwrap()
                .is_some()
        );
    }

    async fn assert_model_rate_card_binding_atomic_contract(database: &TestDatabase, id_base: i64) {
        let runtime = database.runtime();
        let current_card = id_base + 1;
        let future_card = id_base + 2;
        let archived_card = id_base + 3;
        let chat_card = id_base + 4;
        for (card_id, draft_id, name, kind, effective_from) in [
            (
                current_card,
                id_base + 101,
                "Binding current",
                ModelKind::Embedding,
                None,
            ),
            (
                future_card,
                id_base + 102,
                "Binding future",
                ModelKind::Embedding,
                Some(Utc::now().timestamp_millis() + 600_000),
            ),
            (
                archived_card,
                id_base + 103,
                "Binding archived",
                ModelKind::Embedding,
                None,
            ),
            (
                chat_card,
                id_base + 104,
                "Binding chat",
                ModelKind::Chat,
                None,
            ),
        ] {
            create_card_for_kind(database, card_id, draft_id, name, kind).await;
            let candidate = if kind == ModelKind::Chat {
                chat_config(effective_from, 100)
            } else {
                config(effective_from, 100)
            };
            RateCardLifecycleRepository::replace_draft(
                runtime.as_ref(),
                card_id,
                revision(0),
                candidate,
            )
            .await
            .unwrap();
            RateCardLifecycleRepository::publish_draft(
                runtime.as_ref(),
                card_id,
                revision(0),
                revision(1),
            )
            .await
            .unwrap();
        }
        RateCardLifecycleRepository::set_archived(
            runtime.as_ref(),
            archived_card,
            revision(1),
            true,
        )
        .await
        .unwrap();

        let model_id = id_base + 201;
        insert_model_fixture(database, id_base + 301, model_id, ModelKind::Embedding).await;
        let bound = RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id,
                rate_card_id: current_card,
                expected_binding: BindingExpectation::Unbound,
                allow_no_effective_version: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(bound.previous_rate_card_id, None);
        assert_eq!(bound.binding_revision, Some(0));
        assert!(bound.binding_changed);
        assert!(!bound.no_effective_version_warning);

        let same = RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id,
                rate_card_id: current_card,
                expected_binding: BindingExpectation::Bound {
                    revision: revision(0),
                },
                allow_no_effective_version: false,
            },
        )
        .await
        .unwrap();
        assert!(!same.binding_changed);
        assert_eq!(same.binding_revision, Some(0));

        assert!(matches!(
            RateCardLifecycleRepository::set_model_binding(
                runtime.as_ref(),
                SetModelRateCardBindingInput {
                    model_id,
                    rate_card_id: future_card,
                    expected_binding: BindingExpectation::Unbound,
                    allow_no_effective_version: false,
                },
            )
            .await,
            Err(RateCardLifecycleError::BindingConflict { .. })
        ));
        assert!(matches!(
            RateCardLifecycleRepository::set_model_binding(
                runtime.as_ref(),
                SetModelRateCardBindingInput {
                    model_id,
                    rate_card_id: future_card,
                    expected_binding: BindingExpectation::Bound {
                        revision: revision(0),
                    },
                    allow_no_effective_version: false,
                },
            )
            .await,
            Err(RateCardLifecycleError::NoEffectiveVersion { rate_card_id })
                if rate_card_id == future_card
        ));
        assert_eq!(
            binding(database, model_id).await.unwrap().rate_card_id,
            current_card
        );

        let switched = RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id,
                rate_card_id: future_card,
                expected_binding: BindingExpectation::Bound {
                    revision: revision(0),
                },
                allow_no_effective_version: true,
            },
        )
        .await
        .unwrap();
        assert_eq!(switched.previous_rate_card_id, Some(current_card));
        assert_eq!(switched.binding_revision, Some(1));
        assert!(switched.no_effective_version_warning);
        assert!(matches!(
            RateCardLifecycleRepository::unbind_model(
                runtime.as_ref(),
                UnbindModelRateCardInput {
                    model_id,
                    expected_binding: BindingExpectation::Bound {
                        revision: revision(0),
                    },
                },
            )
            .await,
            Err(RateCardLifecycleError::BindingConflict { .. })
        ));
        assert_eq!(binding(database, model_id).await.unwrap().revision.get(), 1);
        let unbound = RateCardLifecycleRepository::unbind_model(
            runtime.as_ref(),
            UnbindModelRateCardInput {
                model_id,
                expected_binding: BindingExpectation::Bound {
                    revision: revision(1),
                },
            },
        )
        .await
        .unwrap();
        assert!(unbound.binding_changed);
        assert!(binding(database, model_id).await.is_none());
        assert!(
            !RateCardLifecycleRepository::unbind_model(
                runtime.as_ref(),
                UnbindModelRateCardInput {
                    model_id,
                    expected_binding: BindingExpectation::Unbound,
                },
            )
            .await
            .unwrap()
            .binding_changed
        );

        assert!(matches!(
            RateCardLifecycleRepository::set_model_binding(
                runtime.as_ref(),
                SetModelRateCardBindingInput {
                    model_id,
                    rate_card_id: chat_card,
                    expected_binding: BindingExpectation::Unbound,
                    allow_no_effective_version: false,
                },
            )
            .await,
            Err(RateCardLifecycleError::ModelKindMismatch { .. })
        ));
        assert!(matches!(
            RateCardLifecycleRepository::set_model_binding(
                runtime.as_ref(),
                SetModelRateCardBindingInput {
                    model_id,
                    rate_card_id: archived_card,
                    expected_binding: BindingExpectation::Unbound,
                    allow_no_effective_version: false,
                },
            )
            .await,
            Err(RateCardLifecycleError::StateConflict {
                operation: "bind Model",
                reason: "Rate Card is archived",
            })
        ));
        assert!(matches!(
            RateCardLifecycleRepository::set_model_binding(
                runtime.as_ref(),
                SetModelRateCardBindingInput {
                    model_id: i64::MAX,
                    rate_card_id: current_card,
                    expected_binding: BindingExpectation::Unbound,
                    allow_no_effective_version: false,
                },
            )
            .await,
            Err(RateCardLifecycleError::NotFound(RateCardMissingTarget::Model(id)))
                if id == i64::MAX
        ));

        let chat_model_id = id_base + 202;
        insert_model_fixture(database, id_base + 302, chat_model_id, ModelKind::Chat).await;
        let quick_card = id_base + 10;
        let quick_version = id_base + 110;
        let quick = RateCardLifecycleRepository::quick_create_published_and_bind(
            runtime.as_ref(),
            QuickCreatePublishedRateCardAndBindInput {
                model_id: chat_model_id,
                expected_binding: BindingExpectation::Unbound,
                rate_card_id: quick_card,
                version_id: quick_version,
                metadata: validate_card_metadata("Quick atomic", None).unwrap(),
                currency: CurrencyCode::parse("USD").unwrap(),
                config: chat_config(None, 123),
            },
        )
        .await
        .unwrap();
        assert_eq!(quick.binding_revision, Some(0));
        let quick_aggregate = load(database, quick_card).await;
        assert_eq!(quick_aggregate.card.revision.get(), 1);
        let quick_published = &quick_aggregate.versions[0];
        assert_eq!(
            quick_published.state,
            crate::cost::rate_card::VersionState::Published
        );
        assert_eq!(quick_published.revision.get(), 1);
        assert!(quick_published.effective_from.unwrap() <= Utc::now().timestamp_millis());

        let invalid_quick_card = id_base + 11;
        assert!(matches!(
            RateCardLifecycleRepository::quick_create_published_and_bind(
                runtime.as_ref(),
                QuickCreatePublishedRateCardAndBindInput {
                    model_id: chat_model_id,
                    expected_binding: BindingExpectation::Bound {
                        revision: revision(0),
                    },
                    rate_card_id: invalid_quick_card,
                    version_id: id_base + 111,
                    metadata: validate_card_metadata("Invalid quick atomic", None).unwrap(),
                    currency: CurrencyCode::parse("USD").unwrap(),
                    config: chat_config(None, -1),
                },
            )
            .await,
            Err(RateCardLifecycleError::Validation(_))
        ));
        assert!(
            RateCardRepository::load(runtime.as_ref(), invalid_quick_card)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(
            binding(database, chat_model_id).await.unwrap().rate_card_id,
            quick_card
        );

        let stale_quick_card = id_base + 12;
        assert!(matches!(
            RateCardLifecycleRepository::quick_create_published_and_bind(
                runtime.as_ref(),
                QuickCreatePublishedRateCardAndBindInput {
                    model_id: chat_model_id,
                    expected_binding: BindingExpectation::Unbound,
                    rate_card_id: stale_quick_card,
                    version_id: id_base + 112,
                    metadata: validate_card_metadata("Stale quick atomic", None).unwrap(),
                    currency: CurrencyCode::parse("USD").unwrap(),
                    config: chat_config(None, 100),
                },
            )
            .await,
            Err(RateCardLifecycleError::BindingConflict { .. })
        ));
        assert!(
            RateCardRepository::load(runtime.as_ref(), stale_quick_card)
                .await
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            RateCardLifecycleRepository::quick_create_published_and_bind(
                runtime.as_ref(),
                QuickCreatePublishedRateCardAndBindInput {
                    model_id,
                    expected_binding: BindingExpectation::Unbound,
                    rate_card_id: id_base + 13,
                    version_id: id_base + 113,
                    metadata: validate_card_metadata("Wrong quick kind", None).unwrap(),
                    currency: CurrencyCode::parse("USD").unwrap(),
                    config: chat_config(None, 100),
                },
            )
            .await,
            Err(RateCardLifecycleError::StateConflict {
                operation: "quick create and bind",
                reason: "quick create only supports CHAT Models",
            })
        ));

        let publish_card = id_base + 20;
        let publish_draft = id_base + 120;
        create_card_for_kind(
            database,
            publish_card,
            publish_draft,
            "Publish bind atomic",
            ModelKind::Chat,
        )
        .await;
        RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            publish_card,
            revision(0),
            chat_config(Some(Utc::now().timestamp_millis() + 600_000), 444),
        )
        .await
        .unwrap();
        let before_publish = Utc::now().timestamp_millis();
        let published = RateCardLifecycleRepository::publish_draft_and_bind(
            runtime.as_ref(),
            PublishDraftAndBindInput {
                model_id: chat_model_id,
                rate_card_id: publish_card,
                expected_card_revision: revision(0),
                expected_draft_revision: revision(1),
                expected_binding: BindingExpectation::Bound {
                    revision: revision(0),
                },
            },
        )
        .await
        .unwrap();
        let after_publish = Utc::now().timestamp_millis();
        assert_eq!(published.previous_rate_card_id, Some(quick_card));
        assert_eq!(published.binding_revision, Some(1));
        assert!(
            (before_publish..=after_publish)
                .contains(&published.card_receipt.unwrap().effective_from.unwrap())
        );
        assert_eq!(
            binding(database, chat_model_id).await.unwrap().rate_card_id,
            publish_card
        );

        let invalid_publish_card = id_base + 21;
        create_card_for_kind(
            database,
            invalid_publish_card,
            id_base + 121,
            "Invalid publish bind",
            ModelKind::Chat,
        )
        .await;
        assert!(matches!(
            RateCardLifecycleRepository::publish_draft_and_bind(
                runtime.as_ref(),
                PublishDraftAndBindInput {
                    model_id: chat_model_id,
                    rate_card_id: invalid_publish_card,
                    expected_card_revision: revision(0),
                    expected_draft_revision: revision(0),
                    expected_binding: BindingExpectation::Bound {
                        revision: revision(1),
                    },
                },
            )
            .await,
            Err(RateCardLifecycleError::Validation(_))
        ));
        assert_eq!(
            load(database, invalid_publish_card)
                .await
                .card
                .revision
                .get(),
            0
        );
        assert_eq!(
            binding(database, chat_model_id).await.unwrap().rate_card_id,
            publish_card
        );

        let stale_publish_card = id_base + 22;
        create_card_for_kind(
            database,
            stale_publish_card,
            id_base + 122,
            "Stale publish bind",
            ModelKind::Chat,
        )
        .await;
        RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            stale_publish_card,
            revision(0),
            chat_config(None, 555),
        )
        .await
        .unwrap();
        assert!(matches!(
            RateCardLifecycleRepository::publish_draft_and_bind(
                runtime.as_ref(),
                PublishDraftAndBindInput {
                    model_id: chat_model_id,
                    rate_card_id: stale_publish_card,
                    expected_card_revision: revision(0),
                    expected_draft_revision: revision(0),
                    expected_binding: BindingExpectation::Bound {
                        revision: revision(1),
                    },
                },
            )
            .await,
            Err(RateCardLifecycleError::RateCardRevisionConflict {
                target: RateCardRevisionTarget::Draft(id),
                expected: 0,
            }) if id == id_base + 122
        ));
        let after_stale_publish = load(database, stale_publish_card).await;
        assert_eq!(after_stale_publish.card.revision.get(), 0);
        assert_eq!(after_stale_publish.draft().unwrap().revision.get(), 1);
        assert_eq!(
            binding(database, chat_model_id).await.unwrap().rate_card_id,
            publish_card
        );

        let concurrent_model_id = id_base + 203;
        insert_model_fixture(
            database,
            id_base + 303,
            concurrent_model_id,
            ModelKind::Embedding,
        )
        .await;
        let first = RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id: concurrent_model_id,
                rate_card_id: current_card,
                expected_binding: BindingExpectation::Unbound,
                allow_no_effective_version: false,
            },
        );
        let second = RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id: concurrent_model_id,
                rate_card_id: id_base + 23,
                expected_binding: BindingExpectation::Unbound,
                allow_no_effective_version: false,
            },
        );
        create_card(database, id_base + 23, id_base + 123, "Concurrent binding").await;
        RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            id_base + 23,
            revision(0),
            config(None, 100),
        )
        .await
        .unwrap();
        RateCardLifecycleRepository::publish_draft(
            runtime.as_ref(),
            id_base + 23,
            revision(0),
            revision(1),
        )
        .await
        .unwrap();
        let (first, second) = tokio::join!(first, second);
        let results = [first, second];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(
                    result,
                    Err(RateCardLifecycleError::BindingConflict { model_id, .. })
                        if *model_id == concurrent_model_id
                ))
                .count(),
            1
        );
    }

    async fn assert_concurrent_revision_conflict(database: &TestDatabase, id_base: i64) {
        let runtime = database.runtime();
        let card_id = id_base + 1;
        create_card(database, card_id, id_base + 101, "Concurrent").await;
        let first = RateCardLifecycleRepository::update_metadata(
            runtime.as_ref(),
            card_id,
            revision(0),
            validate_card_metadata("Concurrent first", None).unwrap(),
        );
        let second = RateCardLifecycleRepository::update_metadata(
            runtime.as_ref(),
            card_id,
            revision(0),
            validate_card_metadata("Concurrent second", None).unwrap(),
        );
        let (first, second) = tokio::join!(first, second);
        let results = [first, second];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(
                    result,
                    Err(RateCardLifecycleError::RateCardRevisionConflict {
                        target: RateCardRevisionTarget::Card(id),
                        expected: 0,
                    }) if *id == card_id
                ))
                .count(),
            1
        );
        assert_eq!(load(database, card_id).await.card.revision.get(), 1);

        let first = RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            card_id,
            revision(0),
            config(None, 111),
        );
        let second = RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            card_id,
            revision(0),
            config(None, 222),
        );
        let (first, second) = tokio::join!(first, second);
        let results = [first, second];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(
                    result,
                    Err(RateCardLifecycleError::RateCardRevisionConflict {
                        target: RateCardRevisionTarget::Draft(id),
                        expected: 0,
                    }) if *id == id_base + 101
                ))
                .count(),
            1
        );
        let aggregate = load(database, card_id).await;
        assert_eq!(aggregate.card.revision.get(), 1);
        assert_eq!(aggregate.draft().unwrap().revision.get(), 1);
        assert!(matches!(
            aggregate.draft().unwrap().bands[0].items[0].amount_picos,
            111 | 222
        ));
    }

    async fn assert_adversarial_interleaving_contract(database: &TestDatabase, id_base: i64) {
        let runtime = database.runtime();

        let draft_card = id_base + 1;
        let published_version = id_base + 101;
        create_published_card_for_race(
            database,
            draft_card,
            published_version,
            "Race double Draft",
            None,
        )
        .await;
        let first = RateCardLifecycleRepository::create_draft_from_version(
            runtime.as_ref(),
            draft_card,
            published_version,
            id_base + 102,
            revision(1),
        );
        let second = RateCardLifecycleRepository::create_draft_from_version(
            runtime.as_ref(),
            draft_card,
            published_version,
            id_base + 103,
            revision(1),
        );
        let (first, second) = tokio::join!(first, second);
        let results = [first, second];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(
                    result,
                    Err(RateCardLifecycleError::RateCardRevisionConflict {
                        target: RateCardRevisionTarget::Card(id),
                        expected: 1,
                    }) if *id == draft_card
                ))
                .count(),
            1
        );
        let aggregate = load(database, draft_card).await;
        assert_eq!(aggregate.card.revision.get(), 2);
        assert_eq!(
            aggregate
                .versions
                .iter()
                .filter(|version| version.state == crate::cost::rate_card::VersionState::Draft)
                .count(),
            1
        );

        let publish_save_card = id_base + 2;
        let publish_save_draft = id_base + 201;
        create_card(
            database,
            publish_save_card,
            publish_save_draft,
            "Race publish save",
        )
        .await;
        RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            publish_save_card,
            revision(0),
            config(None, 100),
        )
        .await
        .unwrap();
        let publish = RateCardLifecycleRepository::publish_draft(
            runtime.as_ref(),
            publish_save_card,
            revision(0),
            revision(1),
        );
        let save = RateCardLifecycleRepository::replace_draft(
            runtime.as_ref(),
            publish_save_card,
            revision(1),
            config(None, 222),
        );
        let (publish, save) = tokio::join!(publish, save);
        assert_ne!(publish.is_ok(), save.is_ok());
        let aggregate = load(database, publish_save_card).await;
        if publish.is_ok() {
            assert!(aggregate.draft().is_none());
            assert_eq!(aggregate.card.revision.get(), 1);
        } else {
            assert_eq!(aggregate.draft().unwrap().revision.get(), 2);
            assert_eq!(aggregate.card.revision.get(), 0);
        }

        let cancel_card = id_base + 3;
        let cancel_version = id_base + 301;
        let boundary = Utc::now().timestamp_millis() + 600_000;
        create_published_card_for_race(
            database,
            cancel_card,
            cancel_version,
            "Race cancel boundary",
            Some(boundary),
        )
        .await;
        let before_boundary = RateCardLifecycleRepository::cancel_future_version_at(
            runtime.as_ref(),
            cancel_card,
            cancel_version,
            revision(1),
            boundary - 1,
        );
        let at_boundary = RateCardLifecycleRepository::cancel_future_version_at(
            runtime.as_ref(),
            cancel_card,
            cancel_version,
            revision(1),
            boundary,
        );
        let (before_boundary, at_boundary) = tokio::join!(before_boundary, at_boundary);
        assert!(before_boundary.is_ok());
        assert!(at_boundary.is_err());
        assert_eq!(
            load(database, cancel_card).await.versions[0].state,
            crate::cost::rate_card::VersionState::Cancelled
        );

        let bound_card = id_base + 4;
        let switch_left = id_base + 5;
        let switch_right = id_base + 6;
        for (card_id, draft_id, name) in [
            (bound_card, id_base + 401, "Race bound"),
            (switch_left, id_base + 501, "Race switch left"),
            (switch_right, id_base + 601, "Race switch right"),
        ] {
            create_published_card_for_race(database, card_id, draft_id, name, None).await;
        }
        let switch_model = id_base + 701;
        insert_model_fixture(database, id_base + 700, switch_model, ModelKind::Embedding).await;
        RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id: switch_model,
                rate_card_id: bound_card,
                expected_binding: BindingExpectation::Unbound,
                allow_no_effective_version: false,
            },
        )
        .await
        .unwrap();
        let left = RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id: switch_model,
                rate_card_id: switch_left,
                expected_binding: BindingExpectation::Bound {
                    revision: revision(0),
                },
                allow_no_effective_version: false,
            },
        );
        let right = RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id: switch_model,
                rate_card_id: switch_right,
                expected_binding: BindingExpectation::Bound {
                    revision: revision(0),
                },
                allow_no_effective_version: false,
            },
        );
        let (left, right) = tokio::join!(left, right);
        let results = [left, right];
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(
                    result,
                    Err(RateCardLifecycleError::BindingConflict { model_id, .. })
                        if *model_id == switch_model
                ))
                .count(),
            1
        );
        let switched = binding(database, switch_model).await.unwrap();
        assert_eq!(switched.revision.get(), 1);
        assert!(matches!(switched.rate_card_id, id if id == switch_left || id == switch_right));

        let archive_card = id_base + 7;
        create_published_card_for_race(
            database,
            archive_card,
            id_base + 801,
            "Race archive bind",
            None,
        )
        .await;
        let archive_model = id_base + 802;
        insert_model_fixture(database, id_base + 800, archive_model, ModelKind::Embedding).await;
        let archive = RateCardLifecycleRepository::set_archived(
            runtime.as_ref(),
            archive_card,
            revision(1),
            true,
        );
        let bind_during_archive = RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id: archive_model,
                rate_card_id: archive_card,
                expected_binding: BindingExpectation::Unbound,
                allow_no_effective_version: false,
            },
        );
        let (archive, bind_during_archive) = tokio::join!(archive, bind_during_archive);
        assert!(archive.is_ok());
        assert!(
            bind_during_archive.is_ok()
                || matches!(
                    bind_during_archive,
                    Err(RateCardLifecycleError::StateConflict {
                        operation: "bind Model",
                        reason: "Rate Card is archived",
                    })
                )
        );
        assert_eq!(
            load(database, archive_card).await.card.state,
            CardState::Archived
        );
        if let Some(binding) = binding(database, archive_model).await {
            assert_eq!(binding.rate_card_id, archive_card);
        }

        let delete_card = id_base + 8;
        create_card(database, delete_card, id_base + 901, "Race delete bind").await;
        let delete_model = id_base + 902;
        insert_model_fixture(database, id_base + 900, delete_model, ModelKind::Embedding).await;
        let delete = RateCardLifecycleRepository::delete_never_published_card(
            runtime.as_ref(),
            delete_card,
            revision(0),
        );
        let bind_during_delete = RateCardLifecycleRepository::set_model_binding(
            runtime.as_ref(),
            SetModelRateCardBindingInput {
                model_id: delete_model,
                rate_card_id: delete_card,
                expected_binding: BindingExpectation::Unbound,
                allow_no_effective_version: true,
            },
        );
        let (delete, bind_during_delete) = tokio::join!(delete, bind_during_delete);
        assert_ne!(delete.is_ok(), bind_during_delete.is_ok());
        let card_exists = RateCardRepository::load(runtime.as_ref(), delete_card)
            .await
            .unwrap()
            .is_some();
        let saved_binding = binding(database, delete_model).await;
        assert_eq!(card_exists, saved_binding.is_some());
        if let Some(saved_binding) = saved_binding {
            assert_eq!(saved_binding.rate_card_id, delete_card);
        }
    }

    #[tokio::test]
    async fn sqlite_lifecycle_covers_state_time_timeline_and_version_gaps() {
        let database = TestDatabase::new_sqlite_default("rate-card-lifecycle.sqlite").await;
        assert_primary_lifecycle(&database, 30_000).await;
    }

    #[tokio::test]
    async fn sqlite_copy_is_consistent_and_physical_delete_is_restricted() {
        let database = TestDatabase::new_sqlite_default("rate-card-copy-delete.sqlite").await;
        assert_copy_and_delete(&database, 40_000).await;
    }

    #[tokio::test]
    async fn sqlite_concurrent_card_updates_have_one_typed_conflict() {
        let database = TestDatabase::new_sqlite_default("rate-card-concurrent.sqlite").await;
        assert_concurrent_revision_conflict(&database, 50_000).await;
    }

    #[tokio::test]
    async fn sqlite_model_rate_card_binding_atomic_contract() {
        let database =
            TestDatabase::new_sqlite_default("model-rate-card-binding-atomic.sqlite").await;
        assert_model_rate_card_binding_atomic_contract(&database, 90_000).await;
    }

    #[tokio::test]
    async fn sqlite_rate_card_adversarial_interleavings_are_serializable() {
        let database =
            TestDatabase::new_sqlite_default("rate-card-adversarial-interleavings.sqlite").await;
        assert_adversarial_interleaving_contract(&database, 120_000).await;
    }

    #[tokio::test]
    #[ignore = "requires the destructive dedicated R7.3 PostgreSQL 17 database"]
    async fn postgres_lifecycle_matches_sqlite_contract() {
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
        assert_primary_lifecycle(&database, 60_000).await;
        assert_copy_and_delete(&database, 70_000).await;
        assert_concurrent_revision_conflict(&database, 80_000).await;
        assert_model_rate_card_binding_atomic_contract(&database, 100_000).await;
        assert_adversarial_interleaving_contract(&database, 140_000).await;
    }
}
