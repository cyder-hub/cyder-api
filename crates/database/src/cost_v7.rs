//! Current CostFact V7 persistence inside the terminal owner's transaction.
//! The only standalone write entry is a test-support fixture. No new cost tables.
use crate::{
    error::PersistenceError,
    terminal_v19::{TerminalStoreV19Error, decode_digest, enum_text, insert_cost_line, statement},
};
use cyder_domain::{
    cost::rating::v7::{
        ComponentRatingContextV6, CostFactV7, CostIssueV7, FrozenComponentPricingV2,
        RatingContextV6, rate_cost_fact_v7,
    },
    usage::v2::RequestUsageFact,
};
use diesel::{
    OptionalExtension, QueryableByName,
    backend::DieselReserveSpecialization,
    deserialize::FromSql,
    serialize::ToSql,
    sql_types::{BigInt, Binary, Bool, HasSqlType, Nullable, Text},
};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
#[derive(Clone, Debug)]
pub struct PreparedCostFactV7 {
    record_id: i64,
    persisted_at: i64,
    context: RatingContextV6,
    cost: CostFactV7,
}
impl PreparedCostFactV7 {
    pub fn try_new(
        record_id: i64,
        persisted_at: i64,
        usage: &RequestUsageFact,
        context: RatingContextV6,
        cost: CostFactV7,
    ) -> Result<Self, TerminalStoreV19Error> {
        if record_id <= 0
            || persisted_at < context.pricing_at()
            || rate_cost_fact_v7(usage, &context)
                .map_err(|_| TerminalStoreV19Error::InvalidInput)?
                != cost
        {
            return Err(TerminalStoreV19Error::InvalidInput);
        }
        Ok(Self {
            record_id,
            persisted_at,
            context,
            cost,
        })
    }
    pub fn cost(&self) -> &CostFactV7 {
        &self.cost
    }
    #[cfg(any(test, feature = "test-support"))]
    pub async fn persist_for_test(
        self,
        database: &crate::runtime::DatabaseRuntime,
    ) -> Result<(), TerminalStoreV19Error> {
        use crate::runtime::{DatabaseWorkload, db_execute as async_db_execute};
        database
            .run_domain_error(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(
                        connection as conn,
                        no_models,
                        write_transaction(TerminalStoreV19Error),
                        async move |conn| { insert_prepared_cost_v7(conn, &self).await }
                    )
                })
            })
            .await
    }
}
pub(crate) async fn insert_prepared_cost_v7<C>(
    conn: &mut C,
    prepared: &PreparedCostFactV7,
) -> Result<(), TerminalStoreV19Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    String: FromSql<Text, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
{
    let cost = &prepared.cost;
    let context = &prepared.context;
    let request=diesel_async::RunQueryDsl::get_result::<StoredRequest>(statement::Statement::new("SELECT request_id,persisted_at,evidence_schema_version FROM request_record WHERE record_id=$1").bind::<BigInt,_>(prepared.record_id),&mut *conn).await.map_err(PersistenceError::from)?;
    if request.request_id != cost.request_id()
        || request.persisted_at != prepared.persisted_at
        || request.evidence_schema_version != 21
    {
        return Err(TerminalStoreV19Error::InvalidInput);
    }

    // Share locks with adjustment lifecycle writes. Component order can reverse
    // the same model pair across requests, so acquire distinct models by ID first.
    let models = context
        .components()
        .iter()
        .map(|component| component.identity.model_id)
        .collect::<BTreeSet<_>>();
    for model_id in models {
        let locked = diesel_async::RunQueryDsl::execute(
            statement::Statement::new("UPDATE model SET revision=revision WHERE id=$1")
                .bind::<BigInt, _>(model_id),
            &mut *conn,
        )
        .await
        .map_err(PersistenceError::from)?;
        if locked != 1 {
            return Err(TerminalStoreV19Error::InvalidInput);
        }
    }

    let canonical = serde_json::to_vec(cost).map_err(|_| TerminalStoreV19Error::InvalidInput)?;
    let canonical_digest = Sha256::digest(canonical).to_vec();
    diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO cost_fact(request_record_id,schema_version,status,pricing_at,input_fingerprint,canonical_sha256,created_at) VALUES($1,$2,$3,$4,$5,$6,$7)").bind::<BigInt,_>(prepared.record_id).bind::<BigInt,_>(i64::from(cost.schema_version())).bind::<Text,_>(enum_text(&cost.status())?).bind::<BigInt,_>(cost.pricing_at()).bind::<Binary,_>(decode_digest(cost.input_digest())?).bind::<Binary,_>(canonical_digest).bind::<BigInt,_>(prepared.persisted_at), &mut *conn).await.map_err(PersistenceError::from)?;
    for component in cost.components() {
        let component_cost = component;
        let rating = context
            .component(component_cost.component_id)
            .ok_or(TerminalStoreV19Error::InvalidInput)?;
        verify_price(conn, rating, context.pricing_at()).await?;
        let card = component.rate_card_id;
        let version = component.rate_card_version_id;
        let profile = component
            .price_profile
            .as_ref()
            .map(enum_text)
            .transpose()?;
        let adjustment = match &rating.pricing {
            FrozenComponentPricingV2::Ready(price) => {
                price.adjustment.map(|value| value.adjustment_id)
            }
            FrozenComponentPricingV2::Unavailable(_) => None,
        };
        diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile,pricing_adjustment_id,adjustment_factor_ppm) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)").bind::<BigInt,_>(prepared.record_id).bind::<BigInt,_>(i64::from(component_cost.component_id)).bind::<Text,_>(enum_text(&component_cost.status)?).bind::<Text,_>(component_cost.accounting_mode().as_str()).bind::<Text,_>(enum_text(&component_cost.scene)?).bind::<Nullable<Text>,_>(component_cost.currency.as_ref().map(|v|v.as_str())).bind::<Nullable<BigInt>,_>(component_cost.pre_adjustment_amount_picos).bind::<Nullable<BigInt>,_>(component_cost.adjusted_amount_picos).bind::<Nullable<BigInt>,_>(card).bind::<Nullable<BigInt>,_>(version).bind::<Nullable<Text>,_>(profile.as_deref()).bind::<Nullable<BigInt>,_>(adjustment).bind::<Nullable<BigInt>,_>(component_cost.adjustment_factor_ppm), &mut *conn).await.map_err(PersistenceError::from)?;
        if let Some(schedule) = &component.schedule {
            diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO cost_component_schedule_ref(request_record_id,component_ordinal,rate_card_id,rate_card_version_id,schedule_id,schedule_version_id,schedule_sha256,matched) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                .bind::<BigInt,_>(prepared.record_id).bind::<BigInt,_>(i64::from(component_cost.component_id))
                .bind::<BigInt,_>(card.ok_or(TerminalStoreV19Error::InvalidInput)?)
                .bind::<BigInt,_>(version.ok_or(TerminalStoreV19Error::InvalidInput)?)
                .bind::<BigInt,_>(schedule.schedule_id).bind::<BigInt,_>(schedule.version_id)
                .bind::<Binary,_>(decode_digest(&schedule.digest)?)
                .bind::<Bool,_>(schedule.matched), &mut *conn).await.map_err(PersistenceError::from)?;
        }
        for line in &component_cost.lines {
            insert_cost_line(conn, prepared.record_id, component_cost.component_id, line).await?;
        }
        for (ordinal, issue) in component_cost.issues.iter().enumerate() {
            let code = match issue {
                CostIssueV7::Calculation(value) => enum_text(&value.code)?,
                CostIssueV7::PriceUnavailable { .. } => "PRICE_UNAVAILABLE".to_owned(),
                CostIssueV7::KnownDispatchPriceUnavailable(_) => {
                    "KNOWN_DISPATCH_PRICE_UNAVAILABLE".to_owned()
                }
            };
            let detail =
                serde_json::to_string(issue).map_err(|_| TerminalStoreV19Error::InvalidInput)?;
            diesel_async::RunQueryDsl::execute(statement::Statement::new("INSERT INTO cost_issue(request_record_id,component_ordinal,issue_ordinal,code,detail) VALUES($1,$2,$3,$4,$5)").bind::<BigInt,_>(prepared.record_id).bind::<BigInt,_>(i64::from(component_cost.component_id)).bind::<BigInt,_>(i64::try_from(ordinal).map_err(|_|TerminalStoreV19Error::InvalidInput)?).bind::<Text,_>(code).bind::<Nullable<Text>,_>(Some(detail.as_str())), &mut *conn).await.map_err(PersistenceError::from)?;
        }
    }
    Ok(())
}
#[derive(QueryableByName)]
struct StoredPrice {
    #[diesel(sql_type=BigInt)]
    effective_from: i64,
    #[diesel(sql_type=BigInt)]
    pricing_schema_version: i64,
    #[diesel(sql_type=Nullable<BigInt>)]
    schedule_id: Option<i64>,
    #[diesel(sql_type=Text)]
    pricing_payload: String,
    #[diesel(sql_type=Binary)]
    payload_hash: Vec<u8>,
    #[diesel(sql_type=Text)]
    billing_scene: String,
    #[diesel(sql_type=Text)]
    currency_code: String,
}
async fn verify_price<C>(
    conn: &mut C,
    component: &ComponentRatingContextV6,
    pricing_at: i64,
) -> Result<(), TerminalStoreV19Error>
where
    C: diesel_async::AsyncConnection + Send,
    for<'a> &'a mut C: diesel_async::RunQueryDsl<C>,
    C::Backend: 'static
        + DieselReserveSpecialization
        + HasSqlType<BigInt>
        + HasSqlType<Binary>
        + HasSqlType<Bool>
        + HasSqlType<Text>,
    i64: ToSql<BigInt, C::Backend> + FromSql<BigInt, C::Backend>,
    String: FromSql<Text, C::Backend>,
    bool: ToSql<Bool, C::Backend>,
    str: ToSql<Text, C::Backend>,
    Vec<u8>: ToSql<Binary, C::Backend> + FromSql<Binary, C::Backend>,
{
    let profile = &component.profile;
    let matched=diesel_async::RunQueryDsl::get_result::<MatchingRow>(statement::Statement::new("SELECT COUNT(*) AS matching FROM model_billing_profile_version v JOIN model_billing_profile p ON p.id=v.profile_id WHERE v.id=$1 AND v.profile_id=$2 AND v.model_id=$3 AND p.model_id=$3 AND p.billing_scene=$4 AND v.accounting_mode=$5 AND (v.rate_card_id=$6 OR (v.rate_card_id IS NULL AND $6 IS NULL))")
        .bind::<BigInt,_>(profile.profile_version_id).bind::<BigInt,_>(profile.profile_id).bind::<BigInt,_>(component.identity.model_id).bind::<Text,_>(enum_text(&component.identity.scene)?).bind::<Text,_>(profile.accounting_mode.as_str()).bind::<Nullable<BigInt>,_>(profile.rate_card_id),&mut *conn).await.map_err(PersistenceError::from)?;
    if matched.matching != 1 {
        return Err(TerminalStoreV19Error::InvalidInput);
    }
    if let Some(cyder_domain::cost::rating::v4::FrozenFxConversionV2::Rate {
        fx_rate_fact_id,
        base_currency,
        quote_currency,
        ratio,
        observed_at,
    }) = &component.wallet_fx
    {
        let actual=diesel_async::RunQueryDsl::get_result::<StoredFx>(statement::Statement::new("SELECT f.base_currency,f.quote_currency,f.rate_numerator,f.rate_denominator,f.effective_at,o.observed_at FROM fx_rate_fact f JOIN fx_rate_observation o ON o.id=f.observation_id WHERE f.id=$1").bind::<BigInt,_>(*fx_rate_fact_id),&mut *conn).await.optional().map_err(PersistenceError::from)?.ok_or(TerminalStoreV19Error::InvalidInput)?;
        let actual_ratio =
            cyder_domain::fx::FxRatio::try_new(actual.rate_numerator, actual.rate_denominator)
                .map_err(|_| TerminalStoreV19Error::InvalidInput)?;
        if actual.base_currency != base_currency.as_str()
            || actual.quote_currency != quote_currency.as_str()
            || actual_ratio != *ratio
            || actual.observed_at != *observed_at
            || actual.observed_at > pricing_at
            || actual.effective_at > pricing_at
        {
            return Err(TerminalStoreV19Error::InvalidInput);
        }
    }
    let FrozenComponentPricingV2::Ready(price) = &component.pricing else {
        return Ok(());
    };
    let row=diesel_async::RunQueryDsl::get_result::<StoredPrice>(statement::Statement::new("SELECT v.effective_from,v.pricing_schema_version,v.schedule_id,v.pricing_payload,v.canonical_sha256 AS payload_hash,r.billing_scene,r.currency_code FROM rate_card_version v JOIN rate_card r ON r.id=v.rate_card_id WHERE v.id=$1 AND v.rate_card_id=$2")
        .bind::<BigInt,_>(price.version_id()).bind::<BigInt,_>(price.rate_card_id()),&mut *conn).await.map_err(PersistenceError::from)?;
    if let Some(adjustment) = price.adjustment {
        // Dispatch already froze this adjustment. A subsequent stop, including
        // one in the same millisecond, cannot change its immutable pricing terms.
        let matched=diesel_async::RunQueryDsl::get_result::<MatchingRow>(statement::Statement::new("SELECT COUNT(*) AS matching FROM pricing_adjustment WHERE id=$1 AND model_id=$2 AND factor_ppm=$3 AND starts_at<=$4 AND $4<ends_at")
            .bind::<BigInt,_>(adjustment.adjustment_id).bind::<BigInt,_>(component.identity.model_id).bind::<BigInt,_>(adjustment.factor_ppm).bind::<BigInt,_>(pricing_at),&mut *conn).await.map_err(PersistenceError::from)?;
        if matched.matching != 1 {
            return Err(TerminalStoreV19Error::InvalidInput);
        }
    }
    if let Some(schedule) = price.schedule() {
        let actual=diesel_async::RunQueryDsl::get_result::<StoredCalendar>(statement::Statement::new("SELECT effective_from,CAST(schema_version AS BIGINT) AS schema_version,schedule_payload,canonical_sha256 FROM pricing_schedule_version WHERE id=$1 AND schedule_id=$2")
            .bind::<BigInt,_>(schedule.version_id).bind::<BigInt,_>(schedule.schedule_id),&mut *conn).await.map_err(PersistenceError::from)?;
        let payload = cyder_domain::cost::pricing_schedule::ValidatedPricingScheduleV1::try_new(
            serde_json::from_str(&actual.schedule_payload)
                .map_err(|_| TerminalStoreV19Error::InvalidInput)?,
        )
        .map_err(|_| TerminalStoreV19Error::InvalidInput)?;
        let preview = payload
            .preview_at(
                pricing_at,
                Some(schedule.schedule_id),
                Some(schedule.version_id),
            )
            .map_err(|_| TerminalStoreV19Error::InvalidInput)?;
        if actual.schema_version != 1
            || actual.effective_from != schedule.effective_from
            || schedule.pricing_at != pricing_at
            || actual.schedule_payload != payload.canonical()
            || actual.canonical_sha256.as_slice() != payload.digest().as_bytes()
            || payload.digest().to_hex() != schedule.digest
            || preview.matched != schedule.matched
            || preview.reason != schedule.reason
        {
            return Err(TerminalStoreV19Error::InvalidInput);
        }
    }
    let card = &price.rate_card;
    if row.effective_from != card.effective_from()
        || row.pricing_schema_version != 4
        || row.schedule_id != card.pricing().schedule_id()
        || row.pricing_payload != card.pricing().canonical()
        || row.payload_hash.as_slice() != card.pricing().digest().as_bytes().as_slice()
        || row.billing_scene != enum_text(&component.identity.scene)?
        || row.currency_code != card.currency().as_str()
    {
        return Err(TerminalStoreV19Error::InvalidInput);
    }
    Ok(())
}

