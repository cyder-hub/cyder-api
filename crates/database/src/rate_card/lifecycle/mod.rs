use diesel::result::DatabaseErrorKind;
use thiserror::Error;

use super::{
    _postgres_model, _sqlite_model, CreateEmptyRateCardInput, RateCardPriceBandRow,
    RateCardPriceItemRow, RateCardRow, RateCardTouWindowRow, RateCardVersionRow,
};
use {
    crate::error::PersistenceError,
    crate::schema::db_enum::DbModelKind,
    cyder_domain::cost::rate_card::{
        BindingExpectation, CardState, ChargeTrigger, CurrencyCode, RateCardConfigCandidate,
        RateCardMissingTarget, RateCardRevisionTarget, RateCardValidationIssues, Revision,
        ValidatedCardMetadata, ValidatedDraftConfig, ValidatedPublishedConfig,
    },
    cyder_domain::usage::UsageMeter,
};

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
        let model_kind = diesel_async::RunQueryDsl::first::<DbModelKind>(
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
        ))?;
        Into::<cyder_domain::enums::ModelKind>::into(model_kind)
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
    ($conn:expr, $id_generator:expr, $version_id:expr, $config:expr, $now:expr) => {{
        let children = build_child_rows($id_generator, $version_id, $config, $now);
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

mod binding_write;
mod card_write;
mod mapping;

use mapping::{build_child_rows, config_from_rows, encode_card_state};

#[cfg(test)]
mod tests;
