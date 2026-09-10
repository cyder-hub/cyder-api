use std::collections::BTreeMap;

use chrono::Utc;
use thiserror::Error;

use crate::error::PersistenceError;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use crate::schema::db_enum::DbModelKind;
use cyder_domain::canonical::ContentDigest;
use cyder_domain::cost::rate_card::{
    CurrencyCode, PricingAdjustmentV1, RateCardAggregateV1, RateCardRootV1, RateCardV1Error,
    RateCardVersionV1,
};

mod _postgres_model {}
mod _sqlite_model {}

#[derive(Debug, Error)]
pub enum RateCardV1ReadError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("persisted Rate Card data is invalid")]
    InvalidPersistedData,
}

impl From<RateCardV1Error> for RateCardV1ReadError {
    fn from(_: RateCardV1Error) -> Self {
        Self::InvalidPersistedData
    }
}

pub struct RateCardV1Repository;

impl RateCardV1Repository {
    pub async fn get(
        database: &DatabaseRuntime,
        rate_card_id: i64,
    ) -> Result<RateCardAggregateV1, RateCardV1ReadError> {
        let mut rows = load_cards(database, Some(rate_card_id)).await?;
        rows.pop().ok_or_else(|| {
            RateCardV1ReadError::Persistence(PersistenceError::NotFound(Some(format!(
                "Rate Card {rate_card_id} was not found"
            ))))
        })
    }

    /// Load every Rate Card and complete immutable timeline with two queries.
    pub async fn list(
        database: &DatabaseRuntime,
    ) -> Result<Vec<RateCardAggregateV1>, RateCardV1ReadError> {
        load_cards(database, None).await
    }

    pub async fn get_version(
        database: &DatabaseRuntime,
        version_id: i64,
    ) -> Result<(RateCardRootV1, RateCardVersionV1), RateCardV1ReadError> {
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
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await?;
        let aggregate = Self::get(database, rate_card_id).await?;
        let version = aggregate
            .versions
            .iter()
            .find(|version| version.id == version_id)
            .cloned()
            .ok_or(RateCardV1ReadError::InvalidPersistedData)?;
        Ok((aggregate.root, version))
    }

    pub async fn list_adjustments(
        database: &DatabaseRuntime,
        model_id: Option<i64>,
    ) -> Result<Vec<PricingAdjustmentV1>, RateCardV1ReadError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let mut query = pricing_adjustment::table.into_boxed();
                        if let Some(model_id) = model_id {
                            query = query.filter(pricing_adjustment::dsl::model_id.eq(model_id));
                        }
                        let rows = diesel_async::RunQueryDsl::load::<(
                            i64,
                            i64,
                            String,
                            Option<String>,
                            i64,
                            i64,
                            i64,
                            Option<i64>,
                            i64,
                        )>(
                            query
                                .order((
                                    pricing_adjustment::dsl::starts_at.desc(),
                                    pricing_adjustment::dsl::id.desc(),
                                ))
                                .select((
                                    pricing_adjustment::dsl::id,
                                    pricing_adjustment::dsl::model_id,
                                    pricing_adjustment::dsl::name,
                                    pricing_adjustment::dsl::description,
                                    pricing_adjustment::dsl::factor_ppm,
                                    pricing_adjustment::dsl::starts_at,
                                    pricing_adjustment::dsl::ends_at,
                                    pricing_adjustment::dsl::stopped_at,
                                    pricing_adjustment::dsl::created_at,
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        rows.into_iter()
                            .map(|row| {
                                let adjustment = PricingAdjustmentV1 {
                                    id: row.0,
                                    model_id: row.1,
                                    name: row.2,
                                    description: row.3,
                                    factor_ppm: row.4,
                                    starts_at: row.5,
                                    ends_at: row.6,
                                    stopped_at: row.7,
                                    created_at: row.8,
                                };
                                adjustment.validate()?;
                                Ok(adjustment)
                            })
                            .collect::<Result<Vec<_>, RateCardV1ReadError>>()
                    })
                })
            })
            .await
    }

    pub async fn resolve_adjustment(
        database: &DatabaseRuntime,
        model_id: i64,
        pricing_at: i64,
    ) -> Result<Option<PricingAdjustmentV1>, RateCardV1ReadError> {
        Ok(Self::list_adjustments(database, Some(model_id))
            .await?
            .into_iter()
            .find(|adjustment| {
                adjustment.starts_at <= pricing_at && pricing_at < adjustment.effective_end()
            }))
    }
}

