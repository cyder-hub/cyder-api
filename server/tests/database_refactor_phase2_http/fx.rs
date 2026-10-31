use super::*;
use cyder_database::{
    api_key::ApiKeyIssuance,
    user::{CreateUserKeyInput, UserKeyRepository},
};
use cyder_domain::{
    cost::rate_card::{ChargeTrigger, CurrencyCode, v2::PriceSelectorV2, v5::*},
    model::BillingScene,
};
use std::sync::atomic::{AtomicUsize, Ordering};

async fn command(router: &Router, admin: &str, method: Method, path: &str, body: Value) -> Value {
    let (status, value, _) = send(router, request(method, path, Some(admin), Some(body))).await;
    assert_eq!(status, StatusCode::OK, "{path}: {value}");
    value["data"].clone()
}
pub(super) async fn verify(
    router: &Router,
    database: &DatabaseRuntime,
    admin: &str,
    user_id: i64,
    state: &AppState,
    db_url: &str,
) {
    let wallet_before =
        cyder_database::credit_account::v2::WalletRepositoryV2::get(database, user_id)
            .await
            .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let upstream=Router::new().fallback(move || {let observed=observed.clone();async move {observed.fetch_add(1,Ordering::SeqCst);axum::Json(json!({"id":"phase2-fx","object":"chat.completion","created":1,"model":"phase2-upstream","choices":[{"index":0,"message":{"role":"assistant","content":"ok"},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}}))}});
    let task = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });
    let provider=command(router,admin,Method::POST,"/api/admin/provider",json!({"name":"Phase2 FX","provider_key":"phase2-fx","channel_type":"OPENAI_COMPATIBLE","channel_config":{"channel_type":"OPENAI_COMPATIBLE","config":{"base_url":format!("http://{address}/v1"),"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}}})).await;
    let provider_id = provider["id"].as_i64().unwrap();
    command(
        router,
        admin,
        Method::POST,
        &format!("/api/admin/provider/{provider_id}/credentials"),
        json!({"api_key":"phase2-synthetic-upstream","description":null}),
    )
    .await;
    let group = command(
        router,
        admin,
        Method::POST,
        "/api/admin/user-groups",
        json!({"name":"Phase2 dispatch access","default_action":"ALLOW","rules":[]}),
    )
    .await;
    command(
        router,
        admin,
        Method::PATCH,
        &format!("/api/admin/user/{user_id}/groups"),
        json!({"add_group_ids":[group["state"]["id"]],"remove_group_ids":[]}),
    )
    .await;
    let key = UserKeyRepository::issue(
        database,
        CreateUserKeyInput {
            user_id,
            name: "Phase2 FX".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: chrono::Utc::now().timestamp_millis(),
        },
        &ApiKeyIssuance::new(
            database.id_generator().generate_id(),
            "phase2-synthetic-downstream-fx",
            None,
        ),
    )
    .await
    .unwrap();
    assert_eq!(key.user_id, user_id);
    let now = chrono::Utc::now().timestamp_millis();
    let mut models = Vec::new();
    for currency in ["USD", "CNY"] {
        let pricing = ValidatedPricingPayloadV5::try_new(
            BillingScene::Conversation,
            None,
            PricingPayloadV5 {
                standard: Some(PriceProfileV5 {
                    tier_mode: TierModeV5::None,
                    base: PriceBandV5 {
                        min_basis_quantity: 0,
                        items: vec![PriceItemV5 {
                            selector: PriceSelectorV2::RequestCount,
                            unit_price: UnitPriceV5::Flat { amount_picos: 10 },
                            charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
                        }],
                    },
                    tiers: vec![],
                }),
                scheduled: None,
            },
        )
        .unwrap();
        let card_id = database.id_generator().generate_id();
        cyder_database::catalog_v2::rate_card_json::v5::RateCardPricingRepositoryV5::insert_with_initial_version(database,RateCardAggregateV5 {root:RateCardRootV5 {id:card_id,name_key:format!("fx {currency}").to_lowercase(),name:format!("FX {currency}"),description:None,scene:BillingScene::Conversation,currency_code:CurrencyCode::parse(currency).unwrap(),revision:0,archived_at:None,created_at:now,updated_at:now},versions:vec![RateCardVersionV5 {id:database.id_generator().generate_id(),rate_card_id:card_id,effective_from:now,pricing_schema_version:5,pricing_payload:pricing.canonical().into(),schedule_id:None,payload_hash:pricing.digest(),cancelled_at:None,cancellation_reason:None,created_at:now}]},now).await.unwrap();
        for mode in [
            "VALUATION_ONLY",
            "COST_ONLY",
            "WALLET_ONLY",
            "WALLET_AND_COST",
        ] {
            let name = format!("fx-{currency}-{mode}").to_lowercase();
            command(router,admin,Method::POST,"/api/admin/model",json!({"provider_id":provider_id,"public_name":name,"upstream_model_name":"phase2-upstream","capabilities":["CONVERSATION"],"billing_profiles":[{"scene":"CONVERSATION","accounting_mode":mode,"rate_card_id":card_id}]})).await;
            models.push(format!("phase2-fx/{name}"));
        }
    }
    assert!(
        cyder_database::fx_rate::v2::FxRateRepositoryV2::effective_at(
            database,
            chrono::Utc::now().timestamp_millis()
        )
        .await
        .unwrap()
        .is_none()
    );
    for model in &models {
        let (status, body, _) = send(
            router,
            request(
                Method::POST,
                "/ai/chat/completions",
                Some("phase2-synthetic-downstream-fx"),
                Some(json!({"model":model,"messages":[{"role":"user","content":"hello"}]})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{model}: {body}");
        assert_eq!(
            body["error"]["code"], "service_unavailable",
            "{model}: {body}"
        );
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "uninitialized FX must prevent every upstream call, including USD wallets and non-wallet modes"
        );
    }
    assert_eq!(
        send(router, request(Method::GET, "/api/health", None, None))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        send(
            router,
            request(
                Method::GET,
                &format!("/api/admin/user/{user_id}"),
                Some(admin),
                None
            )
        )
        .await
        .0,
        StatusCode::OK
    );
    use cyder_database::fx_rate::v2::FxRateRepositoryV2 as Fx;
    use cyder_domain::fx::{FxRatio, v2::FxFactCandidateV2};
    let control = Fx::control(database).await.unwrap();
    Fx::manual(
        database,
        control.pair(),
        FxFactCandidateV2::manual(FxRatio::try_new(7, 1).unwrap(), None).unwrap(),
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    for (index, model) in models.iter().enumerate() {
        let (status, body, _) = send(
            router,
            request(
                Method::POST,
                "/ai/chat/completions",
                Some("phase2-synthetic-downstream-fx"),
                Some(json!({"model":model,"messages":[{"role":"user","content":"hello"}]})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{model}: {body}");
        assert_eq!(calls.load(Ordering::SeqCst), index + 1);
    }
    state.flush_request_records().await;
    verify_committed_requests(db_url, provider_id);
    let wallet_after =
        cyder_database::credit_account::v2::WalletRepositoryV2::get(database, user_id)
            .await
            .unwrap();
    assert_eq!(
        wallet_after.amounts().available(),
        wallet_before.amounts().available() - 22
    );
    assert_eq!(
        wallet_after.amounts().consumed(),
        wallet_before.amounts().consumed() + 22
    );
    assert_eq!(
        wallet_after.amounts().unknown_exposure_count(),
        wallet_before.amounts().unknown_exposure_count() + 4
    );
    artifact::verify(router, admin, db_url, provider_id).await;
    task.abort();
    let _ = task.await;
}

fn verify_committed_requests(db_url: &str, provider_id: i64) {
    use diesel::{Connection, QueryableByName, RunQueryDsl, sql_types::BigInt};
    #[derive(QueryableByName)]
    struct Counts {
        #[diesel(sql_type=BigInt)]
        total: i64,
        #[diesel(sql_type=BigInt)]
        formats: i64,
        #[diesel(sql_type=BigInt)]
        successes: i64,
        #[diesel(sql_type=BigInt)]
        unsent: i64,
        #[diesel(sql_type=BigInt)]
        dispatched: i64,
        #[diesel(sql_type=BigInt)]
        wallet_requests: i64,
        #[diesel(sql_type=BigInt)]
        debit_rows: i64,
        #[diesel(sql_type=BigInt)]
        debit_total: i64,
    }
    let mut connection = diesel::SqliteConnection::establish(db_url).unwrap();
    // Only this owned sixteen-request fixture is summed; all money remains an
    // integer and the four possible request debits are bounded by ten picos.
    let c=diesel::sql_query("SELECT COUNT(*) AS total,SUM(CASE WHEN d.record_format_version=24 THEN 1 ELSE 0 END) AS formats,SUM(CASE WHEN r.status='SUCCESS' THEN 1 ELSE 0 END) AS successes,SUM(CASE WHEN r.upstream_outcome='NOT_DISPATCHED' AND r.upstream_request_sent_after_ms IS NULL AND d.primary_wallet_amount_picos=0 THEN 1 ELSE 0 END) AS unsent,SUM(CASE WHEN r.upstream_request_sent_after_ms IS NOT NULL THEN 1 ELSE 0 END) AS dispatched,SUM(CASE WHEN d.primary_wallet_amount_picos>0 THEN 1 ELSE 0 END) AS wallet_requests,(SELECT COUNT(*) FROM credit_transaction t JOIN request_record r2 ON r2.record_id=t.request_record_id WHERE r2.provider_id=$1 AND t.kind='COST_DEBIT') AS debit_rows,(SELECT COALESCE(SUM(-t.amount_picos),0) FROM credit_transaction t JOIN request_record r2 ON r2.record_id=t.request_record_id WHERE r2.provider_id=$1 AND t.kind='COST_DEBIT') AS debit_total FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.provider_id=$1")
      .bind::<BigInt,_>(provider_id).get_result::<Counts>(&mut connection).unwrap();
    assert_eq!(
        (
            c.total,
            c.formats,
            c.successes,
            c.unsent,
            c.dispatched,
            c.wallet_requests,
            c.debit_rows,
            c.debit_total
        ),
        (16, 16, 8, 8, 8, 4, 4, 22),
        "formal HTTP must commit each terminal and exactly one native debit per participating request"
    );
}
