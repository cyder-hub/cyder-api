use super::*;
use cyder_database::query_v2::QueryV2Repository;

pub(super) async fn verify(
    router: &Router,
    database: &DatabaseRuntime,
    db_url: &str,
    access: &str,
    user: i64,
    (key, credential): (i64, i64),
) {
    use cyder_domain::{
        cost::rate_card::{CurrencyCode, v4::*},
        model::BillingScene,
    };
    let pricing=ValidatedPricingPayloadV4::try_new(BillingScene::Conversation,None,serde_json::from_value(serde_json::json!({"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":1000,"pricing_quantity":1},"charge_trigger":"UPSTREAM_SUCCESS"}]},"tiers":[]},"scheduled":null})).unwrap()).unwrap();
    cyder_database::catalog_v2::rate_card_json::RateCardJsonRepository::insert_with_initial_version(database,RateCardAggregateV4 {
        root:RateCardRootV4{id:4000,name_key:"http frozen wallet".into(),name:"HTTP frozen wallet".into(),description:None,scene:BillingScene::Conversation,currency_code:CurrencyCode::parse("USD").unwrap(),archived_at:None,revision:0,created_at:1,updated_at:1},
        versions:vec![RateCardVersionV4{id:4001,rate_card_id:4000,effective_from:1,pricing_schema_version:4,pricing_payload:pricing.canonical().into(),schedule_id:None,payload_hash:pricing.digest(),cancelled_at:None,cancellation_reason:None,created_at:1}]
    },2).await.unwrap();
    let mut sql = "BEGIN;".to_owned();
    for (i, mode) in [
        "COST_ONLY",
        "VALUATION_ONLY",
        "WALLET_ONLY",
        "WALLET_AND_COST",
    ]
    .into_iter()
    .enumerate()
    {
        let record = 8100 + i;
        let profile_version = 6000 + i;
        sql.push_str(&format!("
          INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES({profile_version},30,10,'{mode}',4000,1);
          INSERT INTO request_record(record_id,request_id,user_id,username_snapshot,api_key_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
          VALUES({record},'00000000-0000-0000-0000-{record:012}',{user},'console_user',{key},{credential},'CONVERSATION','OPENAI','frozen-priced-chat','PHYSICAL','BASE','SUCCESS','DOWNSTREAM_DELIVERY','body_started',1,2,1,21,X'01',X'{record:08x}');
          INSERT INTO request_record_detail(request_record_id,downstream_route_id,upstream_outcome,actual_response_mode) VALUES({record},'openai.chat','SUCCEEDED','NON_STREAMING');
          INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality) VALUES({record},0,'PRIMARY','CONVERSATION',1,2,10,11,'frozen-priced-chat','SECRET_UPSTREAM_PRICE',30,{profile_version},'OPENAI_CHAT','FINAL');
          INSERT INTO cost_fact(request_record_id,schema_version,status,pricing_at,input_fingerprint,canonical_sha256,created_at) VALUES({record},7,'RATED',1,X'01',X'02',2);
          INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile,adjustment_factor_ppm) VALUES({record},0,'RATED','{mode}','CONVERSATION','USD',1000,900,4000,4001,'DEFAULT',900000);
          INSERT INTO cost_line(request_record_id,component_ordinal,line_ordinal,selector_kind,quantity,pricing_quantity,unit_amount_picos,amount_picos,unit_price_source) VALUES({record},0,0,'REQUEST_COUNT',1,1,1000,1000,'FLAT');
        "));
    }
    sql.push_str("COMMIT;");
    // Test-only fixture SQL; the new production read has a mandatory User predicate.
    let mut connection = diesel::SqliteConnection::establish(db_url).unwrap();
    connection.batch_execute(&sql).unwrap();
    drop(connection);
    for (i, wallet) in [false, false, true, true].into_iter().enumerate() {
        let record = 8100 + i;
        let (status, detail, no_store) = send(
            router,
            request(
                Method::GET,
                &format!("/api/me/request-records/00000000-0000-0000-0000-{record:012}"),
                Some(access),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{detail}");
        assert!(no_store);
        assert!(detail["data"].get("valuation_lines").is_none());
        assert!(detail["data"]["sensitive_content"].is_null());
        let components = detail["data"]["wallet_pricing_components"]
            .as_array()
            .unwrap();
        assert_eq!(components.len(), usize::from(wallet));
        if wallet {
            assert_eq!(components[0]["currency"], "USD");
            assert_eq!(components[0]["subtotal_before_adjustment"], "0.000000001");
            assert_eq!(components[0]["subtotal_after_adjustment"], "0.0000000009");
            assert_eq!(components[0]["explanation_state"], "PARTIAL");
            assert!(components[0]["settlement"].is_null());
            assert_eq!(detail["data"]["summary"]["consumption"]["state"], "UNKNOWN");
        } else {
            assert_eq!(
                detail["data"]["summary"]["consumption"]["state"],
                "NOT_CHARGED"
            );
            assert!(!detail.to_string().contains("0.000000001"));
        }
        for forbidden in [
            "SECRET_",
            "cost_attribution",
            "valuation_amount",
            "credit_account_id",
            "fx_rate_fact_id",
            "billing_mode",
        ] {
            assert!(
                !detail.to_string().contains(forbidden),
                "{forbidden}: {detail}"
            );
        }
        let manager = QueryV2Repository::load_cost_components(database, record as i64)
            .await
            .unwrap();
        assert_eq!(manager[0].valuation_amount_picos.as_deref(), Some("900"));
        assert_eq!(manager[0].wallet_debit_enabled, wallet);
        assert_eq!(
            manager[0].cost_attribution
                == cyder_domain::cost::accounting::CostAttribution::Included,
            matches!(i, 0 | 3)
        );
    }
}
