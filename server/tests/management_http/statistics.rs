use crate::{
    native_http::{application, request, send},
    patch::{account, command},
};
use axum::http::{Method, StatusCode};
use serde_json::json;
use std::collections::BTreeSet;

#[test]
fn management_statistics_keep_native_blocks_and_reject_definition_negotiation() {
    crate::native_http::run_child("statistics::statistics_child");
}
#[tokio::test]
#[ignore = "exact native HTTP child; independent CONFIG process"]
async fn statistics_child() {
    let (_database, _state, router) = application().await;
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
    let admin = boot["data"]["access_token"].as_str().unwrap();
    let manager = account(&router, admin, "stats_manager", true).await;
    let user = account(&router, admin, "stats_user", false).await;
    let root = "/api/admin/statistics";
    let context = command(
        &router,
        Method::GET,
        &format!("{root}/context"),
        &manager,
        None,
    )
    .await;
    assert_eq!(
        context
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([
            "timezone",
            "server_time_ms",
            "max_range_days",
            "max_points",
            "presets",
            "granularities",
            "model_page_sizes"
        ])
    );
    assert_eq!(context["presets"].as_array().unwrap().len(), 11);
    let anchor = context["server_time_ms"].as_i64().unwrap();
    assert_eq!(anchor % 1000, 0);
    for preset in context["presets"].as_array().unwrap() {
        let resolved = command(
            &router,
            Method::POST,
            &format!("{root}/resolve-range"),
            &manager,
            Some(json!({"time":{"kind":"PRESET","preset":preset},"as_of_ms":anchor})),
        )
        .await;
        assert_eq!(resolved["as_of_ms"], anchor);
        assert!(resolved["current"]["start_ms"].is_i64());
    }
    for token in [admin, &manager] {
        let overview = command(
            &router,
            Method::GET,
            &format!("{root}/overview"),
            token,
            None,
        )
        .await;
        assert_eq!(overview["query_complete"], true);
        assert!(overview.get("definition").is_none());
        assert_eq!(overview["resources"]["users"], "3");
        for view in ["REQUEST", "COMPONENT"] {
            let current = command(
                &router,
                Method::POST,
                &format!("{root}/current"),
                token,
                Some(json!({"view":view,"as_of_ms":anchor})),
            )
            .await;
            assert_eq!(current["query_complete"], true);
            assert_eq!(current["summary"]["requests"]["total"], "0");
            assert_eq!(current["performance"].is_null(), view == "COMPONENT");
            for measure in ["pricing", "cost", "wallet"] {
                assert!(current["summary"]["money"][measure].is_array());
            }
            assert!(current.get("definition").is_none());
            assert!(current["trend"].as_array().unwrap().len() <= 1000);
        }
        for block in [
            "today", "lifetime", "previous", "models", "analysis", "options",
        ] {
            let body = if block == "options" {
                json!({"kind":"PROVIDER","as_of_ms":anchor})
            } else {
                json!({"as_of_ms":anchor})
            };
            let data = command(
                &router,
                Method::POST,
                &format!("{root}/{block}"),
                token,
                Some(body),
            )
            .await;
            assert_eq!(data["query_complete"], true);
            assert!(data.get("definition").is_none());
            if block == "models" {
                assert_eq!(data["total"], "0");
                assert_eq!(data["page"]["limit"], 50);
            }
            if block == "analysis" {
                assert!(data["quality"]["total_duration"].get("version").is_none());
            }
        }
    }
    for block in [
        "resolve-range",
        "today",
        "lifetime",
        "current",
        "previous",
        "models",
        "analysis",
        "options",
    ] {
        let (status, error, _) = send(
            &router,
            request(
                Method::POST,
                &format!("{root}/{block}"),
                Some(&manager),
                Some(json!({"future_dimension":true})),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{block}: {error}");
        assert_eq!(error["code"], 1001);
        assert!(error.get("definition").is_none());
    }
    for (method, path, body) in [
        (Method::GET, format!("{root}/context"), None),
        (Method::POST, format!("{root}/current"), Some(json!({}))),
    ] {
        let (status, _, _) = send(&router, request(method, &path, Some(&user), body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn current_reads_bound_running_and_total_admission_and_release_cancelled_queues() {
    use cyder_api::{
        config::MetricsConfig,
        service::metrics::{MetricsError, MetricsService, QueryReadTestGate},
    };
    use cyder_database::TestDatabase;
    use std::{sync::Arc, time::Duration};
    let db = TestDatabase::new_sqlite_default("statistics-public-admission.sqlite").await;
    let metrics = Arc::new(MetricsService::new(db.runtime(), MetricsConfig::default()));
    let gate = QueryReadTestGate::new();
    metrics.set_statistics_query_test_gate(Some(gate.clone()));
    let mut calls = Vec::new();
    for _ in 0..2 {
        let owner = metrics.clone();
        calls.push(tokio::spawn(
            async move { owner.management_overview().await },
        ));
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        while metrics.statistics_query_test_snapshot() != (2, 2) || gate.entered() != 2 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    for _ in 2..128 {
        let owner = metrics.clone();
        calls.push(tokio::spawn(
            async move { owner.management_overview().await },
        ));
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        while metrics.statistics_query_test_snapshot() != (128, 2) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(matches!(
        metrics.request_stats(0, 1).await,
        Err(MetricsError::ReadBusy)
    ));
    let queued = calls.pop().unwrap();
    queued.abort();
    assert!(queued.await.unwrap_err().is_cancelled());
    tokio::time::timeout(Duration::from_secs(5), async {
        while metrics.statistics_query_test_snapshot() != (127, 2) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(metrics.statistics_query_test_started(), 2);
    metrics.close_statistics_reads_for_test();
    for call in calls {
        assert!(matches!(call.await.unwrap(), Err(MetricsError::ReadBusy)));
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        while metrics.statistics_query_test_snapshot() != (0, 0) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(gate.entered(), 2);
    db.runtime().close_and_drain().await;
}
