//! Native catalog used by personal history reads.
use cyder_domain::{cost::rate_card::*, model::BillingScene};
pub fn sql() -> String {
    let payload: PricingPayload = serde_json::from_str(r#"{"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":100},"charge_trigger":"UPSTREAM_SUCCESS"}]},"tiers":[]},"scheduled":null}"#).unwrap();
    let price =
        ValidatedPricingPayload::try_new(BillingScene::Conversation, None, payload).unwrap();
    include_str!("personal_catalog.sql").replace("__PAYLOAD__", price.canonical())
}
