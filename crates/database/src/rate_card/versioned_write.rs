use thiserror::Error;

use crate::error::PersistenceError;
use crate::runtime::{DatabaseRuntime, DatabaseWorkload, db_execute as async_db_execute};
use cyder_domain::cost::rate_card::{
    PricingAdjustmentV1, RateCardAggregateV1, RateCardCancellationPlanV1, RateCardRootV1,
    RateCardVersionPlanV1,
};

pub(crate) mod _postgres_model {}
pub(crate) mod _sqlite_model {}

#[derive(Debug, Error)]
pub enum RateCardV1WriteError {
    #[error(transparent)]
    Persistence(#[from] PersistenceError),
    #[error("Rate Card revision changed before commit")]
    RevisionConflict,
    #[error("Rate Card already has a live future Version")]
    FutureVersionExists,
    #[error("Rate Card pricing payload is invalid")]
    InvalidPayload,
    #[error("Rate Card Version cannot be cancelled")]
    CancellationNotAllowed,
    #[error("Rate Card cannot be physically deleted")]
    DeleteNotAllowed,
    #[error("Pricing Adjustment is invalid or overlaps")]
    InvalidAdjustment,
}

impl From<diesel::result::Error> for RateCardV1WriteError {
    fn from(error: diesel::result::Error) -> Self {
        Self::Persistence(PersistenceError::from(error))
    }
}

pub struct RateCardV1Writer;

impl RateCardV1Writer {
    pub async fn create_root_with_version(
        database: &DatabaseRuntime,
        mut root: RateCardRootV1,
        plan: RateCardVersionPlanV1,
    ) -> Result<i64, RateCardV1WriteError> {
        let RateCardVersionPlanV1::Create {
            expected_revision,
            new_revision,
            version,
        } = plan;
        if expected_revision != root.revision
            || version.rate_card_id != root.id
            || new_revision != expected_revision.saturating_add(1)
        {
            return Err(RateCardV1WriteError::InvalidPayload);
        }
        root.revision = new_revision;
        root.updated_at = version.created_at;
        RateCardAggregateV1 {
            root: root.clone(),
            versions: vec![version.clone()],
        }
        .validate(version.created_at)
        .map_err(|_| RateCardV1WriteError::InvalidPayload)?;
        let version_id = version.id;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card::table).values((
                                    rate_card::dsl::id.eq(root.id),
                                    rate_card::dsl::name_key.eq(&root.name_key),
                                    rate_card::dsl::name.eq(&root.name),
                                    rate_card::dsl::description.eq(&root.description),
                                    rate_card::dsl::model_kind.eq(model_kind_name(root.model_kind)),
                                    rate_card::dsl::currency_code.eq(root.currency_code.as_str()),
                                    rate_card::dsl::archived_at.eq(root.archived_at),
                                    rate_card::dsl::revision.eq(root.revision),
                                    rate_card::dsl::created_at.eq(root.created_at),
                                    rate_card::dsl::updated_at.eq(root.updated_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card_version::table).values((
                                    rate_card_version::dsl::id.eq(version.id),
                                    rate_card_version::dsl::rate_card_id.eq(version.rate_card_id),
                                    rate_card_version::dsl::version_no.eq(version.version_no),
                                    rate_card_version::dsl::effective_from
                                        .eq(version.effective_from),
                                    rate_card_version::dsl::pricing_schema_version
                                        .eq(i16::try_from(version.pricing_schema_version)
                                            .map_err(|_| RateCardV1WriteError::InvalidPayload)?),
                                    rate_card_version::dsl::pricing_payload
                                        .eq(&version.pricing_payload),
                                    rate_card_version::dsl::payload_hash
                                        .eq(version.payload_hash.as_bytes().as_slice()),
                                    rate_card_version::dsl::cancelled_at.eq(version.cancelled_at),
                                    rate_card_version::dsl::cancellation_reason
                                        .eq(&version.cancellation_reason),
                                    rate_card_version::dsl::created_at.eq(version.created_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            Ok(version_id)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn create_root(
        database: &DatabaseRuntime,
        root: RateCardRootV1,
    ) -> Result<(), RateCardV1WriteError> {
        RateCardAggregateV1 {
            root: root.clone(),
            versions: Vec::new(),
        }
        .validate(root.created_at)
        .map_err(|_| RateCardV1WriteError::InvalidPayload)?;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::execute(
                            diesel::insert_into(rate_card::table).values((
                                rate_card::dsl::id.eq(root.id),
                                rate_card::dsl::name_key.eq(&root.name_key),
                                rate_card::dsl::name.eq(&root.name),
                                rate_card::dsl::description.eq(&root.description),
                                rate_card::dsl::model_kind.eq(model_kind_name(root.model_kind)),
                                rate_card::dsl::currency_code.eq(root.currency_code.as_str()),
                                rate_card::dsl::archived_at.eq(root.archived_at),
                                rate_card::dsl::revision.eq(root.revision),
                                rate_card::dsl::created_at.eq(root.created_at),
                                rate_card::dsl::updated_at.eq(root.updated_at),
                            )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        Ok(())
                    })
                })
            })
            .await
    }

    pub async fn update_metadata(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_revision: i64,
        name_key: String,
        name: String,
        description: Option<String>,
        now: i64,
    ) -> Result<bool, RateCardV1WriteError> {
        let new_revision = expected_revision
            .checked_add(1)
            .ok_or(RateCardV1WriteError::RevisionConflict)?;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let current =
                            diesel_async::RunQueryDsl::first::<(String, String, Option<String>)>(
                                rate_card::table
                                    .filter(rate_card::dsl::id.eq(rate_card_id))
                                    .filter(rate_card::dsl::revision.eq(expected_revision))
                                    .select((
                                        rate_card::dsl::name_key,
                                        rate_card::dsl::name,
                                        rate_card::dsl::description,
                                    )),
                                &mut **conn,
                            )
                            .await
                            .optional()
                            .map_err(PersistenceError::from)?
                            .ok_or(RateCardV1WriteError::RevisionConflict)?;
                        if current == (name_key.clone(), name.clone(), description.clone()) {
                            return Ok(false);
                        }
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                rate_card::table
                                    .filter(rate_card::dsl::id.eq(rate_card_id))
                                    .filter(rate_card::dsl::revision.eq(expected_revision)),
                            )
                            .set((
                                rate_card::dsl::name_key.eq(name_key),
                                rate_card::dsl::name.eq(name),
                                rate_card::dsl::description.eq(description),
                                rate_card::dsl::revision.eq(new_revision),
                                rate_card::dsl::updated_at.eq(now),
                            )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if affected != 1 {
                            return Err(RateCardV1WriteError::RevisionConflict);
                        }
                        Ok(true)
                    })
                })
            })
            .await
    }

    pub async fn create_version(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        plan: RateCardVersionPlanV1,
    ) -> Result<i64, RateCardV1WriteError> {
        let RateCardVersionPlanV1::Create {
            expected_revision,
            new_revision,
            version,
        } = plan;
        let version_id = version.id;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            if version.effective_from > version.created_at {
                                let existing_future = diesel_async::RunQueryDsl::first::<i64>(
                                    rate_card_version::table
                                        .filter(
                                            rate_card_version::dsl::rate_card_id.eq(rate_card_id),
                                        )
                                        .filter(rate_card_version::dsl::cancelled_at.is_null())
                                        .filter(
                                            rate_card_version::dsl::effective_from
                                                .gt(version.created_at),
                                        )
                                        .select(diesel::dsl::count_star()),
                                    &mut *conn,
                                )
                                .await
                                .map_err(PersistenceError::from)?;
                                if existing_future != 0 {
                                    return Err(RateCardV1WriteError::FutureVersionExists);
                                }
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(rate_card_version::table).values((
                                    rate_card_version::dsl::id.eq(version.id),
                                    rate_card_version::dsl::rate_card_id.eq(version.rate_card_id),
                                    rate_card_version::dsl::version_no.eq(version.version_no),
                                    rate_card_version::dsl::effective_from
                                        .eq(version.effective_from),
                                    rate_card_version::dsl::pricing_schema_version
                                        .eq(i16::try_from(version.pricing_schema_version)
                                            .map_err(|_| RateCardV1WriteError::InvalidPayload)?),
                                    rate_card_version::dsl::pricing_payload
                                        .eq(&version.pricing_payload),
                                    rate_card_version::dsl::payload_hash
                                        .eq(version.payload_hash.as_bytes().as_slice()),
                                    rate_card_version::dsl::cancelled_at.eq(version.cancelled_at),
                                    rate_card_version::dsl::cancellation_reason
                                        .eq(&version.cancellation_reason),
                                    rate_card_version::dsl::created_at.eq(version.created_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let affected = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card::table
                                        .filter(rate_card::dsl::id.eq(rate_card_id))
                                        .filter(rate_card::dsl::revision.eq(expected_revision))
                                        .filter(rate_card::dsl::archived_at.is_null()),
                                )
                                .set((
                                    rate_card::dsl::revision.eq(new_revision),
                                    rate_card::dsl::updated_at.eq(version.created_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if affected != 1 {
                                return Err(RateCardV1WriteError::RevisionConflict);
                            }
                            Ok(version_id)
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn cancel_version(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        plan: RateCardCancellationPlanV1,
    ) -> Result<(), RateCardV1WriteError> {
        let RateCardCancellationPlanV1::Cancel {
            expected_revision,
            new_revision,
            version_id,
            cancelled_at,
            reason,
        } = plan;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let cancelled = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card_version::table
                                        .filter(rate_card_version::dsl::id.eq(version_id))
                                        .filter(
                                            rate_card_version::dsl::rate_card_id.eq(rate_card_id),
                                        )
                                        .filter(rate_card_version::dsl::cancelled_at.is_null())
                                        .filter(
                                            rate_card_version::dsl::effective_from.gt(cancelled_at),
                                        ),
                                )
                                .set((
                                    rate_card_version::dsl::cancelled_at.eq(Some(cancelled_at)),
                                    rate_card_version::dsl::cancellation_reason.eq(Some(reason)),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if cancelled != 1 {
                                return Err(RateCardV1WriteError::CancellationNotAllowed);
                            }
                            let root = diesel_async::RunQueryDsl::execute(
                                diesel::update(
                                    rate_card::table
                                        .filter(rate_card::dsl::id.eq(rate_card_id))
                                        .filter(rate_card::dsl::revision.eq(expected_revision)),
                                )
                                .set((
                                    rate_card::dsl::revision.eq(new_revision),
                                    rate_card::dsl::updated_at.eq(cancelled_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if root != 1 {
                                return Err(RateCardV1WriteError::RevisionConflict);
                            }
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn archive(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_revision: i64,
        now: i64,
    ) -> Result<(), RateCardV1WriteError> {
        let new_revision = expected_revision
            .checked_add(1)
            .ok_or(RateCardV1WriteError::RevisionConflict)?;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                rate_card::table
                                    .filter(rate_card::dsl::id.eq(rate_card_id))
                                    .filter(rate_card::dsl::revision.eq(expected_revision))
                                    .filter(rate_card::dsl::archived_at.is_null()),
                            )
                            .set((
                                rate_card::dsl::archived_at.eq(Some(now)),
                                rate_card::dsl::revision.eq(new_revision),
                                rate_card::dsl::updated_at.eq(now),
                            )),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if affected != 1 {
                            return Err(RateCardV1WriteError::RevisionConflict);
                        }
                        Ok(())
                    })
                })
            })
            .await
    }

    pub async fn delete_never_effective(
        database: &DatabaseRuntime,
        rate_card_id: i64,
        expected_revision: i64,
        now: i64,
    ) -> Result<(), RateCardV1WriteError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let root_matches = diesel_async::RunQueryDsl::first::<i64>(
                                rate_card::table
                                    .filter(rate_card::dsl::id.eq(rate_card_id))
                                    .filter(rate_card::dsl::revision.eq(expected_revision))
                                    .select(diesel::dsl::count_star()),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let effective_versions = diesel_async::RunQueryDsl::first::<i64>(
                                rate_card_version::table
                                    .filter(rate_card_version::dsl::rate_card_id.eq(rate_card_id))
                                    .filter(rate_card_version::dsl::cancelled_at.is_null())
                                    .filter(rate_card_version::dsl::effective_from.le(now))
                                    .select(diesel::dsl::count_star()),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let live_future = diesel_async::RunQueryDsl::first::<i64>(
                                rate_card_version::table
                                    .filter(rate_card_version::dsl::rate_card_id.eq(rate_card_id))
                                    .filter(rate_card_version::dsl::cancelled_at.is_null())
                                    .filter(rate_card_version::dsl::effective_from.gt(now))
                                    .select(diesel::dsl::count_star()),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let bindings = diesel_async::RunQueryDsl::first::<i64>(
                                model::table
                                    .filter(model::dsl::current_rate_card_id.eq(rate_card_id))
                                    .select(diesel::dsl::count_star()),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            let facts = diesel_async::RunQueryDsl::first::<i64>(
                                cost_fact::table
                                    .filter(cost_fact::dsl::rate_card_id.eq(rate_card_id))
                                    .select(diesel::dsl::count_star()),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if root_matches != 1
                                || effective_versions != 0
                                || live_future != 0
                                || bindings != 0
                                || facts != 0
                            {
                                return Err(RateCardV1WriteError::DeleteNotAllowed);
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::delete(
                                    rate_card_version::table.filter(
                                        rate_card_version::dsl::rate_card_id.eq(rate_card_id),
                                    ),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            diesel_async::RunQueryDsl::execute(
                                diesel::delete(
                                    rate_card::table.filter(rate_card::dsl::id.eq(rate_card_id)),
                                ),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await
    }
}

pub struct PricingAdjustmentWriter;

impl PricingAdjustmentWriter {
    pub async fn create(
        database: &DatabaseRuntime,
        adjustment: PricingAdjustmentV1,
    ) -> Result<(), RateCardV1WriteError> {
        adjustment
            .validate()
            .map_err(|_| RateCardV1WriteError::InvalidAdjustment)?;
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel_async::AsyncConnection;
                        conn.transaction(async move |conn| {
                            let overlap = diesel_async::RunQueryDsl::first::<i64>(
                                pricing_adjustment::table
                                    .filter(
                                        pricing_adjustment::dsl::model_id.eq(adjustment.model_id),
                                    )
                                    .filter(
                                        pricing_adjustment::dsl::starts_at.lt(adjustment
                                            .stopped_at
                                            .unwrap_or(adjustment.ends_at)),
                                    )
                                    .filter(
                                        diesel::dsl::sql::<diesel::sql_types::BigInt>(
                                            "COALESCE(stopped_at, ends_at)",
                                        )
                                        .gt(adjustment.starts_at),
                                    )
                                    .select(diesel::dsl::count_star()),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            if overlap != 0 {
                                return Err(RateCardV1WriteError::InvalidAdjustment);
                            }
                            diesel_async::RunQueryDsl::execute(
                                diesel::insert_into(pricing_adjustment::table).values((
                                    pricing_adjustment::dsl::id.eq(adjustment.id),
                                    pricing_adjustment::dsl::model_id.eq(adjustment.model_id),
                                    pricing_adjustment::dsl::name.eq(&adjustment.name),
                                    pricing_adjustment::dsl::description
                                        .eq(&adjustment.description),
                                    pricing_adjustment::dsl::factor_ppm.eq(adjustment.factor_ppm),
                                    pricing_adjustment::dsl::starts_at.eq(adjustment.starts_at),
                                    pricing_adjustment::dsl::ends_at.eq(adjustment.ends_at),
                                    pricing_adjustment::dsl::stopped_at.eq(adjustment.stopped_at),
                                    pricing_adjustment::dsl::created_at.eq(adjustment.created_at),
                                )),
                                &mut *conn,
                            )
                            .await
                            .map_err(PersistenceError::from)?;
                            Ok(())
                        })
                        .await
                    })
                })
            })
            .await
    }

    pub async fn stop(
        database: &DatabaseRuntime,
        adjustment_id: i64,
        stopped_at: i64,
    ) -> Result<(), RateCardV1WriteError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::update(
                                pricing_adjustment::table
                                    .filter(pricing_adjustment::dsl::id.eq(adjustment_id))
                                    .filter(pricing_adjustment::dsl::stopped_at.is_null())
                                    .filter(pricing_adjustment::dsl::starts_at.le(stopped_at))
                                    .filter(pricing_adjustment::dsl::ends_at.gt(stopped_at)),
                            )
                            .set(pricing_adjustment::dsl::stopped_at.eq(Some(stopped_at))),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if affected != 1 {
                            return Err(RateCardV1WriteError::InvalidAdjustment);
                        }
                        Ok(())
                    })
                })
            })
            .await
    }

    pub async fn delete_before_start(
        database: &DatabaseRuntime,
        adjustment_id: i64,
        now: i64,
    ) -> Result<(), RateCardV1WriteError> {
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        let affected = diesel_async::RunQueryDsl::execute(
                            diesel::delete(
                                pricing_adjustment::table
                                    .filter(pricing_adjustment::dsl::id.eq(adjustment_id))
                                    .filter(pricing_adjustment::dsl::starts_at.gt(now)),
                            ),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)?;
                        if affected != 1 {
                            return Err(RateCardV1WriteError::DeleteNotAllowed);
                        }
                        Ok(())
                    })
                })
            })
            .await
    }
}