#[derive(QueryableByName)]
struct StoredRequest {
    #[diesel(sql_type=Text)]
    request_id: String,
    #[diesel(sql_type=BigInt)]
    persisted_at: i64,
    #[diesel(sql_type=BigInt)]
    evidence_schema_version: i64,
}

#[derive(QueryableByName)]
struct MatchingRow {
    #[diesel(sql_type=BigInt)]
    matching: i64,
}

#[derive(QueryableByName)]
struct StoredCalendar {
    #[diesel(sql_type=BigInt)]
    effective_from: i64,
    #[diesel(sql_type=BigInt)]
    schema_version: i64,
    #[diesel(sql_type=Text)]
    schedule_payload: String,
    #[diesel(sql_type=Binary)]
    canonical_sha256: Vec<u8>,
}

#[derive(QueryableByName)]
struct StoredFx {
    #[diesel(sql_type=Text)]
    base_currency: String,
    #[diesel(sql_type=Text)]
    quote_currency: String,
    #[diesel(sql_type=BigInt)]
    rate_numerator: i64,
    #[diesel(sql_type=BigInt)]
    rate_denominator: i64,
    #[diesel(sql_type=BigInt)]
    effective_at: i64,
    #[diesel(sql_type=BigInt)]
    observed_at: i64,
}
