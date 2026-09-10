use super::*;

#[tokio::test]
async fn http_cost_fact_view_is_single_read_only_and_safe() {
    let database =
        TestDatabase::new_sqlite_default("request-record-controller-cost-fact.sqlite").await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database.clone()).await;
    let request_id = "00000000-0000-0000-0000-000000000041";
    let record = success_record_fixture(request_id, 1_700_000_001_000);
    let envelope =
        EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
            .unwrap();
    RequestRecordRepository::persist_envelope(&database, &envelope)
        .await
        .unwrap();
    let response = send(
        &app_state,
        &format!("/request-records/{request_id}/cost-facts"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json_body(response).await;
    assert_eq!(body["code"], 0);
    assert_eq!(body["data"]["request_id"], request_id);
    assert_eq!(body["data"]["reported"], Value::Null);
    assert_eq!(body["data"]["settlement"], Value::Null);
    assert_eq!(body["data"]["comparison"]["state"], "INCOMPARABLE");
    assert_eq!(body["data"]["comparison"]["reason"], "LOCAL_NOT_RATED");
    let data = body["data"].as_object().unwrap();
    assert!(!data.contains_key("latest"));
    assert!(!data.contains_key("history"));
    let local = data["local"].as_object().unwrap();
    assert!(!local.contains_key("revision"));
    assert_eq!(local["fact"]["schema_version"], 2);
    assert_eq!(local["fact"]["billing_mode"], "METERED");
    assert_eq!(local["fact"]["status"], "UNRATED");
    assert_eq!(local["fact"]["context"]["state"], "MISSING_BINDING");
    assert_eq!(local["fact"]["issues"][0]["code"], "MISSING_BINDING");
    assert!(local["fact"].get("trigger").is_none());
    assert!(local["fact"].get("reason").is_none());

    for uri in [
        format!("/request-records/{request_id}/cost-facts?latest=true"),
        "/request-records/not-a-uuid/cost-facts".to_string(),
    ] {
        let response = send(&app_state, &uri).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(json_body(response).await["code"], 1514);
    }
    let response = send(
        &app_state,
        "/request-records/00000000-0000-0000-0000-000000000099/cost-facts",
    )
    .await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(json_body(response).await["code"], 1515);

    database
        .execute_sqlite_batch("ALTER TABLE cost_fact RENAME TO cost_fact_unavailable;")
        .await
        .unwrap();
    let response = send(
        &app_state,
        &format!("/request-records/{request_id}/cost-facts"),
    )
    .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let body = json_body(response).await;
    assert_eq!(body["code"], 1100);
    assert_eq!(body["msg"], "CostFact operation failed");
    assert_eq!(body.as_object().unwrap().len(), 2);
}
#[tokio::test]
async fn cost_fact_router_exposes_only_the_read_view() {
    let database = TestDatabase::new_sqlite_default(
        "request-record-controller-cost-fact-negative-routes.sqlite",
    )
    .await;
    database.seed_terminal_evidence_identity_fixture().await;
    let app_state = create_test_app_state(database).await;
    let request_id = "00000000-0000-0000-0000-000000000043";
    for (method, uri, expected) in [
        (Method::GET, "/cost", StatusCode::NOT_FOUND),
        (Method::GET, "/cost-catalog", StatusCode::NOT_FOUND),
        (
            Method::POST,
            &format!("/request-records/{request_id}/cost-facts/bulk"),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::POST,
            &format!("/request-records/{request_id}/cost-facts/override"),
            StatusCode::NOT_FOUND,
        ),
        (
            Method::PUT,
            &format!("/request-records/{request_id}/cost-facts"),
            StatusCode::METHOD_NOT_ALLOWED,
        ),
        (
            Method::DELETE,
            &format!("/request-records/{request_id}/cost-facts"),
            StatusCode::METHOD_NOT_ALLOWED,
        ),
    ] {
        let response = create_request_record_router()
            .with_state(Arc::clone(&app_state))
            .oneshot(
                Request::builder()
                    .method(method.clone())
                    .uri(uri)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{method} {uri}");
    }
}
