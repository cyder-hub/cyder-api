use crate::native_http::{application, request, send};
use axum::{
    Json, Router,
    extract::State,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use cyder_database::{
    catalog::{CatalogRepository, rate_card::RateCardPricingRepository as Cards},
    fx_rate::FxRateRepository as Fx,
    pricing_schedule::PricingScheduleRepository as Calendars,
    query::{RequestFilters, RequestQueryRepository as Records},
};
use cyder_domain::{
    cost::{pricing_adjustment::PricingAdjustment, pricing_schedule::*, rate_card::*},
    model::BillingScene,
    request_evidence::facts::{AccountingFlags, MoneyCurrency},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};
use tower::ServiceExt;

#[test]
fn four_protocol_terminals_save_one_price_and_keep_record_privacy() {
    crate::native_http::run_child("evidence::evidence_child");
}

#[derive(Clone)]
struct Upstream {
    requests: Arc<Mutex<Vec<Value>>>,
    cancellations: mpsc::UnboundedSender<oneshot::Sender<()>>,
}
async fn generate(State(state): State<Upstream>, Json(body): Json<Value>) -> Response {
    state.requests.lock().unwrap().push(body.clone());
    let text = body.to_string();
    if text.contains("synthetic_cancel") {
        let (release, wait) = oneshot::channel();
        state.cancellations.send(release).unwrap();
        let _ = wait.await;
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({"error":{"message":"synthetic cancelled upstream","type":"server_error"}})),
        )
            .into_response();
    }
    if text.contains("synthetic_failure") {
        return (
            StatusCode::BAD_GATEWAY,
            Json(json!({"error":{"message":"synthetic upstream failure","type":"server_error"}})),
        )
            .into_response();
    }
    Json(json!({"id":"chatcmpl-synthetic","object":"chat.completion","created":1,"model":"native-upstream","choices":[{"index":0,"message":{"role":"assistant","content":"safe synthetic response"},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":5,"total_tokens":17}})).into_response()
}

async fn command(router: &Router, access: &str, path: &str, body: Value) -> Value {
    let (status, value, _) = send(
        router,
        request(Method::POST, path, Some(access), Some(body)),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "native command failed at {path}: {}",
        value["msg"]
    );
    value["data"].clone()
}
fn pricing(amount: i64) -> PriceProfile {
    PriceProfile {
        tier_mode: TierMode::None,
        base: PriceBand {
            min_basis_quantity: 0,
            items: vec![PriceItem {
                selector: PriceSelector::RequestCount,
                unit_price: UnitPrice::Flat {
                    amount_picos: amount,
                },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: vec![],
    }
}
fn personal_whitelist(value: &Value) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                assert!(
                    ![
                        "rate_card_version_id",
                        "pricing_adjustment_id",
                        "billing_profile_version_id",
                        "schedule_version_id",
                        "fx_rate_fact_id",
                        "pricing_at",
                        "accounting_flags",
                        "pricing_flags",
                        "provider_credential_id",
                        "api_key_credential_id"
                    ]
                    .contains(&name.as_str()),
                    "private field {name}"
                );
                personal_whitelist(value);
            }
        }
        Value::Array(items) => {
            for item in items {
                personal_whitelist(item)
            }
        }
        _ => {}
    }
}
fn proxy_request(
    protocol: &str,
    secret: &str,
    marker: &str,
) -> axum::http::Request<axum::body::Body> {
    let (path, body) = match protocol {
        "OPENAI" => (
            "/ai/openai/chat/completions",
            json!({"model":"evidence-model","messages":[{"role":"user","content":marker}],"stream":false}),
        ),
        "RESPONSES" => (
            "/ai/responses",
            json!({"model":"evidence-model","input":marker,"stream":false}),
        ),
        "ANTHROPIC" => (
            "/ai/anthropic/messages",
            json!({"model":"evidence-model","max_tokens":32,"messages":[{"role":"user","content":marker}],"stream":false}),
        ),
        "GEMINI" => (
            "/ai/gemini/models/evidence-model:generateContent",
            json!({"contents":[{"role":"user","parts":[{"text":marker}]}]}),
        ),
        _ => unreachable!(),
    };
    let mut value = request(Method::POST, path, None, Some(body));
    let headers = value.headers_mut();
    match protocol {
        "ANTHROPIC" => {
            headers.insert("x-api-key", secret.parse().unwrap());
            headers.insert("anthropic-version", "2023-06-01".parse().unwrap());
        }
        "GEMINI" => {
            headers.insert("x-goog-api-key", secret.parse().unwrap());
        }
        _ => {
            headers.insert("authorization", format!("Bearer {secret}").parse().unwrap());
        }
    }
    value
}

#[tokio::test]
#[ignore = "exact native HTTP child; independent CONFIG process"]
async fn evidence_child() {
    let (announced, mut cancellations) = mpsc::unbounded_channel();
    let upstream = Upstream {
        requests: Arc::new(Mutex::new(Vec::new())),
        cancellations: announced,
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let upstream_router = Router::new()
        .route("/v1/chat/completions", post(generate))
        .with_state(upstream.clone());
    let upstream_task =
        tokio::spawn(async move { axum::serve(listener, upstream_router).await.unwrap() });
    let (database, state, router) = application().await;
    let (status, boot, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/bootstrap",
            None,
            Some(json!({"password":crate::native_http::password()})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let access = boot["data"]["access_token"].as_str().unwrap();
    let control = Fx::control(database.as_ref()).await.unwrap();
    command(&router,access,"/api/admin/fx-rates/manual",json!({"expected_revision":control.pair().revision(),"expected_fact_id":control.pair().current_fact_id(),"rate_picos":"7000000000000"})).await;
    let issued = command(
        &router,
        access,
        "/api/me/keys",
        json!({"name":"Evidence HTTP"}),
    )
    .await;
    let secret = issued["api_key"].as_str().unwrap();
    let key_id = issued["key"]["id"].as_i64().unwrap();
    let (status, policy, _) = send(
        &router,
        request(Method::GET, "/api/me/sensitive-content", Some(access), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    assert_eq!(policy["data"]["policy"].as_object().unwrap().len(), 3);
    let provider=command(&router,access,"/api/admin/provider",json!({"name":"Native evidence","provider_key":"native-evidence","channel_type":"OPENAI_COMPATIBLE","channel_config":{"channel_type":"OPENAI_COMPATIBLE","config":{"base_url":format!("http://{address}/v1"),"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}}})).await;
    let provider_id = provider["id"].as_i64().unwrap();
    command(
        &router,
        access,
        &format!("/api/admin/provider/{provider_id}/credentials"),
        json!({"api_key":"native-upstream-credential","description":"Synthetic loopback"}),
    )
    .await;
    let calendar_id = database.id_generator().generate_id();
    let calendar_version_id = database.id_generator().generate_id();
    let calendar=ValidatedPricingSchedule::try_new(serde_json::from_value(json!({"timezone":"UTC","rules":[{"rule_key":"all","name":"All","day_kind":"EVERY_DAY","intervals":[{"start_minute":0,"end_minute":1440}]}],"include_dates":[],"exclude_dates":[]})).unwrap()).unwrap();
    Calendars::insert_with_initial_version(
        database.as_ref(),
        PricingScheduleAggregate {
            root: PricingScheduleRoot {
                id: calendar_id,
                name: "Evidence calendar".into(),
                description: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
                archived_at: None,
            },
            versions: vec![PricingScheduleVersion {
                id: calendar_version_id,
                schedule_id: calendar_id,
                effective_from: 1,
                created_at: 1,
                cancelled_at: None,
                cancellation_reason: None,
                canonical_payload: calendar.canonical().into(),
            }],
        },
        1,
    )
    .await
    .unwrap();
    let card_id = database.id_generator().generate_id();
    let card_version_id = database.id_generator().generate_id();
    let price = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        Some(calendar_id),
        PricingPayload {
            standard: None,
            scheduled: Some(ScheduledPricing {
                default_profile: pricing(20),
                alternate_profile: pricing(10),
            }),
        },
    )
    .unwrap();
    Cards::insert_with_initial_version(
        database.as_ref(),
        RateCardAggregate {
            root: RateCardRoot {
                id: card_id,
                name_key: "evidence price".into(),
                name: "Evidence price".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersion {
                id: card_version_id,
                rate_card_id: card_id,
                effective_from: 1,
                pricing_payload: price.canonical().into(),
                schedule_id: Some(calendar_id),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        1,
    )
    .await
    .unwrap();
    let model=command(&router,access,"/api/admin/model",json!({"provider_id":provider_id,"public_name":"evidence-model","upstream_model_name":"native-upstream","capabilities":["CONVERSATION"],"billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"COST_ONLY","rate_card_id":card_id}]})).await;
    let model_id = model["id"].as_i64().unwrap();
    let logical = command(
        &router,
        access,
        "/api/admin/logical_model",
        json!({
            "public_name":"evidence-model","target_model_id":model_id,
            "capability_policy":{"mode":"FOLLOW_TARGET"}
        }),
    )
    .await;
    let group = command(&router, access, "/api/admin/user-groups", json!({
        "name":"Evidence access","default_action":"DENY","rules":[
            {"effect":"ALLOW","target":{"target_kind":"MODEL","target_id":model_id}},
            {"effect":"ALLOW","target":{"target_kind":"LOGICAL_MODEL","target_id":logical["id"]}}
        ]
    })).await;
    let group_id = group["state"]["id"].as_i64().unwrap();
    let (status, me, _) = send(&router, request(Method::GET, "/api/me", Some(access), None)).await;
    assert_eq!(status, StatusCode::OK);
    let user_id = me["data"]["user_id"].as_i64().unwrap();
    let (status, _, _) = send(
        &router,
        request(
            Method::PATCH,
            &format!("/api/admin/user/{user_id}/groups"),
            Some(access),
            Some(json!({"add_group_ids":[group_id],"remove_group_ids":[]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let adjustment_id = database.id_generator().generate_id();
    let now = chrono::Utc::now().timestamp_millis();
    CatalogRepository::insert_adjustment(
        database.as_ref(),
        PricingAdjustment {
            id: adjustment_id,
            model_id,
            name: "Evidence adjustment".into(),
            description: None,
            factor_permille: 900,
            starts_at: now,
            ends_at: now + 300_000,
            stopped_at: None,
            created_at: now,
        },
    )
    .await
    .unwrap();
    state.start_background_workers().await.unwrap();
    for protocol in ["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"] {
        for (marker, success) in [("synthetic_success", true), ("synthetic_failure", false)] {
            let (status, body, _) = send(&router, proxy_request(protocol, secret, marker)).await;
            if success {
                assert_eq!(status, StatusCode::OK, "{protocol}: {body}");
                assert!(body.to_string().contains("safe synthetic response"));
            } else {
                assert!(status.is_server_error());
            }
        }
        let pending = tokio::spawn(router.clone().oneshot(proxy_request(
            protocol,
            secret,
            "synthetic_cancel",
        )));
        let release = tokio::time::timeout(Duration::from_secs(5), cancellations.recv())
            .await
            .unwrap()
            .unwrap();
        pending.abort();
        assert!(pending.await.unwrap_err().is_cancelled());
        drop(release);
        state.flush_request_records().await;
    }
    state.flush_request_records().await;
    assert_eq!(upstream.requests.lock().unwrap().len(), 12);
    let page = Records::list_cursor(
        database.as_ref(),
        RequestFilters {
            api_key_id: Some(key_id),
            ..Default::default()
        },
        chrono::Utc::now().timestamp_millis(),
        None,
        None,
        100,
    )
    .await
    .unwrap();
    assert_eq!(page.total, 12);
    #[derive(diesel::QueryableByName)]
    struct SavedBody {
        #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
        rate_card_version_id: Option<i64>,
        #[diesel(sql_type=diesel::sql_types::Nullable<diesel::sql_types::BigInt>)]
        pricing_adjustment_id: Option<i64>,
        #[diesel(sql_type=diesel::sql_types::Text)]
        billing_json: String,
    }
    let path = std::path::PathBuf::from(std::env::var_os("CYDER_DATA_DIR").unwrap())
        .join("db/test.sqlite");
    let saved=cyder_database::test_support::SqliteFixtureConnection::connect(path.to_str().unwrap()).unwrap().get_result::<SavedBody>(format!("SELECT rate_card_version_id,pricing_adjustment_id,billing_json FROM request_record_data WHERE request_record_id={}",page.items[0].record.record_id)).unwrap();
    assert_eq!(
        saved.rate_card_version_id,
        Some(card_version_id),
        "{}",
        saved.billing_json
    );
    assert_eq!(saved.pricing_adjustment_id, Some(adjustment_id));
    let body: Value = serde_json::from_str(&saved.billing_json).unwrap();
    let fields = body.as_object().unwrap();
    assert!(fields.len() <= 7);
    assert!(!fields.contains_key("rate_card_version_id"));
    assert!(!fields.contains_key("pricing_adjustment_id"));
    assert_eq!(
        body["schedule"]["schedule_version_id"],
        calendar_version_id.to_string()
    );
    let mut terminals = BTreeMap::new();
    for row in &page.items {
        *terminals
            .entry((
                row.record.downstream_protocol.as_str(),
                row.record.status.as_str(),
            ))
            .or_insert(0_usize) += 1;
        assert!(row.record.upstream_reported_model.is_none());
        assert_eq!(row.record.request_source, "STANDARD");
        assert_eq!(row.tool_count, 0);
        assert!(row.record.upstream_request_sent_after_ms.is_some());
        let money = row.data.money().unwrap();
        assert_eq!(money.pricing_currency, Some(MoneyCurrency::Usd));
        assert_eq!(money.amount_picos.get(), 9);
        assert_eq!(money.usd_amount_picos.get(), 9);
        assert_eq!(money.wallet_amount_picos.get(), 0);
        assert!(
            !money
                .accounting_flags
                .contains(AccountingFlags::WALLET_REQUIRED)
        );
        let id = &row.record.request_id;
        if row.record.status == "SUCCESS" {
            use sha2::{Digest, Sha256};
            use std::io::Read;
            let (status, artifacts, _) = send(
                &router,
                request(
                    Method::GET,
                    &format!("/api/admin/request-records/{id}/artifacts"),
                    Some(access),
                    None,
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK);

            let entries = artifacts["data"]["artifacts"].as_array().unwrap();
            assert_eq!(entries.len(), 4);
            for entry in entries {
                assert_eq!(entry["body_representation"], "EXACT_APPLICATION_BODY");
                assert_eq!(entry["storage_format"], "GZIP");
            }
            let saved = entries
                .iter()
                .find(|v| v["artifact_kind"] == "DOWNSTREAM_RESPONSE")
                .unwrap();
            let mut download = request(
                Method::GET,
                &format!("/api/admin/request-records/{id}/artifacts/downstream-response/content"),
                Some(access),
                None,
            );
            download
                .headers_mut()
                .insert(axum::http::header::ACCEPT_ENCODING, "gzip".parse().unwrap());
            let response = router.clone().oneshot(download).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let stored = axum::body::to_bytes(response.into_body(), 1024 * 1024)
                .await
                .unwrap();
            assert_eq!(
                format!("{:x}", Sha256::digest(&stored)),
                saved["object_sha256"].as_str().unwrap()
            );
            let mut original = Vec::new();
            flate2::read::GzDecoder::new(stored.as_ref())
                .read_to_end(&mut original)
                .unwrap();
            assert_eq!(
                format!("{:x}", Sha256::digest(&original)),
                saved["content_sha256"].as_str().unwrap()
            );
            assert!(String::from_utf8_lossy(&original).contains("safe synthetic response"));
        }

        let (status, managed, _) = send(
            &router,
            request(
                Method::GET,
                &format!("/api/admin/request-records/{id}"),
                Some(access),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let full = &managed["data"];

        assert_eq!(
            full["billing"]["rate_card_version_id"],
            card_version_id.to_string()
        );
        assert_eq!(
            full["billing"]["pricing_adjustment_id"],
            adjustment_id.to_string()
        );
        assert!(full["billing"]["billing_profile_version_id"].is_string());
        assert_eq!(
            full["billing"]["schedule"]["schedule_version_id"],
            calendar_version_id.to_string()
        );
        assert_eq!(full["billing"]["schedule"]["matched"], true);
        assert_eq!(full["billing"]["adjustment_factor_permille"], 900);
        let (status, own, _) = send(
            &router,
            request(
                Method::GET,
                &format!("/api/me/request-records/{id}"),
                Some(access),
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let own = &own["data"];
        assert_eq!(
            own.as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>(),
            ["summary", "billing", "sensitive_content"]
                .into_iter()
                .collect()
        );
        personal_whitelist(&own["billing"]);
        assert!(own["billing"]["pricing"].is_null());
    }
    for protocol in ["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"] {
        for status in ["SUCCESS", "ERROR", "CANCELLED"] {
            assert_eq!(terminals.get(&(protocol, status)), Some(&1));
        }
    }
    let ticket=command(&router,access,"/api/auth/reauth",json!({"scope":"user_create","method":"password","password":crate::native_http::password()})).await;
    let foreign=command(&router,access,"/api/admin/user/",json!({"username":"foreign_records","nickname":"Foreign records","opening_balance_micros":0,"approval_ticket":ticket["approval_ticket"]})).await;
    let (status, login, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(json!({"username":"foreign_records","password":foreign["password"]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let foreign_access = login["data"]["access_token"].as_str().unwrap();
    let (status, _, _) = send(
        &router,
        request(
            Method::PATCH,
            &format!(
                "/api/admin/user/{}/groups",
                foreign["user"]["id"].as_i64().unwrap()
            ),
            Some(access),
            Some(json!({"add_group_ids":[group_id],"remove_group_ids":[]})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let guessed = &page.items[0].record;
    let (status, _, _) = send(
        &router,
        request(
            Method::GET,
            &format!(
                "/api/me/request-records/{}?user_id={}&api_key_id={key_id}",
                guessed.request_id, guessed.user_id
            ),
            Some(foreign_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _, _) = send(
        &router,
        request(
            Method::GET,
            &format!("/api/me/request-records/{}", guessed.request_id),
            Some(foreign_access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let before = page
        .items
        .iter()
        .map(|r| (r.record.request_id.clone(), r.data.money().unwrap()))
        .collect::<BTreeMap<_, _>>();
    let now = chrono::Utc::now().timestamp_millis();
    command(
        &router,
        access,
        &format!("/api/admin/pricing-adjustment/{adjustment_id}/stop"),
        json!({}),
    )
    .await;
    let control = Fx::control(database.as_ref()).await.unwrap();
    command(&router,access,"/api/admin/fx-rates/manual",json!({"expected_revision":control.pair().revision(),"expected_fact_id":control.pair().current_fact_id(),"rate_picos":"21000000000000"})).await;
    let after = Records::list_cursor(
        database.as_ref(),
        RequestFilters {
            api_key_id: Some(key_id),
            ..Default::default()
        },
        now,
        None,
        None,
        100,
    )
    .await
    .unwrap();
    assert_eq!(
        before,
        after
            .items
            .iter()
            .map(|r| (r.record.request_id.clone(), r.data.money().unwrap()))
            .collect::<BTreeMap<_, _>>()
    );
    // A committed DB adjustment is visible to the next admission without a cache publisher.
    let profiles = CatalogRepository::list_accounting_profiles(database.as_ref(), Some(model_id))
        .await
        .unwrap();
    let (status, _, _) = send(&router, request(Method::PUT,
        &format!("/api/admin/model/{model_id}/billing-profile/CONVERSATION"), Some(access),
        Some(json!({"expected_revision":profiles[0].root.revision,"accounting_mode":"WALLET_ONLY","rate_card_id":card_id})),
    )).await;
    assert_eq!(status, StatusCode::OK);
    let owner = cyder_database::user::UserKeyRepository::get_by_id(database.as_ref(), key_id)
        .await
        .unwrap()
        .user_id;
    for (round, operation, micros, accepted) in [
        (
            0,
            cyder_domain::credit::CreditAdjustmentOperation::SetTo,
            1,
            true,
        ),
        (
            1,
            cyder_domain::credit::CreditAdjustmentOperation::SetTo,
            0,
            false,
        ),
        (
            2,
            cyder_domain::credit::CreditAdjustmentOperation::Add,
            1,
            true,
        ),
    ] {
        cyder_database::user::UserWalletRepository::adjust(
            database.as_ref(),
            cyder_database::user::UserWalletAdjustmentInput {
                user_id: owner,
                operation_id: uuid::Uuid::new_v4(),
                operation,
                amount: cyder_domain::credit::ManagerAmountMicros::try_new(micros).unwrap(),
                reason: "Synthetic committed wallet admission change".into(),
                created_at: chrono::Utc::now().timestamp_millis(),
            },
        )
        .await
        .unwrap();
        for protocol in ["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"] {
            let (status, _, _) = send(
                &router,
                proxy_request(protocol, secret, "synthetic_wallet_success"),
            )
            .await;
            assert_eq!(
                status,
                if accepted {
                    StatusCode::OK
                } else {
                    StatusCode::TOO_MANY_REQUESTS
                },
                "{round}/{protocol}"
            );
        }
        state.flush_request_records().await;
        assert_eq!(
            upstream.requests.lock().unwrap().len(),
            if round == 0 {
                16
            } else if round == 1 {
                16
            } else {
                20
            }
        );
    }
    let wallet = cyder_database::credit_account::WalletRepository::get(database.as_ref(), owner)
        .await
        .unwrap();
    assert_eq!(wallet.amounts().available(), 999_960);
    assert_eq!(wallet.amounts().consumed(), 80);
    let ledger = cyder_database::user::self_credit::UserSelfCreditRepository::transactions(
        database.as_ref(),
        owner,
        i64::MAX,
        None,
        100,
    )
    .await
    .unwrap();
    let debits: Vec<_> = ledger
        .items
        .iter()
        .filter(|row| row.kind == cyder_domain::credit::CreditTransactionKind::CostDebit)
        .collect();
    assert_eq!(debits.len(), 8);
    assert!(debits.iter().all(|row| row.amount_picos == -10));
    // Saved Patch versions apply to every downstream protocol; a runtime BODY failure never sends partial bytes.
    let patch_path = format!("/api/admin/provider/{provider_id}/models/{model_id}/request-patches");
    let patch_input = |rules: Value| json!({"provider_id":provider_id,"request_contract":"CHAT_COMPLETIONS","model_id":model_id,"suffix":null,"enabled":true,"expose_in_models":false,"rules":rules});
    let saved_patch = command(
        &router,
        access,
        &patch_path,
        patch_input(json!([
            {"placement":"BODY","target":"/temperature","operation":"SET","value_json":0.7}
        ])),
    )
    .await;
    let patch_id = saved_patch["variant"]["id"].as_i64().unwrap();
    let before_patch = upstream.requests.lock().unwrap().len();
    for protocol in ["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"] {
        let (status, _, _) = send(
            &router,
            proxy_request(protocol, secret, "synthetic_patch_applied"),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    {
        let received = upstream.requests.lock().unwrap();
        assert_eq!(received.len(), before_patch + 4);
        assert!(
            received
                .iter()
                .skip(before_patch)
                .all(|v| v["temperature"] == json!(0.7))
        );
    }
    let (status,updated,_) = send(&router,request(Method::PUT,&format!("{patch_path}/{patch_id}"),Some(access),Some(patch_input(json!([
        {"placement":"HEADER","target":"x-before-failure","operation":"SET","value_json":"synthetic-local"},
        {"placement":"BODY","target":"/messages/999/content","operation":"SET","value_json":"synthetic-unreachable"},
        {"placement":"HEADER","target":"x-after-failure","operation":"SET","value_json":"synthetic-unreachable"}
    ]))))).await;
    assert_eq!(status, StatusCode::OK);
    let failed_version = updated["data"]["variant"]["current_version_id"]
        .as_i64()
        .unwrap()
        .to_string();
    for protocol in ["OPENAI", "RESPONSES", "ANTHROPIC", "GEMINI"] {
        let (status, _, _) = send(
            &router,
            proxy_request(protocol, secret, "synthetic_patch_failed"),
        )
        .await;
        assert!(status.is_server_error());
    }
    state.flush_request_records().await;
    assert_eq!(upstream.requests.lock().unwrap().len(), before_patch + 4);
    #[derive(diesel::QueryableByName)]
    struct PatchBody {
        #[diesel(sql_type=diesel::sql_types::Text)]
        value: String,
    }
    let rows=cyder_database::test_support::SqliteFixtureConnection::connect(path.to_str().unwrap()).unwrap().load::<PatchBody>(format!("SELECT d.detail_json AS value FROM request_record_data d JOIN request_record r ON r.record_id=d.request_record_id WHERE r.api_key_id={key_id}")).unwrap();
    let patch_facts = rows
        .into_iter()
        .map(|r| serde_json::from_str::<Value>(&r.value).unwrap())
        .filter_map(|v| v.get("patch").cloned())
        .filter(|v| {
            v["version_ids"].as_array().is_some_and(|ids| {
                ids.iter()
                    .any(|id| id == &Value::String(failed_version.clone()))
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(patch_facts.len(), 4);
    for facts in patch_facts {
        assert_eq!(facts["result"], "FAILED");
        assert_eq!(facts["failed_rule"]["version_id"], failed_version);
        assert_eq!(facts["failed_rule"]["rule_ordinal"], 2);
    }
    let (status, _, _) = send(
        &router,
        request(
            Method::DELETE,
            &format!("{patch_path}/{patch_id}"),
            Some(access),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Two credentials share their User's RPM and lease; another User stays independent.
    let governed = &foreign["user"];
    let governed_id = governed["id"].as_i64().unwrap();
    cyder_database::user::UserWalletRepository::adjust(
        database.as_ref(),
        cyder_database::user::UserWalletAdjustmentInput {
            user_id: governed_id,
            operation_id: uuid::Uuid::new_v4(),
            operation: cyder_domain::credit::CreditAdjustmentOperation::SetTo,
            amount: cyder_domain::credit::ManagerAmountMicros::try_new(1_000_000).unwrap(),
            reason: "Synthetic shared admission wallet".into(),
            created_at: chrono::Utc::now().timestamp_millis(),
        },
    )
    .await
    .unwrap();
    let (status, _, _) = send(
        &router,
        request(
            Method::PUT,
            &format!("/api/admin/user/{governed_id}"),
            Some(access),
            Some(json!({"expected_revision":governed["revision"],
            "expected_policy_revision":governed["policy_revision"],
            "nickname":"Foreign records","is_enabled":true,
            "rate_limit_rpm":2,"max_concurrent_requests":1})),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let first_key = command(
        &router,
        foreign_access,
        "/api/me/keys",
        json!({"name":"Shared admission one"}),
    )
    .await;
    let second_key = command(
        &router,
        foreign_access,
        "/api/me/keys",
        json!({"name":"Shared admission two"}),
    )
    .await;
    let first_secret = first_key["api_key"].as_str().unwrap();
    let second_secret = second_key["api_key"].as_str().unwrap();
    let upstream_before = upstream.requests.lock().unwrap().len();
    let pending = tokio::spawn(router.clone().oneshot(proxy_request(
        "OPENAI",
        first_secret,
        "synthetic_cancel",
    )));
    let release = tokio::time::timeout(Duration::from_secs(5), cancellations.recv())
        .await
        .unwrap()
        .unwrap();
    let (status, _, _) = send(
        &router,
        proxy_request("RESPONSES", second_secret, "synthetic_concurrency_rejected"),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(upstream.requests.lock().unwrap().len(), upstream_before + 1);
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());
    drop(release);
    state.flush_request_records().await;
    let (status, _, _) = send(
        &router,
        proxy_request("ANTHROPIC", second_secret, "synthetic_after_cancel"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = send(
        &router,
        proxy_request("GEMINI", first_secret, "synthetic_shared_rpm_rejected"),
    )
    .await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(upstream.requests.lock().unwrap().len(), upstream_before + 2);
    let (status, _, _) = send(
        &router,
        proxy_request("OPENAI", secret, "synthetic_other_user_independent"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    state.flush_request_records().await;
    assert_eq!(upstream.requests.lock().unwrap().len(), upstream_before + 3);
    state.shutdown_persistence().await;
    upstream_task.abort();
    let _ = upstream_task.await;
}
