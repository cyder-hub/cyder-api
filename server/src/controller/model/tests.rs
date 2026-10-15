use super::*;

#[test]
fn capability_model_routes_build() {
    let _ = create_model_controller_router();
}

#[test]
fn model_profile_payload_accepts_only_one_four_state_policy() {
    for mode in cyder_domain::cost::accounting::AccountingMode::ALL {
        let value = serde_json::json!({
            "expected_revision": 2,
            "accounting_mode": mode,
            "rate_card_id": 11,
        });
        let payload: UpdateBillingProfileRequest = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(payload.accounting_mode, mode);
        for (field, extra) in [
            ("mode", serde_json::json!("FREE")),
            ("requires_wallet", serde_json::json!(false)),
            ("includes_cost", serde_json::json!(true)),
        ] {
            let mut duplicated = value.clone();
            duplicated[field] = extra;
            assert!(serde_json::from_value::<UpdateBillingProfileRequest>(duplicated).is_err());
        }
    }
    for mode in ["FREE", "METERED", "UNCLASSIFIED", "UNKNOWN"] {
        assert!(
            serde_json::from_value::<UpdateBillingProfileRequest>(serde_json::json!({
                "expected_revision": 0, "accounting_mode": mode, "rate_card_id": null,
            }))
            .is_err()
        );
    }
    assert!(
        serde_json::from_value::<BillingProfilePayload>(serde_json::json!({
            "scene": "CONVERSATION", "mode": "FREE", "rate_card_id": null,
        }))
        .is_err()
    );
}

#[tokio::test]
async fn current_accounting_http_keeps_defaults_four_modes_noop_and_model_state_independent() {
    use axum::{
        body::{Body, to_bytes},
        http::{Method, Request, StatusCode, header},
    };
    use cyder_database::catalog_v2::CatalogV2Repository as Repo;
    use cyder_domain::{
        cost::{accounting::AccountingMode, rate_card::v4::PricingPayloadV4},
        user::UserOperation,
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;
    async fn send(
        state: &Arc<AppState>,
        method: Method,
        path: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        let response = create_model_controller_router()
            .layer(axum::Extension(
                crate::service::admin::model::audit_tests::actor(UserOperation::ModelManagement),
            ))
            .with_state(state.clone())
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }
    let (db, state, provider) = crate::service::admin::model::import_models::tests::fixture(
        "current-accounting-http.sqlite",
    )
    .await;
    let(status,created)=send(&state,Method::POST,"/model",json!({"provider_id":provider,"public_name":"Accounted model","upstream_model_name":"accounted-model","capabilities":["CONVERSATION"]})).await;
    assert_eq!(status, StatusCode::OK, "{created}");
    let mid = created["data"]["id"].as_i64().unwrap();
    let initial = Repo::list_accounting_profiles(state.database(), Some(mid))
        .await
        .unwrap()
        .remove(0);
    assert_eq!(initial.current.accounting_mode, AccountingMode::CostOnly);
    assert!(initial.current.rate_card_id.is_none());
    assert_eq!(
        serde_json::to_value(&initial.current)
            .unwrap()
            .as_object()
            .unwrap()
            .len(),
        6
    );
    for mode in [AccountingMode::WalletOnly, AccountingMode::WalletAndCost] {
        let (status, error) = send(
            &state,
            Method::PUT,
            &format!("/model/{mid}/billing-profile/CONVERSATION"),
            json!({"expected_revision":0,"accounting_mode":mode,"rate_card_id":null}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    }
    let pricing:PricingPayloadV4=serde_json::from_value(json!({"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":10,"pricing_quantity":1},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null})).unwrap();
    let make_card = |name: &str, scene| crate::service::admin::rate_card::CreateRateCardV4Input {
        name: name.into(),
        description: None,
        scene,
        currency_code: "USD".into(),
        effective_from: chrono::Utc::now().timestamp_millis() + 600_000,
        schedule_id: None,
        pricing: pricing.clone(),
    };
    let valid = state
        .admin()
        .rate_card
        .create_v4(make_card("Conversation card", BillingScene::Conversation))
        .await
        .unwrap();
    let wrong = state
        .admin()
        .rate_card
        .create_v4(make_card("Image card", BillingScene::ImageGeneration))
        .await
        .unwrap();
    let (status, error) = send(
        &state,
        Method::PUT,
        &format!("/model/{mid}/billing-profile/CONVERSATION"),
        json!({"expected_revision":0,"accounting_mode":"WALLET_ONLY","rate_card_id":wrong.id}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    let mut revision = 0;
    let mut version_ids = std::collections::BTreeSet::from([initial.current.id]);
    for mode in AccountingMode::ALL {
        let body =
            json!({"expected_revision":revision,"accounting_mode":mode,"rate_card_id":valid.id});
        let (status, response) = send(
            &state,
            Method::PUT,
            &format!("/model/{mid}/billing-profile/CONVERSATION"),
            body,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        revision += 1;
        assert_eq!(response["data"]["revision"], revision);
        assert!(response["data"].get("version_no").is_none());
        assert_eq!(
            response["data"]["accounting_mode"],
            serde_json::to_value(mode).unwrap()
        );
        let version = response["data"]["version_id"].as_i64().unwrap();
        assert!(version_ids.insert(version));
        let saved = Repo::get_accounting_profile(state.database(), initial.root.id)
            .await
            .unwrap();
        let body =
            json!({"expected_revision":revision,"accounting_mode":mode,"rate_card_id":valid.id});
        let (status, noop) = send(
            &state,
            Method::PUT,
            &format!("/model/{mid}/billing-profile/CONVERSATION"),
            body,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{noop}");
        assert_eq!(noop["data"]["version_id"], version);
        assert_eq!(
            Repo::get_accounting_profile(state.database(), initial.root.id)
                .await
                .unwrap(),
            saved
        );
    }
    let before = Repo::get_accounting_profile(state.database(), initial.root.id)
        .await
        .unwrap();
    let(status,disabled)=send(&state,Method::PUT,&format!("/model/{mid}"),json!({"expected_revision":0,"public_name":"Accounted model","upstream_model_name":"accounted-model","capabilities":["CONVERSATION"],"default_image_tool_model_id":null,"is_enabled":false,"direct_access_enabled":true})).await;
    assert_eq!(status, StatusCode::OK, "{disabled}");
    assert_eq!(
        Repo::get_accounting_profile(state.database(), initial.root.id)
            .await
            .unwrap(),
        before
    );
    state.evidence_writer().close_and_drain().await;
    db.runtime().close_and_drain().await;
}
