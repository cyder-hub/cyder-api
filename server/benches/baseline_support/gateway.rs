use super::{http::Application, seed::Fixture};
use crate::{Job, begin_scenario, save, summary};
use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use bytes::Bytes;
use cyder_api::service::http_server;
use cyder_database::{
    provider::ProviderVersionedRepository,
    test_support::{fresh::rows, terminal_read::load_terminal},
    user_admission_policy::UserAdmissionPolicyRepository,
};
use cyder_domain::{
    cost::accounting::AccountingMode, provider::ProviderVersionDraft,
    user::UserAdmissionPolicyDraft,
};
use cyder_object_store::test_support::FixedMinioFixture;
use futures::{FutureExt, StreamExt};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::Read,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone)]
struct Mock {
    finite: Bytes,
    chunks: Arc<Vec<Bytes>>,
    error: bool,
    cancel: bool,
}

fn retain_performance(job: &Job, round: usize) -> Value {
    let data = cyder_api::config::CONFIG_PATHS
        .persistence
        .data_dir
        .as_ref()
        .unwrap();
    assert!(
        data.starts_with(
            job.private_root
                .as_ref()
                .expect("private benchmark resource owner")
        )
    );
    let source = data.join("logs/performance");
    let target = job.output.join(format!("round-{round}-performance"));
    std::fs::create_dir_all(&target).unwrap();
    let mut files = std::fs::read_dir(&source)
        .unwrap()
        .map(|entry| entry.unwrap())
        .collect::<Vec<_>>();
    files.sort_by_key(|entry| entry.file_name());
    let files = files.into_iter().filter(|entry| entry.file_type().unwrap().is_file()
        && entry.path().extension().is_some_and(|extension| extension == "jsonl"))
        .map(|entry| {
            let destination = target.join(entry.file_name());
            let bytes = std::fs::copy(entry.path(), &destination).unwrap();
            let mut file = std::fs::File::open(&destination).unwrap();
            let mut digest = Sha256::new();
            let mut buffer = [0_u8; 64 * 1024];
            loop {
                let read = file.read(&mut buffer).unwrap();
                if read == 0 { break; }
                digest.update(&buffer[..read]);
            }
            json!({"path":destination.strip_prefix(&job.output).unwrap(),"bytes":bytes,"sha256":format!("{:x}",digest.finalize())})
        }).collect::<Vec<_>>();
    assert!(
        !files.is_empty(),
        "gateway timings must retain their production observer output"
    );
    json!({"files":files,"captured_after_shutdown_flush":true,"slow_request_ms":1,"slow_database_ms":1,
        "scope":"job-local log snapshot; select the current round by request parent_id and retain loss metadata"})
}
async fn generate(State(mock): State<Mock>, Json(request): Json<Value>) -> Response {
    if mock.error {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":{"message":"controlled benchmark 500","type":"server_error"}})),
        )
            .into_response();
    }
    if request["stream"] != true {
        return ([("content-type", "application/json")], mock.finite).into_response();
    }
    let chunks = mock.chunks;
    let stream = futures::stream::unfold(
        (chunks, 0usize, mock.cancel),
        |(chunks, index, cancel)| async move {
            if index == chunks.len() {
                return None;
            }
            // Cancellation has a paced tail so disconnect is observed before terminal usage.
            if cancel && index > 1 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            } else {
                tokio::task::yield_now().await;
            }
            Some((
                Ok::<_, std::convert::Infallible>(chunks[index].clone()),
                (chunks, index + 1, cancel),
            ))
        },
    );
    (
        [("content-type", "text/event-stream")],
        Body::from_stream(stream),
    )
        .into_response()
}
fn mock(error: bool, cancel: bool) -> Mock {
    let finite=serde_json::to_vec(&json!({"id":"chatcmpl-benchmark","object":"chat.completion","created":1,"model":"benchmark-upstream","choices":[{"index":0,"message":{"role":"assistant","content":"b".repeat(65536)},"finish_reason":"stop"}],"usage":{"prompt_tokens":10,"prompt_tokens_details":{"cached_tokens":0},"completion_tokens":20,"completion_tokens_details":{"reasoning_tokens":0},"total_tokens":30}})).unwrap();
    let event = |delta: Value, finish: Value, usage: Value| {
        Bytes::from(format!(
            "data: {}\n\n",
            json!({"id":"chatcmpl-benchmark","object":"chat.completion.chunk","created":1,"model":"benchmark-upstream","choices":[{"index":0,"delta":delta,"finish_reason":finish}],"usage":usage})
        ))
    };
    let mut chunks = vec![event(json!({"role":"assistant"}), Value::Null, Value::Null)];
    for _ in 0..32 {
        chunks.push(event(
            json!({"content":"b".repeat(2048)}),
            Value::Null,
            Value::Null,
        ));
    }
    chunks.push(event(
        json!({}),
        json!("stop"),
        json!({"prompt_tokens":10,"prompt_tokens_details":{"cached_tokens":0},"completion_tokens":20,"completion_tokens_details":{"reasoning_tokens":0},"total_tokens":30}),
    ));
    chunks.push(Bytes::from_static(b"data: [DONE]\n\n"));
    Mock {
        finite: Bytes::from(finite),
        chunks: Arc::new(chunks),
        error,
        cancel,
    }
}
fn request(
    protocol: &str,
    base: &str,
    model: &str,
    secret: &str,
    stream: bool,
    client: &reqwest::Client,
) -> reqwest::Request {
    let (path, body) = match protocol {
        "openai" => (
            "/ai/openai/chat/completions".into(),
            json!({"model":model,"messages":[{"role":"user","content":"benchmark"}],"stream":stream,"stream_options":{"include_usage":true}}),
        ),
        "responses" => (
            "/ai/responses".into(),
            json!({"model":model,"input":"benchmark","stream":stream}),
        ),
        "anthropic" => (
            "/ai/anthropic/messages".into(),
            json!({"model":model,"max_tokens":32,"messages":[{"role":"user","content":"benchmark"}],"stream":stream}),
        ),
        "gemini" => (
            format!(
                "/ai/gemini/models/{model}:{}",
                if stream {
                    "streamGenerateContent?alt=sse"
                } else {
                    "generateContent"
                }
            ),
            json!({"contents":[{"role":"user","parts":[{"text":"benchmark"}]}]}),
        ),
        _ => unreachable!(),
    };
    let mut builder = client.post(format!("{base}{path}")).json(&body);
    builder = match protocol {
        "anthropic" => builder
            .header("x-api-key", secret)
            .header("anthropic-version", "2023-06-01"),
        "gemini" => builder.header("x-goog-api-key", secret),
        _ => builder.bearer_auth(secret),
    };
    builder.build().unwrap()
}
fn text(protocol: &str, body: &[u8], stream: bool) -> String {
    let field = |v: &Value| -> String {
        match protocol {
            "openai" => v["choices"][0][if stream { "delta" } else { "message" }]["content"]
                .as_str()
                .unwrap_or("")
                .into(),
            "responses" => {
                if stream {
                    if v["type"] == "response.output_text.delta" {
                        v["delta"].as_str().unwrap_or("").into()
                    } else {
                        String::new()
                    }
                } else {
                    v["output"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .flat_map(|v| v["content"].as_array().into_iter().flatten())
                        .filter_map(|v| v["text"].as_str())
                        .collect()
                }
            }
            "anthropic" => {
                if stream {
                    v["delta"]["text"].as_str().unwrap_or("").into()
                } else {
                    v["content"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter_map(|v| v["text"].as_str())
                        .collect()
                }
            }
            "gemini" => v["candidates"][0]["content"]["parts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v["text"].as_str())
                .collect(),
            _ => unreachable!(),
        }
    };
    if !stream {
        return field(&serde_json::from_slice(body).unwrap());
    }
    std::str::from_utf8(body)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter_map(|v| serde_json::from_str::<Value>(v).ok())
        .map(|v| field(&v))
        .collect()
}
async fn operation(
    job: &Job,
    scenario: &crate::Scenario,
    client: &reqwest::Client,
    request: reqwest::Request,
    protocol: &str,
    stream: bool,
    cancel: bool,
    error: bool,
    index: usize,
    phase: &str,
    round: usize,
) -> Value {
    let began = Instant::now();
    let mut response = client
        .execute(request)
        .await
        .expect("controlled gateway transport");
    let header_ns = began.elapsed().as_nanos();
    let status = response.status().as_u16();
    let request_id = response
        .headers()
        .get("x-request-id")
        .expect("gateway request id")
        .to_str()
        .unwrap()
        .to_string();
    let mut body = vec![];
    let mut first_body_ns = None;
    let mut first_content_ns = None;
    while let Some(chunk) = response.chunk().await.expect("controlled response body") {
        first_body_ns.get_or_insert_with(|| began.elapsed().as_nanos());
        body.extend_from_slice(&chunk);
        if cancel && text_for_cancel(&body) {
            first_content_ns.get_or_insert_with(|| began.elapsed().as_nanos());
            if cancel {
                break;
            }
        }
    }
    drop(response);
    let elapsed_ns = began.elapsed().as_nanos();
    if error {
        assert!(status >= 500);
    } else {
        assert_eq!(status, 200);
        if cancel {
            assert!(first_content_ns.is_some());
        } else {
            assert_eq!(text(protocol, &body, stream), "b".repeat(65536));
        }
    }
    let value = json!({"round":round,"index":index,"phase":phase,"status":"success","business_outcome":if cancel{"client_cancel"}else if error{"upstream_error"}else{"success"},"operations":1,"elapsed_ns":elapsed_ns,"headers_ns":header_ns,"first_body_ns":first_body_ns,"first_content_ns":first_content_ns,"http_status":status,"request_id":request_id,"response_wire_bytes":body.len(),"response_sha256":format!("{:x}",Sha256::digest(&body))});
    crate::retain_sample(job, scenario, &value);
    value
}
fn text_for_cancel(body: &[u8]) -> bool {
    // The only cancellation recipe is OpenAI; role-only chunks do not qualify.
    std::str::from_utf8(body).is_ok_and(|s| {
        s.lines()
            .filter_map(|s| s.strip_prefix("data: "))
            .filter_map(|s| serde_json::from_str::<Value>(s).ok())
            .any(|v| {
                v["choices"][0]["delta"]["content"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
            })
    })
}

async fn run_round(
    job: &Job,
    scenario: &crate::Scenario,
    round: usize,
    mock_address: std::net::SocketAddr,
) -> Value {
    let p = &scenario.parameters;
    let preparation = Instant::now();
    let mut fixture = Fixture::with_mode(
        p["db"].as_str().unwrap(),
        job.anchor_ms,
        Some(AccountingMode::WalletAndCost),
    )
    .await;
    let provider_id = fixture.models[0].provider_id;
    let aggregate = ProviderVersionedRepository::get(&fixture.database, provider_id)
        .await
        .unwrap();
    let mut draft = ProviderVersionDraft {
        name: aggregate.root.name,
        is_enabled: true,
        credential_selection_mode: aggregate.current.credential_selection_mode,
        channel_type: aggregate.current.channel_type,
        channel_config: aggregate.current.channel_config,
    };
    draft.channel_config=serde_json::from_value(json!({"channel_type":"OPENAI_COMPATIBLE","config":{"base_url":format!("http://{mock_address}/v1"),"use_proxy":false,"generation_api_policy":{"default_api":"chat_completions","disabled_apis":[]}}})).unwrap();
    let version = fixture.database.runtime().id_generator().generate_id();
    ProviderVersionedRepository::update_provider(
        &fixture.database,
        provider_id,
        aggregate.root.revision,
        version,
        job.anchor_ms,
        draft,
    )
    .await
    .unwrap();
    for model in &mut fixture.models {
        if model.provider_id == provider_id {
            model.provider_version_id = version;
        }
    }
    let user = &fixture.users[2];
    let policy = UserAdmissionPolicyRepository::get(&fixture.database, user.id)
        .await
        .unwrap();
    UserAdmissionPolicyRepository::update(
        &fixture.database,
        user.id,
        policy.revision(),
        job.anchor_ms,
        UserAdmissionPolicyDraft {
            rate_limit_rpm: Some(100000),
            max_concurrent_requests: Some(32),
        },
    )
    .await
    .unwrap();
    let app = Application::new(&fixture).await;
    let admin = app.login(&fixture, 0).await;
    let group = app
        .call(
            axum::http::Method::POST,
            "/api/admin/user-groups",
            Some(&admin),
            Some(json!({"name":"Benchmark gateway access","default_action":"ALLOW","rules":[]})),
        )
        .await
        .unwrap();
    let group_id = group["state"]["id"].as_i64().unwrap();
    app.call(
        axum::http::Method::PATCH,
        &format!("/api/admin/user/{}/groups", user.id),
        Some(&admin),
        Some(json!({"add_group_ids":[group_id],"remove_group_ids":[]})),
    )
    .await
    .unwrap();
    app.state.start_background_workers().await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let state = Arc::clone(&app.state);
    let router = app.router.clone();
    let serve = tokio::spawn(async move {
        http_server::run(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
            state,
        )
        .await
    });
    let measured=std::panic::AssertUnwindSafe(async {
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(32)
        .build()
        .unwrap();
    let model = format!("benchmark-0/{}", fixture.models[0].name);
    let protocol = p["protocol"].as_str().unwrap();
    let case = p["case"].as_str().unwrap();
    let cancel = case == "client-cancel";
    let error = case == "upstream-error";
    let stream = case == "success-stream" || cancel;
    let initial = cyder_database::credit_account::WalletRepository::get(&fixture.database, user.id)
        .await
        .unwrap()
        .amounts()
        .available();
    let preparation_ns = preparation.elapsed().as_nanos();
    let mut samples = vec![];
    let mut phase_reports = vec![];
    let mut count = 0usize;
    for (phase, n) in if job.check() {
        vec![("sample", 1)]
    } else {
        vec![("warmup", 100), ("sample", 1000)]
    } {
        let requests = (0..n)
            .map(|_| {
                request(
                    protocol,
                    &base,
                    &model,
                    &user.keys[0].secret,
                    stream,
                    &client,
                )
            })
            .collect::<Vec<_>>();
        let began = Instant::now();
        let mut phase_samples =
            futures::stream::iter(requests.into_iter().enumerate().map(|(index, request)| {
                operation(
                    job,scenario,&client, request, protocol, stream, cancel, error, index, phase, round,
                )
            }))
            .buffer_unordered(p["concurrency"].as_u64().unwrap() as usize)
            .collect::<Vec<_>>()
            .await;
        let phase_ns = began.elapsed().as_nanos();
        count += n;
        let drain = Instant::now();
        let runtime = loop {
            app.state.flush_request_records().await;
            let actual = rows(&fixture.database, "SELECT CAST(count(*) AS TEXT) AS value FROM request_record")[0].parse::<usize>().unwrap();
            let runtime = app.call(axum::http::Method::GET, "/api/admin/request-evidence/runtime", Some(&admin), None).await.unwrap();
            let inserted = runtime["inserted"].as_u64().unwrap() as usize;
            let gaps = runtime["gap_total"].as_u64().unwrap() as usize;
            // Cancelled/streaming requests can submit their terminal after the client has finished.
            if actual == inserted && inserted + gaps == count {
                assert_persistence_outcomes(&runtime, count, actual);
                break runtime;
            }
            assert!(drain.elapsed() < Duration::from_secs(30), "terminal drain deadline");
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        phase_reports.push(json!({"phase":phase,"operations":n,"elapsed_ns":phase_ns,"operations_per_second":n as f64*1e9/phase_ns as f64,"persistence_drain_ns":drain.elapsed().as_nanos(),"evidence_runtime":runtime}));
        samples.append(&mut phase_samples);
    }
    let committed_ids: std::collections::HashSet<_> = rows(&fixture.database, "SELECT request_id AS value FROM request_record").into_iter().collect();
    let unpersisted_ids: Vec<String> = vec![];
    let mut terminals = vec![];
    for sample in &mut samples {
        let request_id = sample["request_id"].as_str().unwrap().to_owned();
        if !committed_ids.contains(&request_id) {
            panic!("accepted upstream request is missing terminal evidence: {request_id}");
        }
        sample["persistence"] = json!({"status":"committed"});
        let terminal = load_terminal(&fixture.database, sample["request_id"].as_str().unwrap())
            .await
            .unwrap();
        let v = terminal.input();
        if terminals.is_empty(){save(job.output.join(format!("round-{round}-first-terminal.json")),&serde_json::to_value(terminal.input()).unwrap());}
        assert_eq!(v.record.user_id.get(), user.id);
        assert_eq!(v.record.api_key_id.get(), user.keys[0].id);
        assert!(v.tools.is_empty());
        assert_eq!(
            serde_json::to_value(v.record.status).unwrap(),
            if cancel {
                "CANCELLED"
            } else if error {
                "ERROR"
            } else {
                "SUCCESS"
            }
        );
        assert_eq!(v.data.primary_amount_picos.get(), 700);
        assert_eq!(v.data.primary_wallet_amount_picos.get(), 700);
        assert_eq!(terminal.cost_debit_picos(), Some(-700));
        if !cancel && !error {
            assert_eq!(v.data.primary_input_tokens.get(), 10);
            assert_eq!(v.data.primary_output_tokens.get(), 20);
        }
        assert_eq!(v.artifacts.len(), 4);
        assert!(v.artifacts.iter().all(
            |a| a.object_state == cyder_domain::request_evidence::ArtifactObjectState::Present
        ));
        for artifact in &v.artifacts {
            assert!(artifact.failure_code.is_none());
            if !cancel {
                assert!(artifact.partial_reason.is_none());
            }
        }
        terminals.push(json!({"request_id":v.record.request_id,"record_id":v.record.record_id,"status":v.record.status,"amount_picos":v.data.primary_amount_picos,"wallet_amount_picos":v.data.primary_wallet_amount_picos,"usage_flags":v.data.primary_usage_flags,"artifacts":v.artifacts}));
    }
    let committed = terminals.len();
    assert_eq!(committed, committed_ids.len());
    assert_eq!(committed + unpersisted_ids.len(), count);
    assert_persistence_outcomes(&phase_reports.last().unwrap()["evidence_runtime"], count, committed);
    fixture.verify_counts(committed, 0, committed);
    let balance = cyder_database::credit_account::WalletRepository::get(&fixture.database, user.id)
        .await
        .unwrap()
        .amounts()
        .available();
    assert_eq!(initial - balance, committed as i64 * 700);
    // Reading one full saved body exercises the ordinary integrity-checked reader outside timing.
    let id = terminals.first().expect("at least one committed terminal")["request_id"].as_str().unwrap();
    let body = client
        .get(format!(
            "{base}/api/admin/request-records/{id}/artifacts/downstream-response/content"
        ))
        .bearer_auth(&admin)
        .header("origin", "http://127.0.0.1:29528")
        .header("x-cyder-auth", "1")
        .send()
        .await
        .unwrap();
    assert_eq!(body.status().as_u16(), 200);
    let retained = body.bytes().await.unwrap();
    assert!(!retained.is_empty());
    let backend = app.state.runtime_state_backend_operator_status().await;
    let result = json!({"round":round,"preparation_ns":preparation_ns,"fixture":fixture.manifest(),"latency_scope":"HTTP client response includes confirmed terminal commit for success; cancellation/error outcomes reconciled after flush","samples":samples,"summary":summary(&samples,"operation"),"phases":phase_reports,"runtime_backend":backend,"authorization":{"group_id":group_id.to_string(),"default_action":"ALLOW","user_id":user.id.to_string()},"oracles":{"attempted_requests":count,"request_count":committed,"tools":0,"request_debits":committed,"persistence_failures":unpersisted_ids.len(),"unpersisted_request_ids":unpersisted_ids,"balance_delta_picos":initial-balance,"terminal_rows":terminals,"saved_body_read_bytes":retained.len(),"ownership":true,"unique_debit":true,"artifacts_present":true},"shutdown":{"graceful":true,"unfinished":0}});
    result
    }).catch_unwind().await;
    app.state.notify_external_shutdown();
    let report = serve.await.unwrap();
    assert_eq!(report.unfinished, 0);
    assert_eq!(report.accept_errors, 0);
    app.close().await;
    let performance = retain_performance(job, round);
    let redis_cleanup = if p["admission"] == "redis" {
        let pool = bb8::Pool::builder()
            .max_size(2)
            .build(
                bb8_redis::RedisConnectionManager::new(
                    std::env::var("CYDER_TEST_REDIS_URL").unwrap(),
                )
                .unwrap(),
            )
            .await
            .unwrap();
        super::wallet::cleanup_redis(Some((
            pool,
            cyder_api::config::CONFIG
                .redis
                .as_ref()
                .unwrap()
                .key_prefix
                .clone(),
        )))
        .await
    } else {
        json!({"backend":"memory"})
    };
    fixture.close().await;
    match measured {
        Ok(mut result) => {
            result["performance_log"] = performance;
            result["redis_cleanup"] = redis_cleanup;
            result
        }
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

// A successful benchmark must retain every accepted request and its one debit.
fn assert_persistence_outcomes(runtime: &Value, attempts: usize, committed: usize) {
    assert_eq!(runtime["lifecycle"], "OPEN");
    assert_eq!(runtime["accepting"], true);
    assert_eq!(runtime["inserted"].as_u64().unwrap() as usize, committed);
    assert_eq!(runtime["enqueued"], runtime["inserted"]);
    let gaps = runtime["gap_total"].as_u64().unwrap() as usize;
    assert_eq!(
        gaps, 0,
        "accepted requests must not lose terminal persistence"
    );
    assert_eq!(committed + gaps, attempts);
    assert_eq!(runtime["degraded"], gaps > 0);
    assert_eq!(
        runtime["gaps_by_reason"]["admission_timeout"]
            .as_u64()
            .unwrap() as usize,
        gaps
    );
    for (reason, value) in runtime["gaps_by_reason"].as_object().unwrap() {
        if reason != "admission_timeout" {
            assert_eq!(value.as_u64(), Some(0), "unexpected Evidence gap: {reason}");
        }
    }
    for field in [
        "queue_depth",
        "buffered_bytes",
        "admission_waiters",
        "in_flight",
        "finalizations_active",
        "already_persisted",
        "conflicts",
        "retry_exhausted",
        "permanent_failures",
        "worker_panics",
    ] {
        assert_eq!(
            runtime[field].as_u64(),
            Some(0),
            "unexpected Evidence state: {field}"
        );
    }
    assert!(
        runtime["queue_high_water"].as_u64().unwrap()
            <= runtime["queue_capacity"].as_u64().unwrap()
    );
    assert!(
        runtime["buffered_bytes_high_water"].as_u64().unwrap()
            <= runtime["max_buffered_bytes"].as_u64().unwrap()
    );
}

pub async fn run(job: &Job) -> Result<Value, String> {
    let s3 = if job.scenarios[0].parameters["store"] == "s3" {
        let fixture =
            FixedMinioFixture::create(tokio::runtime::Handle::current(), "benchmark".into()).await;
        let path = std::env::var_os("CYDER_CONFIG_PATH").unwrap();
        let mut config: Value = serde_yaml::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        config["request_artifact"]["backend"] = json!({"type":"S3","endpoint_url":std::env::var("CYDER_S3_CONFORMANCE_ENDPOINT").unwrap(),"region":"us-east-1","bucket":fixture.bucket_name(),"key_prefix":"benchmark","access_key_id":std::env::var("CYDER_S3_CONFORMANCE_ACCESS_KEY_ID").unwrap(),"secret_access_key":std::env::var("CYDER_S3_CONFORMANCE_SECRET_ACCESS_KEY").unwrap()});
        std::fs::write(path, serde_yaml::to_string(&config).unwrap()).unwrap();
        Some(fixture)
    } else {
        None
    };
    let result=std::panic::AssertUnwindSafe(async {
        let mut completed=vec![];
        for scenario in &job.scenarios {
            begin_scenario(job,&completed,scenario);
            let p=&scenario.parameters;let mock=mock(p["case"]=="upstream-error",p["case"]=="client-cancel");
            let finite_bytes=mock.finite.len();let stream_bytes:usize=mock.chunks.iter().map(Bytes::len).sum();
            let listener=tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();let address=listener.local_addr().unwrap();
            let (stop,stopped)=tokio::sync::oneshot::channel();
            let upstream=tokio::spawn(async move{axum::serve(listener,Router::new().route("/v1/chat/completions",post(generate)).with_state(mock)).with_graceful_shutdown(async{let _=stopped.await;}).await.unwrap()});
            let mut rounds=vec![];for round in 0..if job.check(){1}else{3}{rounds.push(run_round(job,scenario,round,address).await);
                if let Some(fixture)=&s3{fixture.clear().await;}else{
                    let config:Value=serde_yaml::from_slice(&std::fs::read(std::env::var_os("CYDER_CONFIG_PATH").unwrap()).unwrap()).unwrap();
                    let root=std::path::PathBuf::from(config["request_artifact"]["backend"]["root"].as_str().unwrap());
                    let data=std::path::PathBuf::from(std::env::var_os("CYDER_DATA_DIR").unwrap());
                    assert!(root.is_absolute()&&root.starts_with(data.parent().unwrap()));
                    if root.exists(){std::fs::remove_dir_all(root).unwrap();}
                }
}
            stop.send(()).unwrap();upstream.await.unwrap();
            completed.push(json!({"id":scenario.id,"status":"completed","rounds":rounds,"parameters":p,"upstream":{"wire":"OPENAI","local_mock":true,"response_text_bytes":65536,"content_chunks":32,"finite_wire_bytes":finite_bytes,"stream_wire_bytes":stream_bytes,"cancel_tail_pacing_ms":if p["case"]=="client-cancel"{50}else{0}},"unavailable":{"database_process_memory":null,"allocation_count":null,"sql_count":null,"queue_ns":null}}));
            save(job.output.join("results.json"),&json!({"scenarios":completed}));
        }
        json!({"scenarios":completed})
    }).catch_unwind().await;
    if let Some(fixture) = s3 {
        fixture.cleanup().await;
    }
    match result {
        Ok(value) => Ok(value),
        Err(payload) => std::panic::resume_unwind(payload),
    }
}
