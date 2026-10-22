//! Real wallet settlements: local rejection cannot create billable dispatch;
//! restoration failure cannot erase or duplicate a successful upstream charge.
use super::*;
use cyder_domain::sensitive_content::{DigestLength, HashConfig};

async fn wallet(router: &Router, admin: &str, user: i64) -> Value {
    let (status, value, _) = send(
        router,
        request(
            Method::GET,
            &format!("/api/admin/user/{user}/wallet"),
            Some(admin),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    value["data"].clone()
}

async fn self_detail(router: &Router, access: &str, request_id: &str) -> Value {
    let (status, value, _) = send(
        router,
        request(
            Method::GET,
            &format!("/api/me/request-records/{request_id}"),
            Some(access),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(value["data"].get("valuation_lines").is_none());
    for forbidden in [
        "cost_attribution",
        "credit_account_id",
        "fx_rate_fact_id",
        "billing_mode",
    ] {
        assert!(
            !value.to_string().contains(forbidden),
            "{forbidden}: {value}"
        );
    }
    value["data"].clone()
}

fn assert_priced_wallet_detail(detail: &Value) {
    assert_eq!(detail["summary"]["consumption"]["state"], "DEBITED");
    assert_eq!(detail["summary"]["consumption"]["amount"], "0.0001");
    assert_eq!(
        detail["billing"]["request_charge"]["amount_picos"],
        "100000000"
    );
    assert_eq!(detail["billing"]["pricing"]["status"], "PARTIALLY_RATED");
    assert_eq!(
        detail["billing"]["pricing"]["subtotal_before_picos"],
        "100000000"
    );
    assert_eq!(
        detail["billing"]["pricing"]["subtotal_after_picos"],
        "100000000"
    );
    assert_eq!(
        detail["billing"]["pricing"]["wallet_amount_picos"],
        "100000000"
    );
    assert_eq!(
        detail["billing"]["pricing"]["wallet_settlement_status"],
        "PARTIALLY_SETTLED"
    );
    assert!(
        detail["billing"]["usage"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row.get("unknown_reason").is_some()
                || (row["accounting_role"] == "CHARGEABLE" && row.get("price").is_none())),
        "partial rating must retain an unknown or unpriced usage contribution"
    );
    assert!(detail["billing"]["tool"].is_null());
}

pub(super) async fn verify(
    router: &Router,
    state: &AppState,
    database: &DatabaseRuntime,
    db: &str,
    root: &Path,
    capture: &Upstream,
    admin: &str,
    access: &str,
    revision: &mut i64,
    user: i64,
) {
    let funding = manager(router, Method::POST, &format!("/api/admin/user/{user}/wallet/adjustments"), admin,
        json!({"operation_id":uuid::Uuid::new_v4().to_string(),"operation":"ADD","amount_micros":10_000,"reason":"synthetic sensitive-content settlement fixture"})).await;
    assert_eq!(funding["wallet"]["available_amount_picos"], "10000000000");
    let effective_from = chrono::Utc::now().timestamp_millis() + 500;
    let card = manager(router, Method::POST, "/api/admin/rate-card", admin,
        json!({"pricing_schema_version":5,"schedule_id":null,"name":"sensitive wallet fixture","scene":"CONVERSATION","currency_code":"USD","effective_from":effective_from,
        "pricing":{"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":"0","items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":"100000000"},"charge_trigger":"UPSTREAM_SUCCESS"}]},"tiers":[]},"scheduled":null}})).await;
    let effect_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while chrono::Utc::now().timestamp_millis() < effective_from {
        assert!(tokio::time::Instant::now() < effect_deadline);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    manager(router, Method::POST, "/api/admin/model", admin,
        json!({"provider_id":100,"public_name":"wallet-chat","upstream_model_name":"upstream-synthetic","capabilities":["CONVERSATION"],"is_enabled":true,"direct_access_enabled":true,
        "billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"WALLET_AND_COST","rate_card_id":card["id"]}]})).await;
    let model = "guard-provider/wallet-chat";
    let initial = wallet(router, admin, user).await;
    let consumed = initial["consumed_amount_picos"]
        .as_str()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    let mut billed = 0_i64;
    // All hashes are frozen at save and shared by the User's two credentials.
    for length in [
        DigestLength::Eight,
        DigestLength::Sixteen,
        DigestLength::SixtyFour,
    ] {
        let config = HashConfig {
            digest_length: length,
            ..HashConfig::default()
        };
        let original = "wallet-synthetic-original";
        let target = config.target(original, None).unwrap();
        let mut rule = exact(original, "unused", RuleAction::Replace);
        rule.replacement = Replacement::Hash { config };
        save_policy(router, access, revision, policy(vec![rule])).await;
        for (key_index, key) in [KEY_ONE, KEY_TWO].into_iter().enumerate() {
            let label = format!("wallet-hash-{}-{key_index}", target.expose().len());
            *capture.reply.lock().unwrap() = Reply::Echo;
            let before = capture.requests.lock().unwrap().len();
            let (status, value, bytes) = send(
                router,
                request(
                    Method::POST,
                    "/ai/chat/completions",
                    Some(key),
                    Some(conversation(model, original)),
                    Some(&label),
                ),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{value}");
            assert_eq!(value["choices"][0]["message"]["content"], original);
            let (record, rows) = wait_artifacts(state, db, &label).await;
            assert_eq!(record.status, "SUCCESS");
            let detail = self_detail(router, access, &record.request_id).await;
            assert_priced_wallet_detail(&detail);
            assert_eq!(detail["sensitive_content"]["status"], "EVALUATED");
            let actual = capture.requests.lock().unwrap();
            assert_eq!(actual.len(), before + 1);
            let upstream: Value = serde_json::from_slice(&actual.last().unwrap().1).unwrap();
            assert_eq!(upstream["messages"][0]["content"], target.expose());
            assert_eq!(
                artifact_bytes(root, &rows, "UPSTREAM_REQUEST"),
                actual.last().unwrap().1.as_ref()
            );
            drop(actual);
            assert_eq!(
                artifact_bytes(root, &rows, "DOWNSTREAM_RESPONSE"),
                bytes.as_ref()
            );
            billed += 100_000_000;
            let current = wallet(router, admin, user).await;
            assert_eq!(
                current["available_amount_picos"],
                (10_000_000_000_i64 - billed).to_string()
            );
            assert_eq!(
                current["consumed_amount_picos"],
                (consumed + billed).to_string()
            );
        }
    }
    // A configured target is not enough to restore it: only this request's
    // executed mapping may be used, even across two Keys of the same User.
    save_policy(
        router,
        access,
        revision,
        policy(vec![
            exact("wallet-original-a", "WALLET_TARGET_A", RuleAction::Replace),
            exact("wallet-original-b", "WALLET_TARGET_B", RuleAction::Replace),
        ]),
    )
    .await;
    for (key, original, expected, label) in [
        (
            KEY_ONE,
            "wallet-original-a",
            "wallet-original-a WALLET_TARGET_B",
            "wallet-map-isolation-a",
        ),
        (
            KEY_TWO,
            "wallet-original-b",
            "WALLET_TARGET_A wallet-original-b",
            "wallet-map-isolation-b",
        ),
    ] {
        *capture.reply.lock().unwrap() = Reply::Json(
            json!({"id":"wallet-isolation","object":"chat.completion","created":1,"model":"upstream-synthetic",
            "choices":[{"index":0,"message":{"role":"assistant","content":"WALLET_TARGET_A WALLET_TARGET_B"},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}),
        );
        let (status, value, bytes) = send(
            router,
            request(
                Method::POST,
                "/ai/chat/completions",
                Some(key),
                Some(conversation(model, original)),
                Some(label),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{value}");
        assert_eq!(value["choices"][0]["message"]["content"], expected);
        let (record, rows) = wait_artifacts(state, db, label).await;
        assert_eq!(
            artifact_bytes(root, &rows, "DOWNSTREAM_RESPONSE"),
            bytes.as_ref()
        );
        let summary =
            cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
                database,
                record.request_id,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(summary.input().restorations, 1);
        assert_eq!(summary.input().mappings, 1);
        billed += 100_000_000;
        assert_eq!(
            wallet(router, admin, user).await["available_amount_picos"],
            (10_000_000_000_i64 - billed).to_string()
        );
    }
    // BLOCK, crossing intervals and colliding custom targets reject before IO.
    for (label, rules, input, code) in [
        (
            "wallet-block",
            vec![exact("wallet-original", "WALLET_MARKER", RuleAction::Block)],
            "wallet-original",
            "SENSITIVE_CONTENT_BLOCKED",
        ),
        (
            "wallet-crossing",
            vec![
                exact("wallet-original", "WALLET_FIRST", RuleAction::Replace),
                exact("original-secret", "WALLET_SECOND", RuleAction::Replace),
            ],
            "wallet-original-secret",
            "SENSITIVE_CONTENT_RULE_CONFLICT",
        ),
        (
            "wallet-collision",
            vec![
                exact("wallet-original", "WALLET_TARGET", RuleAction::Replace),
                exact("wallet-other", "WALLET_TARGET", RuleAction::Replace),
            ],
            "wallet-original wallet-other",
            "SENSITIVE_CONTENT_REPLACEMENT_COLLISION",
        ),
    ] {
        save_policy(router, access, revision, policy(rules)).await;
        let before = capture.requests.lock().unwrap().len();
        let balance = wallet(router, admin, user).await;
        let (status, error, _) = send(
            router,
            request(
                Method::POST,
                "/ai/chat/completions",
                Some(KEY_ONE),
                Some(conversation(model, input)),
                Some(label),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {error}");
        assert_eq!(error["error"]["code"], code, "{label}");
        let (record, rows) = wait_artifacts(state, db, label).await;
        assert_eq!(capture.requests.lock().unwrap().len(), before);
        let detail = self_detail(router, access, &record.request_id).await;
        assert!(detail["billing"]["request_charge"].is_null());
        assert!(
            detail["billing"]["usage"]
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row.get("price").is_none())
        );
        if let Some(pricing) = detail["billing"]["pricing"].as_object() {
            assert_eq!(pricing["status"], "NOT_BILLABLE");
            assert_eq!(pricing["wallet_settlement_status"], "NOT_REQUIRED");
            assert_eq!(pricing["wallet_amount_picos"], "0");
        }
        assert_ne!(detail["summary"]["consumption"]["state"], "DEBITED");
        assert!(!detail["sensitive_content"].is_null());
        assert!(
            rows.iter()
                .all(|row| row.artifact_kind != "UPSTREAM_REQUEST"
                    && row.artifact_kind != "UPSTREAM_RESPONSE")
        );
        assert_eq!(wallet(router, admin, user).await, balance);
        let summary =
            cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
                database,
                record.request_id,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(summary.input().replacements, 0);
    }
    // Upstream success is still charged once when restored JSON exceeds the cap.
    let original = "\"".repeat(128);
    save_policy(
        router,
        access,
        revision,
        policy(vec![exact(&original, "WALLET_TARGET", RuleAction::Replace)]),
    )
    .await;
    *capture.reply.lock().unwrap() = Reply::Json(
        json!({"id":"wallet-expansion","object":"chat.completion","created":1,"model":"upstream-synthetic",
        "choices":[{"index":0,"message":{"role":"assistant","content":"WALLET_TARGET".repeat(5000)},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}),
    );
    let before = capture.requests.lock().unwrap().len();
    let (status, error, bytes) = send(
        router,
        request(
            Method::POST,
            "/ai/chat/completions",
            Some(KEY_ONE),
            Some(conversation(model, &original)),
            Some("wallet-local-response-failure"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "SENSITIVE_CONTENT_LIMIT_EXCEEDED");
    let (record, rows) = wait_artifacts(state, db, "wallet-local-response-failure").await;
    assert_eq!(record.upstream_outcome, "SUCCEEDED");
    let detail = self_detail(router, access, &record.request_id).await;
    assert_priced_wallet_detail(&detail);
    assert_eq!(detail["summary"]["status"], "ERROR");
    assert_eq!(detail["sensitive_content"]["status"], "FAILED");
    assert_eq!(capture.requests.lock().unwrap().len(), before + 1);
    assert_eq!(
        artifact_bytes(root, &rows, "UPSTREAM_RESPONSE"),
        capture.responses.lock().unwrap().last().unwrap().as_ref()
    );
    assert_eq!(
        artifact_bytes(root, &rows, "DOWNSTREAM_RESPONSE"),
        bytes.as_ref()
    );
    billed += 100_000_000;
    let final_wallet = wallet(router, admin, user).await;
    assert_eq!(
        final_wallet["available_amount_picos"],
        (10_000_000_000_i64 - billed).to_string()
    );
    assert_eq!(
        final_wallet["consumed_amount_picos"],
        (consumed + billed).to_string()
    );
    state.flush_request_records().await;
    assert_eq!(wallet(router, admin, user).await, final_wallet);
}
