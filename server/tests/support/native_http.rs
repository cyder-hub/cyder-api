use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};

use rand::Rng as _;
fn synthetic_secret() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill(&mut bytes);
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
pub fn password() -> String {
    let path = std::path::PathBuf::from(
        std::env::var_os("CYDER_DATA_DIR").expect("native HTTP child paths"),
    )
    .join("config/test_credentials.yaml");
    let value: serde_yaml::Value =
        serde_yaml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    value["password"].as_str().unwrap().into()
}

/// Configure the child before Rust's test runtime and CONFIG LazyLock exist.
pub fn run_child(case: &str) {
    let root = tempfile::tempdir().unwrap();
    let data = root.path().join("data");
    for path in [&data, &data.join("config"), &data.join("db")] {
        fs::create_dir_all(path).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let selected = data.join("config/config.yaml");
    let jwt_root = synthetic_secret();
    let encryption_key = synthetic_secret();
    let credentials = data.join("config/test_credentials.yaml");
    fs::write(
        &credentials,
        format!(
            "password: 'Native HTTP password 123 {}'\n",
            synthetic_secret()
        ),
    )
    .unwrap();
    fs::set_permissions(&credentials, fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(&selected,format!(
        "host: 127.0.0.1\nport: 29528\njwt_secret: '{jwt_root}'\ndb_url: '{}'\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: '{}'\nsecret_encryption:\n  encryption_key: '{encryption_key}'\n",
        data.join("db/test.sqlite").display(),root.path().join("artifacts").display()
    )).unwrap();
    fs::set_permissions(&selected, fs::Permissions::from_mode(0o600)).unwrap();
    let binary = std::env::current_exe().unwrap();
    let mut command = super::process::isolated_command(
        binary.to_str().unwrap(),
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap(),
        &data,
    );
    command
        .env("CYDER_CONFIG_PATH", &selected)
        .args(["--exact", case, "--ignored"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut timed_out = false;
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= deadline {
            timed_out = true;
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let result = child.wait_with_output().unwrap();
    assert!(
        !timed_out
            && result.status.success()
            && String::from_utf8_lossy(&result.stdout)
                .lines()
                .any(|line| line == format!("test {case} ... ok")),
        "native HTTP child {case}: timeout={timed_out}, status={}\n{}\n{}",
        result.status,
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}

use axum::{
    Router,
    body::{Body, to_bytes},
    extract::connect_info::ConnectInfo,
    http::{Method, Request, StatusCode, header},
    response::Response,
};
use cyder_api::{
    config::CONFIG, controller::create_application_router,
    ingress::client_identity::ClientIdentityResolver, service::app_state::AppState,
};
use cyder_database::{
    DatabaseIoConfig, runtime::DatabaseRuntime, startup::StartupDatabaseConnection,
};
use cyder_domain::id::IdGenerator;
use serde_json::Value;
use std::{net::SocketAddr, sync::Arc};
use tower::ServiceExt;

pub async fn application() -> (Arc<DatabaseRuntime>, Arc<AppState>, Router) {
    let data = std::path::PathBuf::from(
        std::env::var_os("CYDER_DATA_DIR").expect("native parent sets private paths"),
    );
    let db_path = data.join("db/test.sqlite");
    let generator = Arc::new(IdGenerator::new(31));
    assert!(
        cyder_api::service::id_generator::install_process_id_generator(Arc::clone(&generator))
            .is_ok(),
        "native HTTP child owns one process ID generator"
    );
    let db_url = db_path.to_string_lossy().into_owned();
    StartupDatabaseConnection::establish(&db_url, Duration::from_secs(5)).unwrap();
    let database = Arc::new(
        DatabaseRuntime::connect(
            &db_url,
            2,
            DatabaseIoConfig::default(),
            Arc::clone(&generator),
        )
        .await
        .unwrap(),
    );
    let app_state = Arc::new(AppState::new(Arc::clone(&database), generator).await);
    let resolver = Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity));
    let router = create_application_router(Arc::clone(&app_state), resolver)
        .with_state(Arc::clone(&app_state));
    (database, app_state, router)
}

pub fn request(
    method: Method,
    path: &str,
    access: Option<&str>,
    body: Option<Value>,
) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, "http://127.0.0.1:29528")
        .header("sec-fetch-site", "same-origin")
        .header("x-cyder-auth", "1");
    if let Some(token) = access {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let body = if let Some(value) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(value.to_string())
    } else {
        Body::empty()
    };
    let mut request = builder.body(body).unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 32100))));
    request
}

pub async fn send(router: &Router, request: Request<Body>) -> (StatusCode, Value, bool) {
    let response: Response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let no_store = response
        .headers()
        .get(header::CACHE_CONTROL)
        .is_some_and(|value| value == "no-store");
    let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json, no_store)
}
