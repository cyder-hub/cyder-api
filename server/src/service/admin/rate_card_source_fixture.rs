//! Explicit Source pricing fixtures, absent from production builds.
use super::*;
use cyder_domain::cost::rate_card::v2::{
    PRICING_V2_SCHEMA_VERSION, RateCardAggregateV2, RateCardRootV2, RateCardVersionV2,
    ValidatedPricingPayloadV2,
};
#[derive(Debug, Clone)]
pub struct CreateRateCardInput {
    pub name: String,
    pub description: Option<String>,
    pub scene: BillingScene,
    pub currency_code: String,
    pub effective_from: i64,
    pub pricing: cyder_domain::cost::rate_card::v2::PricingPayloadV2,
}
#[derive(Debug, Clone)]
pub struct LegacyRateCardDetail {
    pub id: i64,
    pub revision: i64,
    pub versions: Vec<RateCardVersionV2>,
}
impl RateCardAdminService {
    #[cfg(test)]
    pub async fn create(
        &self,
        input: CreateRateCardInput,
    ) -> Result<LegacyRateCardDetail, RateCardAdminError> {
        let database = self.mutation_runner.database();
        let now = chrono::Utc::now().timestamp_millis().max(0);
        let id = database.id_generator().generate_id();
        let version_id = database.id_generator().generate_id();
        let currency_code = CurrencyCode::parse(&input.currency_code)
            .map_err(|error| RateCardAdminError::InvalidInput(Some(error.to_string())))?;
        let pricing = ValidatedPricingPayloadV2::try_new(input.scene, input.pricing)?;
        if input.effective_from < now {
            return Err(RateCardV2Error::InvalidTimeline.into());
        }
        let aggregate = RateCardAggregateV2 {
            root: RateCardRootV2 {
                id,
                name_key: input.name.trim().to_lowercase(),
                name: input.name,
                description: input.description,
                scene: input.scene,
                currency_code,
                archived_at: None,
                revision: 0,
                created_at: now,
                updated_at: now,
            },
            versions: vec![RateCardVersionV2 {
                id: version_id,
                rate_card_id: id,
                version_no: 1,
                effective_from: input.effective_from,
                pricing_schema_version: PRICING_V2_SCHEMA_VERSION,
                pricing_payload: pricing.canonical().to_string(),
                payload_hash: pricing.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: now,
            }],
        };
        aggregate.validate(now)?;
        let detail = LegacyRateCardDetail {
            id,
            revision: aggregate.root.revision,
            versions: aggregate.versions.clone(),
        };
        self.write(async move {
            CatalogV2Repository::insert_rate_card(&database, aggregate, now).await?;
            Ok(())
        })
        .await?;
        Ok(detail)
    }
}