fn model_kind_name(kind: cyder_domain::enums::ModelKind) -> &'static str {
    match kind {
        cyder_domain::enums::ModelKind::Chat => "CHAT",
        cyder_domain::enums::ModelKind::Embedding => "EMBEDDING",
        cyder_domain::enums::ModelKind::Rerank => "RERANK",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TestDatabase;
    use cyder_domain::{
        cost::rate_card::{
            CurrencyCode, PriceBandV1, PriceItemV1, PriceProfileV1, PricingPayloadV1,
            ValidatedPricingPayloadV1,
        },
        enums::ModelKind,
        usage::UsageMeter,
    };

    fn root_and_plan(
        root_id: i64,
        version_id: i64,
        name: &str,
    ) -> (RateCardRootV1, RateCardVersionPlanV1) {
        let root = RateCardRootV1 {
            id: root_id,
            name_key: name.to_lowercase(),
            name: name.to_string(),
            description: None,
            model_kind: ModelKind::Chat,
            currency_code: CurrencyCode::parse("USD").unwrap(),
            archived_at: None,
            revision: 0,
            created_at: 100,
            updated_at: 100,
        };
        let pricing = ValidatedPricingPayloadV1::try_new(
            ModelKind::Chat,
            PricingPayloadV1 {
                standard: Some(PriceProfileV1 {
                    base: PriceBandV1 {
                        min_total_input_tokens: 0,
                        items: vec![PriceItemV1 {
                            meter: UsageMeter::TokenUncachedInput,
                            amount_picos: 100,
                            pricing_quantity: 1,
                            charge_trigger: None,
                        }],
                    },
                    tiers: Vec::new(),
                }),
                scheduled: None,
            },
        )
        .unwrap();
        let plan = RateCardAggregateV1 {
            root: root.clone(),
            versions: Vec::new(),
        }
        .plan_version(0, version_id, 100, pricing, 100)
        .unwrap();
        (root, plan)
    }

    async fn assert_atomic_create_contract(database: &TestDatabase) {
        let (first_root, first_plan) = root_and_plan(97_801, 97_802, "R97 Atomic First");
        assert_eq!(
            RateCardV1Writer::create_root_with_version(
                database.runtime().as_ref(),
                first_root.clone(),
                first_plan,
            )
            .await
            .unwrap(),
            97_802
        );
        let persisted =
            super::super::RateCardV1Repository::get(database.runtime().as_ref(), 97_801)
                .await
                .unwrap();
        assert_eq!(persisted.root.revision, 1);
        assert_eq!(persisted.versions.len(), 1);
        assert_eq!(persisted.versions[0].rate_card_id, persisted.root.id);

        let (wrong_root, mut wrong_plan) = root_and_plan(97_803, 97_804, "R97 Wrong Association");
        let RateCardVersionPlanV1::Create { version, .. } = &mut wrong_plan;
        version.rate_card_id = 97_805;
        assert!(matches!(
            RateCardV1Writer::create_root_with_version(
                database.runtime().as_ref(),
                wrong_root,
                wrong_plan,
            )
            .await,
            Err(RateCardV1WriteError::InvalidPayload)
        ));

        let (rollback_root, duplicate_version_plan) =
            root_and_plan(97_806, 97_802, "R97 Atomic Rollback");
        assert!(matches!(
            RateCardV1Writer::create_root_with_version(
                database.runtime().as_ref(),
                rollback_root,
                duplicate_version_plan,
            )
            .await,
            Err(RateCardV1WriteError::Persistence(_))
        ));
        let cards = super::super::RateCardV1Repository::list(database.runtime().as_ref())
            .await
            .unwrap();
        assert_eq!(
            cards.len(),
            1,
            "failed Version insert must roll back its Root"
        );
        assert_eq!(cards[0].root.id, first_root.id);
    }

    #[tokio::test]
    async fn r97_sqlite_rate_card_root_and_first_version_are_atomic_and_owner_bound() {
        let database = TestDatabase::new_sqlite_default("r97-rate-card-atomic.sqlite").await;
        assert_atomic_create_contract(&database).await;
    }

    #[tokio::test]
    #[ignore = "requires the dedicated PostgreSQL 17 database"]
    async fn r97_postgres_rate_card_root_and_first_version_are_atomic_and_owner_bound() {
        const URL_ENV: &str = "CYDER_R1_POSTGRES_MIGRATION_SMOKE_URL";
        const DATABASE: &str = "cyder_r1_migration_smoke";
        let database_url = std::env::var(URL_ENV).unwrap_or_else(|_| {
            panic!("{URL_ENV} must point to the dedicated PostgreSQL database")
        });
        TestDatabase::reset_dedicated_postgres_schema(&database_url, DATABASE);
        let database = TestDatabase::new_postgres(&database_url).await;
        assert_atomic_create_contract(&database).await;
        drop(database);
        TestDatabase::reset_dedicated_postgres_schema(&database_url, DATABASE);
    }
}
