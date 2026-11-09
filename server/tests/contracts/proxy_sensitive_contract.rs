//! Production-router V6 fixture. This integration binary owns its CONFIG,
//! database, Local Artifact root and actual loopback upstream; no shared DB,
//! test-only router or socket skip is used. All sensitive values are synthetic.
#![cfg(unix)]

use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{PasswordHasher, SaltString},
};
use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{State, connect_info::ConnectInfo},
    http::{Method, Request, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use cyder_api::{
    config::CONFIG,
    controller::create_application_router,
    ingress::client_identity::ClientIdentityResolver,
    service::{
        app_state::{AppState, create_app_state},
        secret_encryption::{SecretDomain, SecretEncryptionService, SensitiveSecret},
    },
};
use cyder_database::{
    DatabaseIoConfig,
    api_key::ApiKeyIssuance,
    runtime::DatabaseRuntime,
    startup::StartupDatabaseConnection,
    user::{CreateUserKeyInput, UserKeyRepository},
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
};
use cyder_domain::{
    channel::{ChannelApiId, ChannelConfig, ChannelType, GenerationApiPolicy, KnownApiRootConfig},
    credit::{AccountCurrency, ManagerAmountMicros},
    id::IdGenerator,
    sensitive_content::{ExactRuleDraft, PolicyDraft, Replacement, RuleAction},
};
use diesel::{
    Connection, QueryableByName, RunQueryDsl,
    connection::SimpleConnection,
    sql_types::{BigInt, Nullable, Text},
};
use futures::StreamExt;
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    net::SocketAddr,
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};
use tower::ServiceExt;

const ADMIN_PASSWORD: &str = "synthetic sensitive test admin password 123";
const USER_PASSWORD: &str = "synthetic sensitive test user password 456";
const KEY_ONE: &str = "cyder-sensitive-synthetic-key-one";
const KEY_TWO: &str = "cyder-sensitive-synthetic-key-two";
const MODEL: &str = "guard-provider/guard-chat";
const MAX_BODY: usize = 2 * 1024 * 1024;

#[path = "sensitive_content_proxy/diagnostics.rs"]
mod diagnostics;
#[path = "sensitive_content_proxy/matrix.rs"]
mod matrix;
#[path = "sensitive_content_proxy/model_access.rs"]
mod model_access;
#[path = "sensitive_content_proxy/wallet.rs"]
mod wallet;

#[derive(Clone, Default)]
struct Upstream {
    requests: Arc<Mutex<Vec<(String, Bytes)>>>,
    reply: Arc<Mutex<Reply>>,
    responses: Arc<Mutex<Vec<Bytes>>>,
}
#[derive(Clone, Default)]
enum Reply {
    #[default]
    Ordinary,
    Echo,
    Json(Value),
    Sse(Vec<Bytes>),
    Controlled(Arc<Mutex<Option<tokio::sync::mpsc::Receiver<Bytes>>>>),
}
async fn upstream(State(state): State<Upstream>, uri: Uri, body: Bytes) -> Response {
    let request: Value = serde_json::from_slice(&body).unwrap();
    state
        .requests
        .lock()
        .unwrap()
        .push((uri.path().to_owned(), body));
    let reply = state.reply.lock().unwrap().clone();
    if let Reply::Controlled(receiver) = reply {
        let receiver = receiver.lock().unwrap().take().unwrap();
        let response_index = {
            let mut responses = state.responses.lock().unwrap();
            responses.push(Bytes::new());
            responses.len() - 1
        };
        let responses = Arc::clone(&state.responses);
        return Response::builder()
            .header(header::CONTENT_TYPE, "text/event-stream")
            .body(Body::from_stream(futures::stream::unfold(
                (receiver, responses),
                move |(mut receiver, responses)| async move {
                    let chunk = receiver.recv().await?;
                    {
                        let mut captured = responses.lock().unwrap();
                        let mut raw = captured[response_index].to_vec();
                        raw.extend_from_slice(&chunk);
                        captured[response_index] = Bytes::from(raw);
                    }
                    Some((Ok::<_, std::io::Error>(chunk), (receiver, responses)))
                },
            )))
            .unwrap();
    }
    if let Reply::Sse(chunks) = reply {
        let raw = Bytes::from(
            chunks
                .iter()
                .flat_map(|chunk| chunk.iter().copied())
                .collect::<Vec<_>>(),
        );
        state.responses.lock().unwrap().push(raw);
        return Response::builder()
            .header(header::CONTENT_TYPE, "text/event-stream")
            .body(Body::from_stream(futures::stream::iter(
                chunks.into_iter().map(Ok::<_, std::io::Error>),
            )))
            .unwrap();
    }
    let text = if matches!(reply, Reply::Echo) {
        request["messages"][0]["content"].as_str().unwrap_or("ok")
    } else {
        "ok"
    };
    let value = if let Reply::Json(value) = reply {
        value
    } else if uri.path().ends_with("/embeddings") {
        json!({"object":"list","data":[{"object":"embedding","index":0,"embedding":[0.25]}],"model":"upstream-synthetic","usage":{"prompt_tokens":3,"total_tokens":3}})
    } else {
        json!({"id":"synthetic-response","object":"chat.completion","created":1,"model":"upstream-synthetic","choices":[{"index":0,"message":{"role":"assistant","content":text},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}})
    };
    let bytes = Bytes::from(serde_json::to_vec(&value).unwrap());
    state.responses.lock().unwrap().push(bytes.clone());
    ([(header::CONTENT_TYPE, "application/json")], bytes).into_response()
}
fn request(
    method: Method,
    path: &str,
    access: Option<&str>,
    body: Option<Value>,
    label: Option<&str>,
) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, "http://127.0.0.1:29529")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-auth", "1");
    if let Some(access) = access {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {access}"));
    }
    if let Some(label) = label {
        builder = builder.header("x-client-request-id", label);
    }
    let body = if let Some(body) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(body.to_string())
    } else {
        Body::empty()
    };
    let mut request = builder.body(body).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32101))));
    request
}
async fn send(router: &Router, request: Request<Body>) -> (StatusCode, Value, Bytes) {
    let response = tokio::time::timeout(Duration::from_secs(20), router.clone().oneshot(request))
        .await
        .unwrap()
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), MAX_BODY).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        bytes,
    )
}
async fn manager(router: &Router, method: Method, path: &str, access: &str, body: Value) -> Value {
    let (status, value, _) = send(
        router,
        request(method, path, Some(access), Some(body), None),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{path}: {value}");
    value["data"].clone()
}
fn verifier() -> String {
    let argon = Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(65_536, 3, 4, Some(32)).unwrap(),
    );
    argon
        .hash_password(
            USER_PASSWORD.as_bytes(),
            &SaltString::encode_b64(b"sensitive-v6salt").unwrap(),
        )
        .unwrap()
        .to_string()
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn escaped(text: &str) -> String {
    text.replace('\'', "''")
}
fn seed_provider(
    connection: &mut diesel::SqliteConnection,
    id: i64,
    key: &str,
    base: &str,
    secrets: &SecretEncryptionService,
) {
    let config = ChannelConfig::Openai(KnownApiRootConfig {
        base_url_override: Some(base.into()),
        ..KnownApiRootConfig::default()
    })
    .to_json()
    .unwrap();
    let credential = id + 2;
    let model = id + 10;
    let version = id + 11;
    let secret = SensitiveSecret::new(format!("synthetic-upstream-key-{id}"));
    let envelope = secrets
        .encrypt_current(SecretDomain::ProviderApiKey(credential), &secret)
        .unwrap();
    let hmac = secrets.provider_secret_fingerprint(id, &secret).unwrap();
    // COST_ONLY exercises the active accounting policy without depending on
    // monetary admission. Unknown valuation stays explicit in persisted facts.
    connection.batch_execute(&format!("BEGIN;
      INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES({id},{pv},'{key}','Synthetic Provider {id}',0,1,1);
      INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json)
        VALUES({pv},{id},TRUE,'QUEUE',1,'OPENAI','{config}');
      INSERT INTO provider_credential(id,provider_id,description,key_mask,revision,secret_ciphertext,secret_nonce,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form)
        VALUES({credential},{id},'synthetic','syntheti…test',1,X'{cipher}',X'{nonce}','{fp}','{hmac}',TRUE,1,1,'API_KEY');
      INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES({model},{id},{version},'guard-chat',0,1,1);
      INSERT INTO model_version_capability(model_version_id,capability) VALUES({version},'CONVERSATION'),({version},'EMBEDDING');
      INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
        VALUES({version},{model},{id},'guard-chat','upstream-synthetic',TRUE,TRUE,1);
      INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
        VALUES({cp},{model},'CONVERSATION',{cpv},0,1,1),({ep},{model},'EMBEDDING',{epv},0,1,1);
      INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at)
        VALUES({cpv},{cp},{model},'COST_ONLY',NULL,1),({epv},{ep},{model},'COST_ONLY',NULL,1);
      COMMIT;",
      pv=id+1,config=escaped(&config),cipher=hex(envelope.ciphertext()),nonce=hex(envelope.nonce()),
      fp=envelope.key_fingerprint().as_str(),hmac=hmac.as_str(),cp=id+30,cpv=id+31,ep=id+40,epv=id+41)).unwrap();
}
fn exact(original: &str, target: &str, action: RuleAction) -> ExactRuleDraft {
    ExactRuleDraft {
        id: None,
        enabled: true,
        action,
        original: original.into(),
        replacement: Replacement::Custom {
            text: target.into(),
        },
    }
}
fn policy(rules: Vec<ExactRuleDraft>) -> PolicyDraft {
    PolicyDraft {
        exact_rules: rules,
        ..PolicyDraft::default()
    }
}
async fn save_policy(router: &Router, access: &str, revision: &mut i64, policy: PolicyDraft) {
    let data = manager(
        router,
        Method::PUT,
        "/api/me/sensitive-content",
        access,
        json!({"expected_revision":*revision,"draft_policy":policy}),
    )
    .await;
    *revision += 1;
    assert_eq!(data["revision"], *revision);
}
fn conversation(model: &str, text: &str) -> Value {
    json!({"model":model,"messages":[{"role":"user","content":text}]})
}

