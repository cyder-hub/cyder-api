use super::{dataset::Dataset, http::Application, seed::Fixture};
use crate::{Job, save};
use cyder_api::service::http_server;
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, sync::Arc};

pub async fn run(job: &Job, listener: std::net::TcpListener) -> Result<Value, String> {
    let fixture = Fixture::new("sqlite", job.anchor_ms).await;
    let dataset = Dataset::seed(&fixture, 10000, &job.output).await;
    let app = Application::new(&fixture).await;
    app.state
        .start_background_workers()
        .await
        .map_err(|_| "frontend host workers failed".to_string())?;
    let listener = tokio::net::TcpListener::from_std(listener).unwrap();
    let address = listener.local_addr().unwrap();
    let private = job
        .private_root
        .as_ref()
        .expect("frontend runner owns private credentials");
    let bridge = private.join("connection.json");
    let input = json!({"base":format!("http://{address}"),"password":fixture.password,"admin_username":"admin","user_username":format!("benchmark_{:02}",dataset.selected_user)});
    std::fs::write(&bridge, serde_json::to_vec(&input).unwrap()).unwrap();
    std::fs::set_permissions(&bridge, std::fs::Permissions::from_mode(0o600)).unwrap();
    save(
        job.output.join("host.json"),
        &json!({"base":format!("http://{address}"),"pid":std::process::id(),"fixture":"fixture.json","selected_user_index":dataset.selected_user,"selected_model_index":dataset.selected_model,"detail_request_id":dataset.details[&1],"query_read":cyder_api::config::CONFIG.query_read,"performance_log":cyder_api::config::CONFIG.performance_log,"database_process_metrics":null}),
    );
    let shutdown_state = Arc::clone(&app.state);
    let signal = tokio::spawn(async move {
        let mut signal =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
        shutdown_state
            .select_shutdown_outcome(async {
                signal.recv().await;
            })
            .await;
        shutdown_state.notify_external_shutdown();
    });
    let report = http_server::run(
        listener,
        app.router
            .clone()
            .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        Arc::clone(&app.state),
    )
    .await;
    app.close().await;
    signal.abort();
    fixture.close().await;
    let log_root = std::path::PathBuf::from(std::env::var_os("CYDER_DATA_DIR").unwrap())
        .join("logs/performance");
    let mut events = vec![];
    for entry in std::fs::read_dir(log_root).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "jsonl") {
            continue;
        }
        for line in std::fs::read_to_string(path).unwrap().lines() {
            let source: Value = serde_json::from_str(line).unwrap();
            if source["source"] != "SERVER" {
                continue;
            }
            let mut event = serde_json::Map::new();
            for key in [
                "utc_ms",
                "kind",
                "operation",
                "correlation_id",
                "outcome",
                "duration_us",
                "sql_count",
                "sql_duration_us",
                "max_sql_duration_us",
                "sql_error_count",
                "overlapping_sql",
                "stages",
                "unavailable_stages",
            ] {
                if let Some(value) = source.get(key) {
                    event.insert(key.into(), value.clone());
                }
            }
            events.push(Value::Object(event));
        }
    }
    save(
        job.output.join("server-performance.json"),
        &json!({"events":events,"limits":{"sql_duration_is_database_cpu":false,"phase_durations_may_overlap":true}}),
    );
    std::fs::remove_file(&bridge).unwrap();
    assert!(!bridge.exists());
    assert_eq!(report.accept_errors, 0);
    assert_eq!(report.unfinished, 0);
    let mut result: Value = std::fs::read(job.output.join("results.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| json!({"scenarios":[]}));
    result["host_shutdown"] =
        json!({"graceful":true,"unfinished_requests":0,"private_bridge_removed":true});
    Ok(result)
}
