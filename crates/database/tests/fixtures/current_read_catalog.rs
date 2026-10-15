//! Explicit posted-fact read catalog; canonical prices use the real Current validator.
use cyder_database::runtime::DatabaseBackendKind;
use cyder_domain::{cost::rate_card::v4::*, model::BillingScene};
pub fn sql(backend: DatabaseBackendKind) -> String {
    let payload: PricingPayloadV4 = serde_json::from_str(r#"{"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":100,"pricing_quantity":1},"charge_trigger":"UPSTREAM_SUCCESS"}]},"tiers":[]},"scheduled":null}"#).unwrap();
    let price =
        ValidatedPricingPayloadV4::try_new(BillingScene::Conversation, None, payload).unwrap();
    let digest = price.digest().to_hex();
    let digest = match backend {
        DatabaseBackendKind::Sqlite => format!("X'{digest}'"),
        DatabaseBackendKind::Postgres => format!("decode('{digest}','hex')"),
    };
    include_str!("self_credit_catalog.sql")
        .replace("__PAYLOAD__", price.canonical())
        .replace("__DIGEST__", &digest)
}