fn sse(mut value: Value) -> Bytes {
    if value["object"] == "chat.completion.chunk" {
        value["created"] = json!(1);
        if value["usage"]["prompt_tokens"].is_number() {
            value["usage"]["prompt_tokens_details"] = json!({"cached_tokens":0});
        }
    }
    Bytes::from(format!("data: {value}\n\n"))
}
fn stream_text(text: &str, finish: bool) -> Bytes {
    sse(
        json!({"id":"synthetic-stream","object":"chat.completion.chunk","model":"upstream-synthetic","choices":[{"index":0,"delta":{"content":text},"finish_reason":if finish {Some("stop")} else {None}}]}),
    )
}
fn sse_values(bytes: &[u8]) -> Vec<Value> {
    std::str::from_utf8(bytes)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .filter_map(|data| serde_json::from_str(data).ok())
        .collect()
}
async fn assert_stream_artifacts(
    router: &Router,
    state: &AppState,
    db: &str,
    root: &Path,
    capture: &Upstream,
    label: &str,
    body: Value,
) -> Bytes {
    assert_stream_artifacts_on(
        router,
        state,
        db,
        root,
        capture,
        label,
        "/ai/chat/completions",
        body,
    )
    .await
}
async fn assert_stream_artifacts_on(
    router: &Router,
    state: &AppState,
    db: &str,
    root: &Path,
    capture: &Upstream,
    label: &str,
    path: &str,
    body: Value,
) -> Bytes {
    let (status, _, bytes) = send(
        router,
        request(Method::POST, path, Some(KEY_ONE), Some(body), Some(label)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    if label.starts_with("gemini-eof-") {
        let calls = capture.requests.lock().unwrap();
        assert!(
            calls.last().unwrap().0.contains(":streamGenerateContent"),
            "{label}: {:?}",
            calls.last().unwrap()
        );
    }
    let (record, rows) = wait_artifacts(state, db, label).await;
    let mut connection = diesel::SqliteConnection::establish(db).unwrap();
    for (direction, quantity) in [("INPUT", 3), ("OUTPUT", 2)] {
        let observations=diesel::sql_query(format!("SELECT COUNT(*) AS value FROM request_record_data d,json_each(d.billing_json,'$.usage') u WHERE d.request_record_id={} AND json_extract(u.value,'$.measure')='TOKEN' AND json_extract(u.value,'$.direction')='{direction}' AND CAST(json_extract(u.value,'$.quantity') AS TEXT)='{quantity}' AND json_extract(u.value,'$.source') IN ('PROVIDER_REPORTED','GATEWAY_OBSERVED')",record.record_id))
            .get_result::<CountRow>(&mut connection).unwrap().value;
        assert!(
            observations > 0,
            "{label}: raw upstream {direction} usage changed"
        );
    }
    assert_eq!(
        record.status,
        "SUCCESS",
        "{label}: {}",
        String::from_utf8_lossy(&bytes)
    );
    let response_artifact = rows
        .iter()
        .find(|row| row.artifact_kind == "DOWNSTREAM_RESPONSE")
        .unwrap();
    assert_eq!(response_artifact.object_state, "PRESENT");
    assert_eq!(
        response_artifact.partial_reason, None,
        "{label}: {response_artifact:?}"
    );
    assert_eq!(
        response_artifact.failure_code, None,
        "{label}: {response_artifact:?}"
    );
    assert_eq!(
        artifact_bytes(root, &rows, "UPSTREAM_REQUEST"),
        capture.requests.lock().unwrap().last().unwrap().1.as_ref()
    );
    assert_eq!(
        artifact_bytes(root, &rows, "UPSTREAM_RESPONSE"),
        capture.responses.lock().unwrap().last().unwrap().as_ref()
    );
    assert_eq!(
        artifact_bytes(root, &rows, "DOWNSTREAM_RESPONSE"),
        bytes.as_ref()
    );
    bytes
}

#[derive(Debug, QueryableByName)]
struct ArtifactRow {
    #[diesel(sql_type=Text)]
    artifact_kind: String,
    #[diesel(sql_type=Text)]
    request_id: String,
    #[diesel(sql_type=Text)]
    object_state: String,
    #[diesel(sql_type=Nullable<Text>)]
    partial_reason: Option<String>,
    #[diesel(sql_type=Nullable<Text>)]
    failure_code: Option<String>,
}
#[derive(QueryableByName)]
struct RecordRow {
    #[diesel(sql_type=BigInt)]
    record_id: i64,
    #[diesel(sql_type=Text)]
    request_id: String,
    #[diesel(sql_type=Text)]
    upstream_outcome: String,
    #[diesel(sql_type=Text)]
    status: String,
    #[diesel(sql_type=Text)]
    terminal_stage: String,
}
#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
async fn wait_artifacts(state: &AppState, db: &str, label: &str) -> (RecordRow, Vec<ArtifactRow>) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        // A terminal SSE frame ends the browser Body before the worker's
        // ordered Artifact/Evidence drain finishes. Flush every registered
        // finalization and wait for that request, without masking a gap.
        state.flush_request_records().await;
        let mut connection = diesel::SqliteConnection::establish(db).unwrap();
        let count = diesel::sql_query(format!(
            "SELECT COUNT(*) AS value FROM request_record WHERE client_request_id='{}'",
            escaped(label)
        ))
        .get_result::<CountRow>(&mut connection)
        .unwrap()
        .value;
        if count == 1 {
            return artifacts(db, label);
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "V6 terminal request {label} never persisted"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
fn artifacts(db: &str, label: &str) -> (RecordRow, Vec<ArtifactRow>) {
    let mut connection = diesel::SqliteConnection::establish(db).unwrap();
    let record=diesel::sql_query(format!("SELECT r.record_id,r.request_id,r.status,json_extract(d.detail_json,'$.terminal_stage') AS terminal_stage,r.upstream_outcome FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id WHERE r.client_request_id='{}'",escaped(label)))
        .get_result::<RecordRow>(&mut connection).unwrap_or_else(|error|panic!("V6 request {label} was not persisted: {error}"));
    let rows = diesel::sql_query(format!(
        "SELECT a.artifact_kind,r.request_id,a.object_state,a.partial_reason,a.failure_code FROM request_artifact a JOIN request_record r ON r.record_id=a.request_record_id WHERE a.request_record_id={}",
        record.record_id
    ))
    .load::<ArtifactRow>(&mut connection)
    .unwrap();
    (record, rows)
}
fn artifact_bytes(root: &Path, rows: &[ArtifactRow], kind: &str) -> Vec<u8> {
    artifact_bytes_with_outcome(root, rows, kind, "COMPLETE")
}
fn artifact_bytes_with_outcome(
    root: &Path,
    rows: &[ArtifactRow],
    kind: &str,
    outcome: &str,
) -> Vec<u8> {
    let artifact = rows.iter().find(|row| row.artifact_kind == kind).unwrap();
    assert!(matches!(outcome, "COMPLETE" | "PARTIAL"));
    assert_eq!(artifact.object_state, "PRESENT", "{kind}: {artifact:?}");
    assert_eq!(artifact.failure_code, None, "{kind}: {artifact:?}");
    assert_eq!(
        artifact.partial_reason.is_none(),
        outcome == "COMPLETE",
        "{kind}: {artifact:?}"
    );
    use cyder_domain::request_evidence::{ArtifactKind, ArtifactObjectKey, RequestRecordId};
    let request = RequestRecordId::parse(&artifact.request_id).unwrap();
    let artifact_kind: ArtifactKind = serde_json::from_value(json!(kind)).unwrap();
    let key = ArtifactObjectKey::for_request(&request, artifact_kind);
    let file = fs::File::open(root.join(key.as_str())).unwrap();
    let mut decoded = Vec::new();
    flate2::read::GzDecoder::new(file)
        .read_to_end(&mut decoded)
        .unwrap();
    decoded
}
async fn assert_pre_dispatch(
    router: &Router,
    state: &AppState,
    db: &str,
    capture: &Upstream,
    label: &str,
    body: Value,
    code: &str,
) {
    let before = capture.requests.lock().unwrap().len();
    let (status, error, _) = send(
        router,
        request(
            Method::POST,
            "/ai/chat/completions",
            Some(KEY_ONE),
            Some(body),
            Some(label),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {error}");
    assert_eq!(error["error"]["code"], code, "{label}: {error}");
    assert_eq!(
        capture.requests.lock().unwrap().len(),
        before,
        "{label}: unexpected upstream request"
    );
    state.flush_request_records().await;
    let (record, rows) = artifacts(db, label);
    assert_eq!(record.status, "ERROR");
    assert_eq!(record.terminal_stage, "PRE_DISPATCH");
    assert_eq!(record.upstream_outcome, "NOT_DISPATCHED");
    assert!(
        rows.iter()
            .all(|row| !row.artifact_kind.starts_with("UPSTREAM_")),
        "{label}: invented upstream Artifact"
    );
    assert!(
        rows.iter()
            .any(|row| row.artifact_kind == "DOWNSTREAM_REQUEST")
    );
    assert!(
        rows.iter()
            .any(|row| row.artifact_kind == "DOWNSTREAM_RESPONSE")
    );
}

#[test]
#[ignore = "exact native contract child; independent CONFIG process"]
fn production_sensitive_content_request_boundary_and_artifacts_child() {
    // This one binary owns CONFIG, so its production scenarios intentionally
    // share one fixture. Debug JSON builders make the aggregate future large;
    // scope its stack to this thread rather than a global RUST_MIN_STACK change.
    std::thread::Builder::new()
        .name("sensitive-content-production-fixture".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .enable_all()
                .build()
                .unwrap()
                .block_on(run_production_fixture())
        })
        .unwrap()
        .join()
        .unwrap();
}

async fn run_production_fixture() {
    let capture = Upstream::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("V6 requires a real owned upstream listener");
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
    let upstream_router = Router::new().fallback(upstream).with_state(capture.clone());
    let upstream_task = tokio::spawn(async move {
        axum::serve(listener, upstream_router)
            .with_graceful_shutdown(async {
                let _ = stop_rx.await;
            })
            .await
            .unwrap();
    });
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    let config_dir = data.join("config");
    let db_dir = data.join("db");
    let artifact_root = root.path().join("artifacts");
    for path in [&data, &config_dir, &db_dir] {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let db_path = db_dir.join("sensitive-content-v6.sqlite");
    let config_path = config_dir.join("config.yaml");
    let db = db_path.to_string_lossy().into_owned();
    fs::write(&config_path,format!("host: 127.0.0.1\nport: 29529\njwt_secret: SENSITIVE_SYNTHETIC_JWT_0123456789_ABCDEFGHIJKLMNOPQRSTUVWXYZ\ndb_url: '{}'\nmax_body_size: {MAX_BODY}\nproxy_request:\n  non_stream_response:\n    decoded_body_limit_bytes: 1048576\n  sse_response:\n    downstream_body_limit_bytes: 1048576\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: '{}'\nsecret_encryption:\n  encryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",db_path.display(),artifact_root.display())).unwrap();
    fs::set_permissions(&config_path, fs::Permissions::from_mode(0o600)).unwrap();
    // CONFIG is process-global; this integration binary intentionally owns a
    // single scenario and never mutates the environment after CONFIG is read.
    unsafe {
        std::env::set_var("CYDER_DATA_DIR", &data);
        std::env::set_var("CYDER_CONFIG_PATH", &config_path);
    }
    cyder_api::logging::init("error");
    let generator = Arc::new(IdGenerator::new(31));
    assert!(
        cyder_api::service::id_generator::install_process_id_generator(Arc::clone(&generator))
            .is_ok()
    );
    drop(StartupDatabaseConnection::establish(&db, Duration::from_secs(5)).unwrap());
    let secrets = SecretEncryptionService::from_config(&CONFIG.secret_encryption);
    let mut seed = diesel::SqliteConnection::establish(&db).unwrap();
    seed_provider(&mut seed, 100, "guard-provider", &base, &secrets);
    seed_provider(&mut seed, 200, "guard-copy", &base, &secrets);
    drop(seed);
    let database = Arc::new(
        DatabaseRuntime::connect(&db, 2, DatabaseIoConfig::default(), Arc::clone(&generator))
            .await
            .unwrap(),
    );
    // Set up local FX before starting owners: this gateway regression must
    // never race or depend on the automatic external ECB refresh path.
    use cyder_database::fx_rate::FxRateRepository as Fx;
    let control = Fx::control(&database).await.unwrap();
    Fx::toggle(
        &database,
        control.pair(),
        false,
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    let control = Fx::control(&database).await.unwrap();
    Fx::manual(
        &database,
        control.pair(),
        cyder_domain::fx::FxFactCandidate::manual(
            cyder_domain::fx::FxRatio::try_new(7, 1).unwrap(),
            None,
        )
        .unwrap(),
        chrono::Utc::now().timestamp_millis(),
    )
    .await
    .unwrap();
    let state = create_app_state(Arc::clone(&database), generator).await;
    state.start_background_workers().await.unwrap();
    let router = create_application_router(
        Arc::clone(&state),
        Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity)),
    )
    .with_state(Arc::clone(&state));
    let (status, admin, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/bootstrap",
            None,
            Some(json!({"password":ADMIN_PASSWORD})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{admin}");
    let admin_access = admin["data"]["access_token"].as_str().unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let user = UserAuthRepository::create_user(
        database.as_ref(),
        CreateAuthenticatedUserInput {
            username: "sensitive_user".into(),
            nickname: "Sensitive V6 User".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: verifier(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: now,
        },
    )
    .await
    .unwrap();
    for (name, secret) in [("first", KEY_ONE), ("second", KEY_TWO)] {
        UserKeyRepository::issue(
            database.as_ref(),
            CreateUserKeyInput {
                user_id: user.user_id,
                name: name.into(),
                description: None,
                is_enabled: true,
                expires_at: None,
                created_at: now,
            },
            &ApiKeyIssuance::new(database.id_generator().generate_id(), secret, None),
        )
        .await
        .unwrap();
    }
    let group = manager(
        &router,
        Method::POST,
        "/api/admin/user-groups",
        admin_access,
        json!({"name":"V6 allowed","default_action":"ALLOW","rules":[]}),
    )
    .await;
    manager(
        &router,
        Method::PATCH,
        &format!("/api/admin/user/{}/groups", user.user_id),
        admin_access,
        json!({"add_group_ids":[group["state"]["id"]],"remove_group_ids":[]}),
    )
    .await;
    let (status, login, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(json!({"username":"sensitive_user","password":USER_PASSWORD})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{login}");
    let access = login["data"]["access_token"].as_str().unwrap();
    let mut revision = 0;
    model_access::verify(
        &router,
        &state,
        &db,
        &capture,
        admin_access,
        access,
        group["state"]["id"].as_i64().unwrap(),
        &mut revision,
    )
    .await;

    // Missing/disabled policy preserves the original generation behavior.
    let original = conversation(MODEL, "synthetic-disabled-secret");
    let (status, response, _) = send(
        &router,
        request(
            Method::POST,
            "/ai/chat/completions",
            Some(KEY_ONE),
            Some(original.clone()),
            Some("disabled"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(capture.requests.lock().unwrap().last().unwrap().1.as_ref(),
        serde_json::to_vec(&json!({"model":"upstream-synthetic","messages":[{"role":"user","content":"synthetic-disabled-secret"}]})).unwrap());

    save_policy(
        &router,
        access,
        &mut revision,
        policy(vec![exact(
            "synthetic-owner-secret",
            "OWNER_TARGET",
            RuleAction::Replace,
        )]),
    )
    .await;
    *capture.reply.lock().unwrap() = Reply::Echo;
    for (i, key) in [KEY_ONE, KEY_TWO].into_iter().enumerate() {
        let label = format!("same-user-{i}");
        let original = conversation(MODEL, "synthetic-owner-secret");
        let original_bytes = serde_json::to_vec(&original).unwrap();
        let (status, response, downstream) = send(
            &router,
            request(
                Method::POST,
                "/ai/chat/completions",
                Some(key),
                Some(original),
                Some(&label),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(
            response["choices"][0]["message"]["content"],
            "synthetic-owner-secret"
        );
        let sent = capture.requests.lock().unwrap().last().unwrap().1.clone();
        assert_eq!(
            serde_json::from_slice::<Value>(&sent).unwrap()["messages"][0]["content"],
            "OWNER_TARGET"
        );
        state.flush_request_records().await;
        let (record, rows) = artifacts(&db, &label);
        assert_eq!(record.status, "SUCCESS");
        assert_eq!(record.upstream_outcome, "SUCCEEDED");
        assert_eq!(
            artifact_bytes(&artifact_root, &rows, "DOWNSTREAM_REQUEST"),
            original_bytes
        );
        assert_eq!(
            artifact_bytes(&artifact_root, &rows, "UPSTREAM_REQUEST"),
            sent
        );
        assert_eq!(
            artifact_bytes(&artifact_root, &rows, "DOWNSTREAM_RESPONSE"),
            downstream
        );
        assert_eq!(
            artifact_bytes(&artifact_root, &rows, "UPSTREAM_RESPONSE"),
            capture.responses.lock().unwrap().last().unwrap().as_ref()
        );
    }
    *capture.reply.lock().unwrap() = Reply::Ordinary;

    save_policy(
        &router,
        access,
        &mut revision,
        policy(vec![exact(
            "synthetic-patch-secret",
            "PATCH_TARGET",
            RuleAction::Replace,
        )]),
    )
    .await;
    manager(&router,Method::POST,"/api/admin/provider/100/request-patches",admin_access,json!({
        "provider_id":100,"request_contract":"CHAT_COMPLETIONS","model_id":null,"suffix":"patchguard","enabled":true,"expose_in_models":true,
        "rules":[{"placement":"BODY","target":"/messages/0/content","operation":"SET","value_json":"synthetic-patch-secret","description":null}]
    })).await;
    let (status, response, _) = send(
        &router,
        request(
            Method::POST,
            "/ai/chat/completions",
            Some(KEY_ONE),
            Some(conversation(
                &format!("{MODEL}-patchguard"),
                "clean user content",
            )),
            Some("patched"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(
        serde_json::from_slice::<Value>(&capture.requests.lock().unwrap().last().unwrap().1)
            .unwrap()["messages"][0]["content"],
        "PATCH_TARGET"
    );
    state.flush_request_records().await;
    let (_, rows) = artifacts(&db, "patched");
    assert_eq!(
        artifact_bytes(&artifact_root, &rows, "UPSTREAM_REQUEST"),
        capture.requests.lock().unwrap().last().unwrap().1
    );
    assert!(
        String::from_utf8(artifact_bytes(&artifact_root, &rows, "DOWNSTREAM_REQUEST"))
            .unwrap()
            .contains("clean user content")
    );

    save_policy(
        &router,
        access,
        &mut revision,
        policy(vec![exact(
            "synthetic-patch-secret",
            "BLOCK_TARGET",
            RuleAction::Block,
        )]),
    )
    .await;
    assert_pre_dispatch(
        &router,
        &state,
        &db,
        &capture,
        "patch-block",
        conversation(&format!("{MODEL}-patchguard"), "clean user content"),
        "SENSITIVE_CONTENT_BLOCKED",
    )
    .await;
    let cases = [
        (
            "block",
            vec![exact(
                "synthetic-block-secret",
                "BLOCK_TARGET",
                RuleAction::Block,
            )],
            "synthetic-block-secret".into(),
            "SENSITIVE_CONTENT_BLOCKED",
        ),
        (
            "cross",
            vec![
                exact("crossing-secret-abc", "LEFT_TARGET", RuleAction::Replace),
                exact("secret-abc-tail", "RIGHT_TARGET", RuleAction::Replace),
            ],
            "crossing-secret-abc-tail".into(),
            "SENSITIVE_CONTENT_RULE_CONFLICT",
        ),
        (
            "collision",
            vec![
                exact("first-synthetic-secret", "SAME_TARGET", RuleAction::Replace),
                exact(
                    "second-synthetic-secret",
                    "SAME_TARGET",
                    RuleAction::Replace,
                ),
            ],
            "first-synthetic-secret second-synthetic-secret".into(),
            "SENSITIVE_CONTENT_REPLACEMENT_COLLISION",
        ),
        (
            "expansion",
            vec![exact(
                "expansion-secret",
                &"X".repeat(256),
                RuleAction::Replace,
            )],
            "expansion-secret".repeat(9000),
            "SENSITIVE_CONTENT_LIMIT_EXCEEDED",
        ),
        (
            "candidate-limit",
            vec![exact(
                "synthetic-count-secret",
                "TARGET_VALUE",
                RuleAction::Replace,
            )],
            "synthetic-count-secret ".repeat(65_537),
            "SENSITIVE_CONTENT_LIMIT_EXCEEDED",
        ),
    ];
    for (label, rules, text, code) in cases {
        save_policy(&router, access, &mut revision, policy(rules)).await;
        assert_pre_dispatch(
            &router,
            &state,
            &db,
            &capture,
            label,
            conversation(MODEL, &text),
            code,
        )
        .await;
    }
    // Provider exclusion binds immutable numeric identity, survives rename,
    // and does not cover a different Provider ID.
    let mut excluded = policy(vec![exact(
        "synthetic-excluded-secret",
        "EXCLUDED_TARGET",
        RuleAction::Block,
    )]);
    excluded.excluded_provider_ids = vec![100];
    save_policy(&router, access, &mut revision, excluded).await;
    for label in ["excluded", "renamed-excluded"] {
        if label == "renamed-excluded" {
            manager(&router,Method::PUT,"/api/admin/provider/100",admin_access,json!({"expected_revision":0,"name":"Renamed Provider","is_enabled":true,
                "credential_selection_mode":"QUEUE","channel_type":"OPENAI","channel_config":ChannelConfig::Openai(KnownApiRootConfig {base_url_override:Some(base.clone()),..KnownApiRootConfig::default()})})).await;
        }
        let (status, response, _) = send(
            &router,
            request(
                Method::POST,
                "/ai/chat/completions",
                Some(KEY_ONE),
                Some(conversation(MODEL, "synthetic-excluded-secret")),
                Some(label),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(
            serde_json::from_slice::<Value>(&capture.requests.lock().unwrap().last().unwrap().1)
                .unwrap()["messages"][0]["content"],
            "synthetic-excluded-secret"
        );
    }
    assert_pre_dispatch(
        &router,
        &state,
        &db,
        &capture,
        "other-provider",
        conversation("guard-copy/guard-chat", "synthetic-excluded-secret"),
        "SENSITIVE_CONTENT_BLOCKED",
    )
    .await;
    let new_provider = manager(&router, Method::POST, "/api/admin/provider", admin_access,
        json!({"name":"Synthetic Provider 100","provider_key":"guard-new","is_enabled":true,
            "credential_selection_mode":"QUEUE","channel_type":"OPENAI",
            "channel_config":ChannelConfig::Openai(KnownApiRootConfig {base_url_override:Some(base.clone()),..KnownApiRootConfig::default()})})).await;
    let new_provider_id = new_provider["id"].as_i64().unwrap();
    assert_ne!(new_provider_id, 100);
    manager(
        &router,
        Method::POST,
        &format!("/api/admin/provider/{new_provider_id}/credentials"),
        admin_access,
        json!({"api_key":"synthetic-new-provider-key","description":"synthetic"}),
    )
    .await;
    manager(&router, Method::POST, "/api/admin/model", admin_access,
        json!({"provider_id":new_provider_id,"public_name":"guard-chat","upstream_model_name":"upstream-synthetic",
            "capabilities":["CONVERSATION"],"is_enabled":true,"direct_access_enabled":true,
            "billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"COST_ONLY","rate_card_id":null}]})).await;
    assert_pre_dispatch(
        &router,
        &state,
        &db,
        &capture,
        "new-provider-old-name",
        conversation("guard-new/guard-chat", "synthetic-excluded-secret"),
        "SENSITIVE_CONTENT_BLOCKED",
    )
    .await;
    // Utility operations retain their independent execution path.
    let (status, response, _) = send(
        &router,
        request(
            Method::POST,
            "/ai/openai/embeddings",
            Some(KEY_ONE),
            Some(json!({"model":"guard-copy/guard-chat","input":"synthetic-excluded-secret"})),
            Some("utility"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    let sent = capture.requests.lock().unwrap().last().unwrap().clone();
    assert!(sent.0.ends_with("/embeddings"));
    assert_eq!(
        serde_json::from_slice::<Value>(&sent.1).unwrap()["input"],
        "synthetic-excluded-secret"
    );
    state.flush_request_records().await;
    let (_, rows) = artifacts(&db, "utility");
    assert_eq!(
        artifact_bytes(&artifact_root, &rows, "UPSTREAM_REQUEST"),
        sent.1
    );

    // Request-to-response closure, including same-wire streams and guarded
    // errors after headers. Raw upstream Artifact always keeps the marker.
    save_policy(
        &router,
        access,
        &mut revision,
        policy(vec![exact(
            "synthetic-stream-secret",
            "TARGET_VALUE",
            RuleAction::Replace,
        )]),
    )
    .await;
    // Freeze the upstream family to Chat Completions, so the other three
    // public families exercise the production conversion and final exits.
    manager(&router,Method::PUT,"/api/admin/provider/100",admin_access,json!({"expected_revision":1,"name":"Renamed Provider","is_enabled":true,
        "credential_selection_mode":"QUEUE","channel_type":"OPENAI","channel_config":ChannelConfig::Openai(KnownApiRootConfig {
            base_url_override:Some(base.clone()),generation_api_policy:GenerationApiPolicy::try_new(ChannelType::Openai,ChannelApiId::ChatCompletions,[ChannelApiId::Responses]).unwrap(),..KnownApiRootConfig::default()})})).await;
    for family in 0..4 {
        let (path, mut request_body) = match family {
            0 => (
                "/ai/chat/completions".to_owned(),
                conversation(MODEL, "synthetic-stream-secret"),
            ),
            1 => (
                "/ai/responses".to_owned(),
                json!({"model":MODEL,"input":"synthetic-stream-secret"}),
            ),
            2 => (
                "/ai/anthropic/messages".to_owned(),
                json!({"model":MODEL,"messages":[{"role":"user","content":"synthetic-stream-secret"}],"max_tokens":128}),
            ),
            _ => (
                format!("/ai/gemini/models/{MODEL}:generateContent"),
                json!({"contents":[{"role":"user","parts":[{"text":"synthetic-stream-secret"}]}],"generationConfig":{"maxOutputTokens":128}}),
            ),
        };
        *capture.reply.lock().unwrap() = Reply::Echo;
        let label = format!("non-stream-family-{family}");
        let (status, response, bytes) = send(
            &router,
            request(
                Method::POST,
                &path,
                Some(KEY_ONE),
                Some(request_body.clone()),
                Some(&label),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{family}: {response}");
        let text = match family {
            0 => &response["choices"][0]["message"]["content"],
            1 => &response["output"][0]["content"][0]["text"],
            2 => &response["content"][0]["text"],
            _ => &response["candidates"][0]["content"]["parts"][0]["text"],
        };
        assert_eq!(text, "synthetic-stream-secret", "{response}");
        state.flush_request_records().await;
        let (_, rows) = artifacts(&db, &label);
        assert_eq!(
            artifact_bytes(&artifact_root, &rows, "UPSTREAM_RESPONSE"),
            capture.responses.lock().unwrap().last().unwrap().as_ref()
        );
        assert_eq!(
            artifact_bytes(&artifact_root, &rows, "DOWNSTREAM_RESPONSE"),
            bytes.as_ref()
        );
        *capture.reply.lock().unwrap() = Reply::Sse(vec![
            stream_text("TARGET_", false),
            stream_text("VALUE", false),
            sse(
                json!({"id":"synthetic-stream","object":"chat.completion.chunk","model":"upstream-synthetic","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}),
            ),
            Bytes::from_static(b"data: [DONE]\n\n"),
        ]);
        let stream_path = if family == 3 {
            path.replace(":generateContent", ":streamGenerateContent?alt=sse")
        } else {
            request_body["stream"] = json!(true);
            path.clone()
        };
        let label = format!("stream-family-{family}");
        let bytes = assert_stream_artifacts_on(
            &router,
            &state,
            &db,
            &artifact_root,
            &capture,
            &label,
            &stream_path,
            request_body,
        )
        .await;
        let mut text = String::new();
        let mut completed = false;
        for value in sse_values(&bytes) {
            match family {
                0 => {
                    text.push_str(
                        value["choices"][0]["delta"]["content"]
                            .as_str()
                            .unwrap_or(""),
                    );
                }
                1 => {
                    if value["type"] == "response.output_text.delta" {
                        text.push_str(value["delta"].as_str().unwrap());
                    }
                    if value["type"] == "response.completed" {
                        assert_eq!(
                            value["response"]["output"][0]["content"][0]["text"],
                            "synthetic-stream-secret"
                        );
                        completed = true;
                    }
                }
                2 => {
                    text.push_str(value["delta"]["text"].as_str().unwrap_or(""));
                    if value["type"] == "message_stop" {
                        completed = true;
                    }
                }
                _ => {
                    text.push_str(
                        value["candidates"][0]["content"]["parts"][0]["text"]
                            .as_str()
                            .unwrap_or(""),
                    );
                    if value["candidates"][0]["finishReason"] == "STOP" {
                        completed = true;
                    }
                }
            }
        }
        assert_eq!(
            text,
            "synthetic-stream-secret",
            "family {family}: {}",
            String::from_utf8_lossy(&bytes)
        );
        if family == 0 {
            completed = String::from_utf8_lossy(&bytes).ends_with("data: [DONE]\n\n");
        }
        assert!(
            completed,
            "family {family}: {}",
            String::from_utf8_lossy(&bytes)
        );
    }
    *capture.reply.lock().unwrap() = Reply::Sse(vec![
        stream_text("TARGET_", false),
        stream_text("VALUE", false),
        sse(
            json!({"id":"synthetic-stream","object":"chat.completion.chunk","model":"upstream-synthetic","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}),
        ),
        Bytes::from_static(b"data: [DONE]\n\n"),
    ]);
    let mut body = conversation(MODEL, "synthetic-stream-secret");
    body["stream"] = json!(true);
    let bytes = assert_stream_artifacts(
        &router,
        &state,
        &db,
        &artifact_root,
        &capture,
        "stream-text",
        body.clone(),
    )
    .await;
    let text = sse_values(&bytes)
        .iter()
        .filter_map(|v| v["choices"][0]["delta"]["content"].as_str())
        .collect::<String>();
    assert_eq!(text, "synthetic-stream-secret");
    assert!(
        std::str::from_utf8(&bytes)
            .unwrap()
            .ends_with("data: [DONE]\n\n")
    );
    let tool_event = |index: u64, arguments: &str, start: bool| {
        let mut function = json!({"arguments":arguments});
        if start {
            function["name"] = json!("TARGET_VALUE");
        }
        let mut tool = json!({"index":index,"function":function});
        if start {
            tool["id"] = json!(format!("call-{index}"));
            tool["type"] = json!("function");
        }
        sse(
            json!({"id":"synthetic-stream","object":"chat.completion.chunk","model":"upstream-synthetic","choices":[{"index":0,"delta":{"tool_calls":[tool]},"finish_reason":null}]}),
        )
    };
    *capture.reply.lock().unwrap() = Reply::Sse(vec![
        tool_event(0, "{\"TARGET_VALUE\":\"TARGET_", true),
        tool_event(1, "{\"secret\":\"TARGET_", true),
        tool_event(0, "VALUE\"}", false),
        tool_event(1, "VALUE\"}", false),
        sse(
            json!({"id":"synthetic-stream","object":"chat.completion.chunk","model":"upstream-synthetic","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}),
        ),
        Bytes::from_static(b"data: [DONE]\n\n"),
    ]);
    let bytes = assert_stream_artifacts(
        &router,
        &state,
        &db,
        &artifact_root,
        &capture,
        "stream-tools",
        body.clone(),
    )
    .await;
    let mut arguments = [String::new(), String::new()];
    for value in sse_values(&bytes) {
        if let Some(tools) = value["choices"][0]["delta"]["tool_calls"].as_array() {
            for tool in tools {
                if let Some(name) = tool["function"]["name"].as_str() {
                    assert_eq!(name, "TARGET_VALUE");
                }
                if let Some(text) = tool["function"]["arguments"].as_str() {
                    arguments[tool["index"].as_u64().unwrap() as usize].push_str(text);
                }
            }
        }
    }
    assert_eq!(
        serde_json::from_str::<Value>(&arguments[0]).unwrap(),
        json!({"TARGET_VALUE":"synthetic-stream-secret"})
    );
    assert_eq!(
        serde_json::from_str::<Value>(&arguments[1]).unwrap(),
        json!({"secret":"synthetic-stream-secret"})
    );
    *capture.reply.lock().unwrap() = Reply::Json(
        json!({"id":"synthetic-response","object":"chat.completion","created":1,"model":"upstream-synthetic",
        "choices":[{"index":0,"message":{"role":"assistant","content":null,"tool_calls":[{"id":"synthetic-call","type":"function","function":{"name":"synthetic_tool","arguments":"{invalid-json"}}]},"finish_reason":"tool_calls"}],
        "usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}),
    );
    let (status, error, bytes) = send(
        &router,
        request(
            Method::POST,
            "/ai/chat/completions",
            Some(KEY_ONE),
            Some(conversation(MODEL, "synthetic-stream-secret")),
            Some("invalid-upstream-tool"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{error}");
    assert_eq!(error["error"]["code"], "upstream_response_error");
    state.flush_request_records().await;
    let (_, rows) = artifacts(&db, "invalid-upstream-tool");
    assert_eq!(
        artifact_bytes(&artifact_root, &rows, "UPSTREAM_RESPONSE"),
        capture.responses.lock().unwrap().last().unwrap().as_ref()
    );
    assert_eq!(
        artifact_bytes(&artifact_root, &rows, "DOWNSTREAM_RESPONSE"),
        bytes.as_ref()
    );
    *capture.reply.lock().unwrap() = Reply::Sse(vec![
        tool_event(0, "{\"secret\":\"TARGET_", true),
        sse(
            json!({"id":"synthetic-stream","object":"chat.completion.chunk","model":"upstream-synthetic","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}),
        ),
        Bytes::from_static(b"data: [DONE]\n\n"),
    ]);
    let (status, _, bytes) = send(
        &router,
        request(
            Method::POST,
            "/ai/chat/completions",
            Some(KEY_ONE),
            Some(body),
            Some("invalid-stream-tool"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        sse_values(&bytes).iter().any(|v| v.get("error").is_some()),
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    assert!(!String::from_utf8_lossy(&bytes).contains("synthetic-stream-secret"));
    let (_, rows) = wait_artifacts(&state, &db, "invalid-stream-tool").await;
    assert_eq!(
        artifact_bytes(&artifact_root, &rows, "DOWNSTREAM_RESPONSE"),
        bytes.as_ref()
    );
    // Gemini ends at normal EOF. A complete marker must restore before the
    // synthesized downstream terminal; a truncated marker remains ordinary.
    let ordinary = "ok TARGET_ TARGET_changed UNUSED_TARGET";
    *capture.reply.lock().unwrap() = Reply::Json(
        json!({"id":"synthetic-response","object":"chat.completion","created":1,"model":"upstream-synthetic",
        "choices":[{"index":0,"message":{"role":"assistant","content":ordinary},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}),
    );
    let (status, value, bytes) = send(
        &router,
        request(
            Method::POST,
            "/ai/chat/completions",
            Some(KEY_ONE),
            Some(conversation(MODEL, "synthetic-stream-secret")),
            Some("unknown-response-markers"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(value["choices"][0]["message"]["content"], ordinary);
    let (record, rows) = wait_artifacts(&state, &db, "unknown-response-markers").await;
    assert_eq!(record.status, "SUCCESS");
    assert_eq!(
        artifact_bytes(&artifact_root, &rows, "DOWNSTREAM_RESPONSE"),
        bytes.as_ref()
    );
    assert_eq!(
        artifact_bytes(&artifact_root, &rows, "UPSTREAM_RESPONSE"),
        capture.responses.lock().unwrap().last().unwrap().as_ref()
    );
    let gemini_provider=manager(&router,Method::POST,"/api/admin/provider",admin_access,json!({
        "name":"Synthetic Gemini EOF","provider_key":"gemini-eof","is_enabled":true,
        "credential_selection_mode":"QUEUE","channel_type":"GEMINI",
        "channel_config":ChannelConfig::Gemini(KnownApiRootConfig {base_url_override:Some(base.clone()),
            generation_api_policy:GenerationApiPolicy::try_new(ChannelType::Gemini,ChannelApiId::GenerateContent,[ChannelApiId::OpenaiChat]).unwrap(),
            ..KnownApiRootConfig::for_channel(ChannelType::Gemini)})
    })).await;
    let gemini_id = gemini_provider["id"].as_i64().unwrap();
    manager(
        &router,
        Method::POST,
        &format!("/api/admin/provider/{gemini_id}/credentials"),
        admin_access,
        json!({"api_key":"synthetic-gemini-eof-key","description":"synthetic"}),
    )
    .await;
    manager(&router,Method::POST,"/api/admin/model",admin_access,json!({
        "provider_id":gemini_id,"public_name":"eof-chat","upstream_model_name":"upstream-synthetic","capabilities":["CONVERSATION"],
        "is_enabled":true,"direct_access_enabled":true,"billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"COST_ONLY","rate_card_id":null}]
    })).await;
    for complete in [true, false] {
        let mut chunks = vec![sse(
            json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":"TARGET_"}]}}],"modelVersion":"upstream-synthetic"}),
        )];
        chunks.push(sse(json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":if complete {"VALUE"} else {""}}]},"finishReason":"STOP"}],
            "usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":2,"totalTokenCount":5,"cachedContentTokenCount":0,
                "promptTokensDetails":[{"modality":"TEXT","tokenCount":3}],"candidatesTokensDetails":[{"modality":"TEXT","tokenCount":2}]},"modelVersion":"upstream-synthetic"})));
        *capture.reply.lock().unwrap() = Reply::Sse(chunks);
        let mut request_body = conversation("gemini-eof/eof-chat", "synthetic-stream-secret");
        request_body["stream"] = json!(true);
        let label = if complete {
            "gemini-eof-complete"
        } else {
            "gemini-eof-prefix"
        };
        let bytes = assert_stream_artifacts(
            &router,
            &state,
            &db,
            &artifact_root,
            &capture,
            label,
            request_body,
        )
        .await;
        let text = sse_values(&bytes)
            .iter()
            .filter_map(|v| v["choices"][0]["delta"]["content"].as_str())
            .collect::<String>();
        assert_eq!(
            text,
            if complete {
                "synthetic-stream-secret"
            } else {
                "TARGET_"
            },
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        assert_eq!(
            String::from_utf8_lossy(&bytes)
                .matches("data: [DONE]")
                .count(),
            1
        );
        assert!(String::from_utf8_lossy(&bytes).ends_with("data: [DONE]\n\n"));
    }
    // Publication while an actual HTTP response is open cannot replace its
    // request-local map. Then drop a second Body with a withheld prefix.
    for disconnect in [false, true] {
        save_policy(
            &router,
            access,
            &mut revision,
            policy(vec![exact(
                "synthetic-stream-secret",
                "TARGET_VALUE",
                RuleAction::Replace,
            )]),
        )
        .await;
        let (chunks, receiver) = tokio::sync::mpsc::channel(8);
        *capture.reply.lock().unwrap() = Reply::Controlled(Arc::new(Mutex::new(Some(receiver))));
        chunks
            .send(stream_text("safe TARGET_", false))
            .await
            .unwrap();
        let label = if disconnect {
            "stream-disconnect"
        } else {
            "stream-publish"
        };
        let mut request_body = conversation(MODEL, "synthetic-stream-secret");
        request_body["stream"] = json!(true);
        let response = router
            .clone()
            .oneshot(request(
                Method::POST,
                "/ai/chat/completions",
                Some(KEY_ONE),
                Some(request_body),
                Some(label),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let mut downstream = response.into_body().into_data_stream();
        let first = tokio::time::timeout(Duration::from_secs(5), downstream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(
            sse_values(&first)
                .iter()
                .any(|v| v["choices"][0]["delta"]["content"] == "safe ")
        );
        if disconnect {
            drop(downstream);
            drop(chunks);
            let (record, rows) = wait_artifacts(&state, &db, label).await;
            assert_eq!(record.status, "CANCELLED");
            assert_eq!(
                artifact_bytes_with_outcome(
                    &artifact_root,
                    &rows,
                    "DOWNSTREAM_RESPONSE",
                    "PARTIAL"
                ),
                first.as_ref()
            );
            assert_eq!(
                artifact_bytes_with_outcome(&artifact_root, &rows, "UPSTREAM_RESPONSE", "PARTIAL"),
                capture.responses.lock().unwrap().last().unwrap().as_ref()
            );
        } else {
            save_policy(
                &router,
                access,
                &mut revision,
                policy(vec![exact(
                    "different-synthetic-secret",
                    "TARGET_VALUE",
                    RuleAction::Replace,
                )]),
            )
            .await;
            chunks.send(stream_text("VALUE", false)).await.unwrap();
            chunks.send(stream_text("", true)).await.unwrap();
            chunks
                .send(Bytes::from_static(b"data: [DONE]\n\n"))
                .await
                .unwrap();
            drop(chunks);
            let mut actual = first.to_vec();
            while let Some(chunk) = tokio::time::timeout(Duration::from_secs(5), downstream.next())
                .await
                .unwrap()
            {
                actual.extend_from_slice(&chunk.unwrap());
            }
            let text = sse_values(&actual)
                .iter()
                .filter_map(|v| v["choices"][0]["delta"]["content"].as_str())
                .collect::<String>();
            assert_eq!(text, "safe synthetic-stream-secret");
            let (record, rows) = wait_artifacts(&state, &db, label).await;
            assert_eq!(record.status, "SUCCESS");
            assert_eq!(
                artifact_bytes(&artifact_root, &rows, "DOWNSTREAM_RESPONSE"),
                actual
            );
            assert_eq!(
                artifact_bytes(&artifact_root, &rows, "UPSTREAM_RESPONSE"),
                capture.responses.lock().unwrap().last().unwrap().as_ref()
            );
        }
    }
    // Actual serialized response caps include JSON escaping. A small marker
    // response expands beyond 1 MiB; the stream uses its existing error exit.
    let quoted = "\"".repeat(128);
    save_policy(
        &router,
        access,
        &mut revision,
        policy(vec![exact(&quoted, "TARGET_VALUE", RuleAction::Replace)]),
    )
    .await;
    let markers = "TARGET_VALUE".repeat(5000);
    *capture.reply.lock().unwrap() = Reply::Json(
        json!({"id":"synthetic-response","object":"chat.completion","created":1,"model":"upstream-synthetic",
        "choices":[{"index":0,"message":{"role":"assistant","content":markers},"finish_reason":"stop"}],"usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5}}),
    );
    let (status, error, bytes) = send(
        &router,
        request(
            Method::POST,
            "/ai/chat/completions",
            Some(KEY_ONE),
            Some(conversation(MODEL, &quoted)),
            Some("response-expansion"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["error"]["code"], "SENSITIVE_CONTENT_LIMIT_EXCEEDED");
    let (record, rows) = wait_artifacts(&state, &db, "response-expansion").await;
    assert_eq!(record.upstream_outcome, "SUCCEEDED");
    assert_eq!(
        artifact_bytes(&artifact_root, &rows, "UPSTREAM_RESPONSE"),
        capture.responses.lock().unwrap().last().unwrap().as_ref()
    );
    assert_eq!(
        artifact_bytes(&artifact_root, &rows, "DOWNSTREAM_RESPONSE"),
        bytes.as_ref()
    );
    *capture.reply.lock().unwrap() = Reply::Sse(vec![
        stream_text(&markers, false),
        stream_text("", true),
        Bytes::from_static(b"data: [DONE]\n\n"),
    ]);
    let mut request_body = conversation(MODEL, &quoted);
    request_body["stream"] = json!(true);
    let (status, _, bytes) = send(
        &router,
        request(
            Method::POST,
            "/ai/chat/completions",
            Some(KEY_ONE),
            Some(request_body),
            Some("stream-response-expansion"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        sse_values(&bytes)
            .iter()
            .any(|v| v["error"]["code"] == "SENSITIVE_CONTENT_LIMIT_EXCEEDED"),
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let (_, rows) = wait_artifacts(&state, &db, "stream-response-expansion").await;
    assert_eq!(
        artifact_bytes(&artifact_root, &rows, "DOWNSTREAM_RESPONSE"),
        bytes.as_ref()
    );
    assert!(bytes.len() < 1024);
    // Sensitive content retains rule-hit summaries only, with safe fields.
    use cyder_database::sensitive_content::SensitiveSummaryRepository;
    for (label, expected, restorations) in [
        ("same-user-0", "EVALUATED", 1),
        ("same-user-1", "EVALUATED", 1),
        ("patch-block", "BLOCKED", 0),
        ("block", "BLOCKED", 0),
        ("cross", "FAILED", 0),
        ("collision", "FAILED", 0),
        ("expansion", "FAILED", 0),
        ("candidate-limit", "FAILED", 0),
        ("stream-family-1", "EVALUATED", 1),
        ("stream-tools", "EVALUATED", 2),
        ("invalid-upstream-tool", "FAILED", 0),
        ("invalid-stream-tool", "FAILED", 0),
        ("unknown-response-markers", "EVALUATED", 0),
        ("gemini-eof-complete", "EVALUATED", 1),
        ("gemini-eof-prefix", "EVALUATED", 0),
        ("stream-publish", "EVALUATED", 1),
        ("stream-disconnect", "CANCELLED", 0),
        ("response-expansion", "FAILED", 0),
        ("stream-response-expansion", "FAILED", 0),
    ] {
        let (record, _) = artifacts(&db, label);
        let summary =
            SensitiveSummaryRepository::load_by_request_id(&database, record.request_id.clone())
                .await
                .unwrap()
                .unwrap();
        let safe = serde_json::to_value(&summary).unwrap();
        assert_eq!(safe["status"], expected, "{label}: {safe}");
        assert_eq!(summary.input().user_id, user.user_id);
        assert_eq!(
            summary.input().restorations,
            restorations,
            "{label}: {safe}"
        );
        assert!(summary.canonical_payload().unwrap().len() <= 65536);
        assert!(!safe.to_string().contains("synthetic-"));
        assert!(!safe.to_string().contains("TARGET_VALUE"));
    }
    for label in ["disabled", "excluded", "renamed-excluded", "utility"] {
        let (record, _) = artifacts(&db, label);
        assert!(
            SensitiveSummaryRepository::load_by_request_id(&database, record.request_id)
                .await
                .unwrap()
                .is_none(),
            "{label} must not produce an empty rule-hit summary"
        );
    }
    let (owned, _) = artifacts(&db, "same-user-0");
    let summary =
        SensitiveSummaryRepository::load_by_request_id(&database, owned.request_id.clone())
            .await
            .unwrap()
            .unwrap();
    let frozen = serde_json::to_value(&summary).unwrap();
    // Removing the current words cannot alter their historical rule IDs.
    save_policy(&router, access, &mut revision, PolicyDraft::default()).await;
    for (path, token) in [
        (
            format!("/api/me/request-records/{}", owned.request_id),
            access,
        ),
        (
            format!("/api/admin/request-records/{}", owned.request_id),
            admin_access,
        ),
    ] {
        let (status, value, _) = send(
            &router,
            request(Method::GET, &path, Some(token), None, None),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{path}: {value}");
        assert_eq!(value["data"]["sensitive_content"], frozen);
    }
    let other = UserAuthRepository::create_user(
        &database,
        CreateAuthenticatedUserInput {
            username: "sensitive_other".into(),
            nickname: "Synthetic Other".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier: verifier(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: now,
        },
    )
    .await
    .unwrap();
    assert_ne!(other.user_id, user.user_id);
    let (status, login, _) = send(
        &router,
        request(
            Method::POST,
            "/api/auth/login/password",
            None,
            Some(json!({"username":"sensitive_other","password":USER_PASSWORD})),
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{login}");
    let other_access = login["data"]["access_token"].as_str().unwrap();
    let (status, _, _) = send(
        &router,
        request(
            Method::GET,
            &format!("/api/me/request-records/{}", owned.request_id),
            Some(other_access),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = send(
        &router,
        request(
            Method::GET,
            &format!("/api/admin/request-records/{}", owned.request_id),
            Some(access),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Seed retained history lacking this optional adjunct. Its primary graph
    // stays immutable; the personal API represents absence explicitly.
    let (legacy, _) = artifacts(&db, "disabled");
    diesel::SqliteConnection::establish(&db)
        .unwrap()
        .batch_execute(&format!(
            "DELETE FROM request_sensitive_content_summary WHERE request_record_id={}",
            legacy.record_id
        ))
        .unwrap();
    let (status, value, _) = send(
        &router,
        request(
            Method::GET,
            &format!("/api/me/request-records/{}", legacy.request_id),
            Some(access),
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert!(value["data"]["sensitive_content"].is_null());
    Box::pin(matrix::verify(
        &router,
        &state,
        &database,
        &db,
        &artifact_root,
        &capture,
        &base,
        admin_access,
        access,
        &mut revision,
        user.user_id,
    ))
    .await;
    Box::pin(wallet::verify(
        &router,
        &state,
        &database,
        &db,
        &artifact_root,
        &capture,
        admin_access,
        access,
        &mut revision,
        user.user_id,
    ))
    .await;
    Box::pin(diagnostics::verify(
        &router,
        &state,
        &database,
        &db,
        &capture,
        admin_access,
        access,
        &mut revision,
        user.user_id,
    ))
    .await;
    state.notify_external_shutdown();
    state.shutdown_persistence().await;
    stop_tx.send(()).unwrap();
    upstream_task.await.unwrap();
}

#[test]
fn production_sensitive_content_request_boundary_and_artifacts() {
    crate::native_http::run_child(
        "proxy_sensitive_contract::production_sensitive_content_request_boundary_and_artifacts_child",
    );
}