async fn load_cards(
    database: &DatabaseRuntime,
    only_rate_card_id: Option<i64>,
) -> Result<Vec<RateCardAggregateV1>, RateCardV1ReadError> {
    database
        .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    let mut root_query = rate_card::table.into_boxed();
                    if let Some(rate_card_id) = only_rate_card_id {
                        root_query = root_query.filter(rate_card::dsl::id.eq(rate_card_id));
                    }
                    let roots = diesel_async::RunQueryDsl::load::<(
                        i64,
                        String,
                        String,
                        Option<String>,
                        DbModelKind,
                        String,
                        Option<i64>,
                        i64,
                        i64,
                        i64,
                    )>(
                        root_query.order(rate_card::dsl::id.asc()).select((
                            rate_card::dsl::id,
                            rate_card::dsl::name_key,
                            rate_card::dsl::name,
                            rate_card::dsl::description,
                            rate_card::dsl::model_kind,
                            rate_card::dsl::currency_code,
                            rate_card::dsl::archived_at,
                            rate_card::dsl::revision,
                            rate_card::dsl::created_at,
                            rate_card::dsl::updated_at,
                        )),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)?;
                    let card_ids = roots.iter().map(|row| row.0).collect::<Vec<_>>();
                    let version_rows = if card_ids.is_empty() {
                        Vec::new()
                    } else {
                        diesel_async::RunQueryDsl::load::<(
                            i64,
                            i64,
                            i64,
                            i64,
                            i16,
                            String,
                            Vec<u8>,
                            Option<i64>,
                            Option<String>,
                            i64,
                        )>(
                            rate_card_version::table
                                .filter(rate_card_version::dsl::rate_card_id.eq_any(&card_ids))
                                .order((
                                    rate_card_version::dsl::rate_card_id.asc(),
                                    rate_card_version::dsl::version_no.asc(),
                                ))
                                .select((
                                    rate_card_version::dsl::id,
                                    rate_card_version::dsl::rate_card_id,
                                    rate_card_version::dsl::version_no,
                                    rate_card_version::dsl::effective_from,
                                    rate_card_version::dsl::pricing_schema_version,
                                    rate_card_version::dsl::pricing_payload,
                                    rate_card_version::dsl::payload_hash,
                                    rate_card_version::dsl::cancelled_at,
                                    rate_card_version::dsl::cancellation_reason,
                                    rate_card_version::dsl::created_at,
                                )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?
                    };
                    let mut versions = BTreeMap::<i64, Vec<RateCardVersionV1>>::new();
                    for row in version_rows {
                        versions.entry(row.1).or_default().push(RateCardVersionV1 {
                            id: row.0,
                            rate_card_id: row.1,
                            version_no: row.2,
                            effective_from: row.3,
                            pricing_schema_version: u32::try_from(row.4)
                                .map_err(|_| RateCardV1ReadError::InvalidPersistedData)?,
                            pricing_payload: row.5,
                            payload_hash: ContentDigest::try_from_slice(&row.6)
                                .map_err(|_| RateCardV1ReadError::InvalidPersistedData)?,
                            cancelled_at: row.7,
                            cancellation_reason: row.8,
                            created_at: row.9,
                        });
                    }
                    let now = Utc::now().timestamp_millis();
                    roots
                        .into_iter()
                        .map(|row| {
                            let aggregate = RateCardAggregateV1 {
                                root: RateCardRootV1 {
                                    id: row.0,
                                    name_key: row.1,
                                    name: row.2,
                                    description: row.3,
                                    model_kind: row.4.into(),
                                    currency_code: CurrencyCode::parse(&row.5)
                                        .map_err(|_| RateCardV1ReadError::InvalidPersistedData)?,
                                    archived_at: row.6,
                                    revision: row.7,
                                    created_at: row.8,
                                    updated_at: row.9,
                                },
                                versions: versions.remove(&row.0).unwrap_or_default(),
                            };
                            aggregate.validate(now)?;
                            Ok(aggregate)
                        })
                        .collect::<Result<Vec<_>, RateCardV1ReadError>>()
                })
            })
        })
        .await
}
