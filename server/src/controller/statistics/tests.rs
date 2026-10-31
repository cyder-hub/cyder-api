use super::*;
use crate::service::app_state::create_test_app_state;
use axum::{
    body::{Body, to_bytes},
    http::{Method, Request, header},
};
use cyder_database::TestDatabase;
use serde_json::json;
use tower::ServiceExt;
fn upgrade_to_user_schema(database: &TestDatabase) {
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish(
            database.database_url(),
            std::time::Duration::from_secs(5),
        )
        .expect("statistics fixture should migrate to User Schema"),
    );
    database.refresh_statistics_schema_boundary();
}

async fn send_direct(
    app_state: &Arc<AppState>,
    method: Method,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    let body = if let Some(body) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&body).unwrap())
    } else {
        Body::empty()
    };
    let response = create_statistics_router()
        .with_state(Arc::clone(app_state))
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[test]
fn range_error_reports_dst_field_and_both_offsets() {
    let error = range_field_error(StatisticsTimeError::AmbiguousLocalDateTime {
        field: TimeField::End,
        first_offset_seconds: -14_400,
        second_offset_seconds: -18_000,
    });
    assert_eq!(error.field, "end_local");
    assert_eq!(error.reason, "AMBIGUOUS_LOCAL_DATETIME");
    assert_eq!(error.allowed_offsets_seconds, Some([-14_400, -18_000]));
}
#[tokio::test]
async fn context_and_resolution_are_closed_pure_and_authoritative() {
    let database = TestDatabase::new_sqlite_default("admin-time-http.sqlite").await;
    let app = create_test_app_state(database.clone()).await;
    let (status, context) = send_direct(&app, Method::GET, "/statistics/context", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(context["data"]["presets"].as_array().unwrap().len(), 11);
    assert_eq!(context["data"]["definition"]["statistics_epoch"], 4);
    assert_eq!(context["data"]["max_range_days"], 1827);
    assert!(context["data"].get("options").is_none());
    let anchor = context["data"]["server_time_ms"].as_i64().unwrap();
    let (status, resolved) = send_direct(
        &app,
        Method::POST,
        "/statistics/resolve-range",
        Some(json!({"time":{"kind":"PRESET","preset":"LAST_HOUR"},"as_of_ms":anchor})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["data"]["granularity"], "MINUTE");
    assert_eq!(
        resolved["data"]["current_buckets"]
            .as_array()
            .unwrap()
            .len(),
        61.min(if anchor % 60000 == 0 { 60 } else { 61 })
    );
    for (method, path, body) in [
        (Method::GET, "/statistics/context?unknown=1", None),
        (
            Method::POST,
            "/statistics/resolve-range",
            Some(json!({"time":{"kind":"PRESET","preset":"THIS_WEEK"}})),
        ),
        (
            Method::POST,
            "/statistics/resolve-range",
            Some(json!({"as_of_ms":anchor+1000000})),
        ),
    ] {
        assert_eq!(
            send_direct(&app, method, path, body).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let (status, error) = send_direct(
        &app,
        Method::POST,
        "/statistics/resolve-range",
        Some(
            json!({"time":{"kind":"CUSTOM","start_local":"bad","end_local":"2026-01-01T00:00:00"}}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["fields"][0]["field"], "start_local");
    database.runtime().close_and_drain().await;
}
async fn verify_blocks(database: &TestDatabase) {
    let key = crate::current_statistics_fixture::seed(database).await;
    let app = create_test_app_state(database.clone()).await;
    let measurement = cyder_database::runtime::DatabaseMeasurement::default();
    database
        .runtime()
        .set_test_measurement(Some(measurement.clone()));
    use cyder_database::statistics::facts::{FactReadPlan, StatisticsFacts};
    use cyder_domain::statistics::{StatisticsRange, operations::*};
    let time = json!({"kind":"CUSTOM","start_local":"1970-01-01T00:00:00","end_local":"1970-01-01T00:05:00"});
    for view in [OperationsView::Request, OperationsView::Component] {
        for filters in [
            OperationsFilters::default(),
            OperationsFilters {
                user_id: Some(key.user_id),
                api_key_id: Some(key.id),
                ..Default::default()
            },
            OperationsFilters {
                physical_model_id: Some(10),
                provider_id: Some(1),
                ..Default::default()
            },
            OperationsFilters {
                primary_model_id: Some(10),
                physical_model_id: Some(20),
                ..Default::default()
            },
        ] {
            let selection = OperationsSelection {
                view,
                grouping: OperationsGrouping::Physical,
                money_metric: OperationsMoneyMetric::Valuation,
                filters,
            };
            let (count, tokens, usd) = StatisticsFacts::fold(
                database,
                FactReadPlan::ranges(
                    selection,
                    vec![StatisticsRange {
                        start_ms: 0,
                        end_ms: 300000,
                    }],
                )
                .unwrap(),
                (0u64, 0u128, 0i128),
                move |totals, source| {
                    let cell = source.contribution(selection)?.total;
                    totals.0 += cell.request.counts.total().unwrap();
                    totals.1 += cell.usage.usage.known_token_lower_bound.known_sum;
                    totals.2 += cell.money.valuation.known_usd_picos;
                    Ok(())
                },
            )
            .await
            .unwrap();
            let input = json!({"time":time,"view":view,"filters":filters});
            let (status, current) = send_direct(
                &app,
                Method::POST,
                "/statistics/current",
                Some(input.clone()),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{current}");
            let data = &current["data"];
            let summary = &data["summary"];
            assert_eq!(summary["requests"]["total"], count.to_string());
            assert_eq!(summary["usage"]["total"]["known_sum"], tokens.to_string());
            let sum = data["summary"]["money"]["pricing"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    v["usd_amount_picos"]
                        .as_str()
                        .unwrap()
                        .parse::<i128>()
                        .unwrap()
                })
                .sum::<i128>();
            assert_eq!(sum, usd);
            assert_eq!(
                data["performance"].is_null(),
                view == OperationsView::Component
            );
            assert!(data.get("models").is_none() && data.get("previous").is_none());
            assert!(data["trend"].as_array().unwrap().len() <= 1000);
            for grouping in ["PROVIDER", "PHYSICAL", "LOGICAL"] {
                let mut models = input.clone();
                models["grouping"] = json!(grouping);
                models["page"] = json!({"limit":20});
                let (status, rows) =
                    send_direct(&app, Method::POST, "/statistics/models", Some(models)).await;
                assert_eq!(status, StatusCode::OK, "{rows}");
                assert!(rows["data"].get("trend").is_none());
                let sum = rows["data"]["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| {
                        r["current"]["requests"]["total"]
                            .as_str()
                            .unwrap()
                            .parse::<u64>()
                            .unwrap()
                    })
                    .sum::<u64>();
                assert_eq!(sum, count);
            }
        }
    }
    for (path, body) in [
        ("/statistics/overview", None),
        ("/statistics/today", Some(json!({}))),
        ("/statistics/lifetime", Some(json!({}))),
        ("/statistics/previous", Some(json!({}))),
        ("/statistics/analysis", Some(json!({"time":time}))),
        (
            "/statistics/options",
            Some(json!({"time":time,"kind":"USER"})),
        ),
    ] {
        let (status, result) = send_direct(
            &app,
            if body.is_some() {
                Method::POST
            } else {
                Method::GET
            },
            path,
            body,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{path} {result}");
        assert!(result["data"].get("trend").is_none() && result["data"].get("models").is_none());
    }
    for (path, body) in [
        ("/statistics/current", json!({"page":{"limit":20}})),
        ("/statistics/models", json!({"page":{"limit":5}})),
        ("/statistics/previous", json!({"time":time})),
        ("/statistics/analysis", json!({"view":"COMPONENT"})),
        ("/statistics/today", json!({"view":"REQUEST"})),
        ("/statistics/lifetime", json!({"filters":{}})),
        ("/statistics/options", json!({"kind":"API_KEY"})),
    ] {
        let (status, error) = send_direct(&app, Method::POST, path, Some(body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {error}");
    }
    let (status,error)=send_direct(&app,Method::POST,"/statistics/current",Some(json!({"expected_definition":{"statistics_epoch":3,"quality_version":2,"histogram_version":1}}))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], 1260);
    for path in ["/statistics/home", "/statistics/usage"] {
        assert_eq!(
            send_direct(&app, Method::POST, path, Some(json!({})))
                .await
                .0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(measurement.snapshot().request_json_read_statements, 0);
    assert_eq!(measurement.snapshot().writes, 0);
    measurement.reset();
    assert_eq!(
        send_direct(&app, Method::GET, "/statistics/overview", None)
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        measurement.snapshot().source_assemblies,
        0,
        "overview never assembles request facts"
    );
    assert_eq!(measurement.snapshot().request_json_read_statements, 0);
}
#[tokio::test]
async fn sqlite_native_blocks_match_facts_and_reject_retired_contracts() {
    let database = TestDatabase::new_sqlite_default("admin-blocks-http.sqlite").await;
    verify_blocks(&database).await;
    database.runtime().close_and_drain().await;
}
#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres17_native_blocks_match_facts_and_reject_retired_contracts() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        cyder_database::test_support::phase2_source28_postgres::DATABASE,
        "postgres",
    );
    let database = TestDatabase::new_postgres(&url).await;
    verify_blocks(&database).await;
    database.runtime().close_and_drain().await;
}
