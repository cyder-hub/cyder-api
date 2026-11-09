#![cfg(unix)]

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt as _,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use cyder_database::{
    DatabaseIoConfig,
    api_key::{ApiKeyIssuance, generate_api_key_secret},
    runtime::DatabaseRuntime,
    startup::StartupDatabaseConnection,
    user::{CreateUserKeyInput, UserKeyRepository},
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    id::IdGenerator,
};

const BINARY: &str = env!("CARGO_BIN_EXE_cyder-api");
const TEST_JWT_SECRET: &str = "PROCESS_JWT_SECRET_0123456789_ABCDEFGHIJ";
const TEST_ENCRYPTION_KEY: &str =
    "1123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const TEST_REQUEST_BODY_CANARY: &str = "REQUEST_BODY_MUST_NOT_BE_LOGGED";
const TEST_URL_CANARY: &str = "URL_MUST_NOT_BE_LOGGED";
const TEST_OBJECT_KEY_CANARY: &str = "OBJECT_KEY_MUST_NOT_BE_LOGGED";
const FIXTURE_PASSWORD_VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$bmF0aXZlLXRlc3Qtc2FsdA$ETyl98CcwkAYt4F1haz4yUN5NUBFwgb56FGx4dpdKmQ";
const STARTUP_WATCHDOG: Duration = Duration::from_secs(30);
const EXIT_WATCHDOG: Duration = Duration::from_secs(30);

unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
}

struct ProcessFixture {
    child: Child,
    output: Arc<Mutex<Vec<String>>>,
    lines: mpsc::Receiver<String>,
    readers: Vec<thread::JoinHandle<()>>,
}

impl ProcessFixture {
    fn spawn(root: &Path, data_dir: &Path, config_path: &Path) -> Self {
        let mut child = Command::new(BINARY)
            .arg("serve")
            .current_dir(root)
            .env_clear()
            .env("CYDER_DATA_DIR", data_dir)
            .env("CYDER_CONFIG_PATH", config_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("cyder-api process should spawn");
        let stdout = child.stdout.take().expect("stdout should be piped");
        let stderr = child.stderr.take().expect("stderr should be piped");
        let output = Arc::new(Mutex::new(Vec::<String>::new()));
        let (sender, lines) = mpsc::channel();
        let readers = vec![
            spawn_reader(stdout, Arc::clone(&output), sender.clone()),
            spawn_reader(stderr, Arc::clone(&output), sender),
        ];
        Self {
            child,
            output,
            lines,
            readers,
        }
    }

    fn wait_for_log(&self, needle: &str, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            if self
                .output
                .lock()
                .expect("process output mutex should not be poisoned")
                .iter()
                .any(|line| line.contains(needle))
            {
                return;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(remaining)
                .unwrap_or_else(|_| panic!("server did not emit {needle}: {}", self.output_text()));
            if line.contains(needle) {
                return;
            }
        }
    }

    fn wait_for_log_count(&self, needle: &str, expected: usize, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            if self
                .output
                .lock()
                .expect("process output mutex should not be poisoned")
                .iter()
                .filter(|line| line.contains(needle))
                .count()
                >= expected
            {
                return;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            self.lines.recv_timeout(remaining).unwrap_or_else(|_| {
                panic!(
                    "server did not emit {expected} copies of {needle}: {}",
                    self.output_text()
                )
            });
        }
    }

    fn signal(&self, signal: i32) {
        let result = unsafe { kill(self.child.id() as i32, signal) };
        assert_eq!(result, 0, "signal {signal} should be delivered");
    }

    fn finish(&mut self, started_at: Instant, timeout: Duration) -> (ExitStatus, Duration, String) {
        let deadline = Instant::now() + timeout;
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("child status should query") {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "server did not exit before watchdog: {}",
                self.output_text()
            );
            thread::sleep(Duration::from_millis(10));
        };
        let elapsed = started_at.elapsed();
        self.join_readers();
        (status, elapsed, self.output_text())
    }

    fn join_readers(&mut self) {
        for reader in self.readers.drain(..) {
            reader.join().expect("process output reader should join");
        }
    }

    fn output_text(&self) -> String {
        self.output
            .lock()
            .expect("process output mutex should not be poisoned")
            .join("\n")
    }
}

impl Drop for ProcessFixture {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
        self.join_readers();
    }
}

#[test]
fn sigterm_after_structured_startup_stops_accept_and_exits_zero() {
    assert_idle_signal_shutdown(15, "SIGTERM");
}

#[test]
fn sigint_after_structured_startup_stops_accept_and_exits_zero() {
    assert_idle_signal_shutdown(2, "SIGINT");
}

#[test]
fn native_serve_probes_eight_tasks_and_shutdown_need_no_retired_sql() {
    let root = tempfile::tempdir().unwrap();
    let port = reserve_port();
    let paths = prepare_process_paths(root.path(), "native-probes");
    write_process_config(
        &paths.config,
        process_config(port, &paths.database, &paths.artifact_root, 0, 1, 30),
    );
    let mut process = ProcessFixture::spawn(root.path(), &paths.data, &paths.config);
    process.wait_for_log("event=startup.server_started", STARTUP_WATCHDOG);
    for path in ["/api/health", "/api/ready"] {
        let mut socket = TcpStream::connect(("127.0.0.1", port)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        socket
            .write_all(
                format!(
                    "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .unwrap();
        let mut response = String::new();
        socket
            .take(64 * 1024)
            .read_to_string(&mut response)
            .unwrap();
        assert!(response.starts_with("HTTP/1.1 200"), "{path}: {response}");
    }
    assert_eight_live_tasks(port);
    let started = Instant::now();
    process.signal(15);
    let (status, _, output) = process.finish(started, EXIT_WATCHDOG);
    assert_eq!(status.code(), Some(0), "{output}");
    for retired in [
        "no such table",
        "does not exist",
        "operation_audit_stage",
        "operations_notification_",
    ] {
        assert!(!output.contains(retired), "{retired}: {output}");
    }
    assert_no_secret_canary(&output, &[]);
    use diesel::{Connection, QueryableByName, RunQueryDsl, sql_types::Text};
    #[derive(QueryableByName)]
    struct Row {
        #[diesel(sql_type=Text)]
        value: String,
    }
    let mut c = diesel::SqliteConnection::establish(paths.database.to_str().unwrap()).unwrap();
    let marker = diesel::sql_query(
        "SELECT json_array(count(*),max(version)) AS value FROM __diesel_schema_migrations",
    )
    .get_result::<Row>(&mut c)
    .unwrap();
    assert_eq!(marker.value, "[1,\"20261106000000\"]");
    let tables=diesel::sql_query("SELECT CAST(count(*) AS TEXT) AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name<>'__diesel_schema_migrations'").get_result::<Row>(&mut c).unwrap();
    assert_eq!(tables.value, "43");
}

#[test]
fn partial_proxy_body_second_signal_forces_and_third_signal_is_audited_once() {
    let root = tempfile::tempdir().expect("process fixture root should create");
    let port = reserve_port();
    let paths = prepare_process_paths(root.path(), "force");
    let api_key = seed_api_key(&paths.database);
    write_process_config(
        &paths.config,
        process_config(port, &paths.database, &paths.artifact_root, 5, 1, 30),
    );
    let mut process = ProcessFixture::spawn(root.path(), &paths.data, &paths.config);
    process.wait_for_log("event=startup.server_started", STARTUP_WATCHDOG);
    let mut partial_request = open_partial_proxy_request(port, &api_key);

    let started_at = Instant::now();
    process.signal(15);
    process.wait_for_log("event=shutdown.started", Duration::from_secs(5));
    process.wait_for_log("phase=REQUEST_GRACE", Duration::from_secs(5));
    wait_for_listener_closed(port, Duration::from_secs(5));
    assert!(
        process.child.try_wait().unwrap().is_none(),
        "partial Body must keep the first-signal request grace active"
    );

    let second_signal_at = Instant::now();
    process.signal(2);
    process.wait_for_log("event=shutdown.escalated", Duration::from_secs(5));
    let escalation_elapsed = second_signal_at.elapsed();
    process.signal(15);
    process.wait_for_log_count(
        "event=startup.shutdown_signal_received",
        3,
        Duration::from_secs(5),
    );
    let (status, elapsed, output) = process.finish(started_at, EXIT_WATCHDOG);

    partial_request
        .set_read_timeout(Some(Duration::from_secs(1)))
        .expect("partial request read timeout should set");
    let mut terminal = [0_u8; 1];
    assert!(
        matches!(partial_request.read(&mut terminal), Ok(0) | Err(_)),
        "force phase must close the accepted partial-body connection"
    );
    assert_eq!(status.code(), Some(0), "{output}");
    assert!(elapsed < EXIT_WATCHDOG, "force shutdown exceeded watchdog");
    assert!(
        escalation_elapsed < Duration::from_secs(1),
        "second signal must enter FORCE_CANCEL immediately: {escalation_elapsed:?}"
    );
    assert!(output.contains("reason=repeated_external_signal"));
    assert!(output.contains("phase=FORCE_CANCEL"));
    assert_eq!(output.matches("event=shutdown.escalated").count(), 1);
    assert!(
        output
            .matches("event=startup.shutdown_signal_received")
            .count()
            >= 3
    );
    assert!(output.contains("phase=PERSISTENCE_DRAIN"));
    assert!(output.contains("phase=WORKER_DEPENDENCY_STOP"));
    assert!(output.contains("event=startup.server_shutdown_complete"));
    assert_log_has_safe_order(
        &output,
        &[
            "phase=DRAINING",
            "phase=FORCE_CANCEL",
            "phase=PERSISTENCE_DRAIN",
            "phase=EXIT",
        ],
    );
    assert_no_secret_canary(&output, &[&api_key]);
}

struct ProcessPaths {
    data: std::path::PathBuf,
    artifact_root: std::path::PathBuf,
    database: std::path::PathBuf,
    config: std::path::PathBuf,
}

fn assert_idle_signal_shutdown(signal: i32, signal_name: &str) {
    let root = tempfile::tempdir().expect("process fixture root should create");
    let port = reserve_port();
    let paths = prepare_process_paths(root.path(), signal_name);
    write_process_config(
        &paths.config,
        process_config(port, &paths.database, &paths.artifact_root, 0, 1, 30),
    );
    let mut process = ProcessFixture::spawn(root.path(), &paths.data, &paths.config);
    process.wait_for_log("event=startup.server_started", STARTUP_WATCHDOG);

    assert_eight_live_tasks(port);
    let started_at = Instant::now();
    process.signal(signal);
    process.wait_for_log("event=shutdown.started", Duration::from_secs(5));
    wait_for_listener_closed(port, Duration::from_secs(5));
    let (status, elapsed, output) = process.finish(started_at, EXIT_WATCHDOG);

    assert_eq!(status.code(), Some(0), "{signal_name}: {output}");
    assert!(elapsed < EXIT_WATCHDOG, "{signal_name}: {elapsed:?}");
    assert!(output.contains("event=startup.shutdown_signal_received"));
    assert!(output.contains("event=shutdown.started"));
    assert!(output.contains("cause=external_signal"));
    assert!(output.contains("phase=DRAINING"));
    assert!(output.contains("phase=PERSISTENCE_DRAIN"));
    assert!(output.contains("phase=WORKER_DEPENDENCY_STOP"));
    assert!(output.contains("phase=EXIT"));
    assert!(output.contains("event=startup.http_server_stopped"));
    assert!(output.contains("event=startup.server_shutdown_complete"));
    assert_log_has_safe_order(
        &output,
        &["phase=periodic_workers", "phase=database_runtime"],
    );
    assert_log_has_safe_order(&output, &["phase=DRAINING", "phase=EXIT"]);
    assert_no_secret_canary(&output, &[]);
}

fn assert_eight_live_tasks(port: u16) {
    let mut socket = TcpStream::connect(("127.0.0.1", port)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    socket.write_all(format!("GET /metrics HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: text/plain\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
    let mut text = String::new();
    socket.take(128 * 1024).read_to_string(&mut text).unwrap();
    assert!(text.starts_with("HTTP/1.1 200"));
    let states: Vec<_> = text
        .lines()
        .filter(|line| line.starts_with("cyder_api_supervised_task_state{"))
        .collect();
    assert_eq!(states.len(), 8);
    for task in [
        "request_evidence_persistence",
        "request_artifact_writer",
        "request_artifact_reconciler",
        "catalog_memory_cache_cleanup",
        "fx_rate_refresh",
        "credit_replenishment",
        "manager_session_cleanup",
        "performance_log_writer",
    ] {
        assert_eq!(
            states
                .iter()
                .filter(|line| line.contains(&format!("task_id=\"{task}\"")))
                .count(),
            1,
            "{task}"
        );
    }

    for task in [
        "ops_event_evaluation",
        "ops_notification_delivery",
        "request_evidence_post_commit",
        "credit_runtime_reconciliation",
    ] {
        assert!(!text.contains(&format!("task_id=\"{task}\"")));
    }
}

fn prepare_process_paths(root: &Path, suffix: &str) -> ProcessPaths {
    let data = root.join(format!("data-{suffix}"));
    fs::create_dir_all(&data).expect("data directory should create");
    fs::set_permissions(&data, fs::Permissions::from_mode(0o700))
        .expect("data directory permissions should set");
    let paths = ProcessPaths {
        data,
        artifact_root: root.join(TEST_OBJECT_KEY_CANARY),
        database: root.join(format!("process-{suffix}.sqlite")),
        config: root.join(format!("config-{suffix}.yaml")),
    };
    // Exercise the production worker catalog without contacting the FX service.
    let database_url = paths.database.to_string_lossy();
    drop(StartupDatabaseConnection::establish(&database_url, Duration::from_secs(5)).unwrap());
    use diesel::{Connection, connection::SimpleConnection};
    let mut connection = diesel::SqliteConnection::establish(&database_url).unwrap();
    connection.batch_execute("UPDATE system_setting SET value_json='false' WHERE setting_key='fx.automatic_enabled';").unwrap();
    paths
}

fn reserve_port() -> u16 {
    let reservation = TcpListener::bind("127.0.0.1:0").expect("dynamic port should reserve");
    reservation.local_addr().unwrap().port()
}

fn write_process_config(path: &Path, contents: String) {
    fs::write(path, contents).expect("process config should write");
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
        .expect("process config permissions should set");
}

fn seed_api_key(database_path: &Path) -> String {
    let database_url = database_path.to_string_lossy().into_owned();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("seed runtime should build");
    runtime.block_on(async move {
        let startup = StartupDatabaseConnection::establish(
            &database_url,
            DatabaseIoConfig::default().sqlite_busy_timeout(),
        )
        .expect("seed database migrations should run");
        drop(startup);
        let database = DatabaseRuntime::connect(
            &database_url,
            2,
            DatabaseIoConfig::default(),
            Arc::new(IdGenerator::new(31)),
        )
        .await
        .expect("seed database runtime should connect");
        let user = UserAuthRepository::create_user(
            &database,
            CreateAuthenticatedUserInput {
                username: "process_partial_body_user".to_owned(),
                nickname: "Process Partial Body User".to_owned(),
                currency: AccountCurrency::Cny,
                opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
                password_verifier: FIXTURE_PASSWORD_VERIFIER.to_owned(),
                credential_epoch: "018fa7d8-6a00-7c9a-8f7e-555555555555".to_owned(),
                now_ms: 1_700_000_000_000,
            },
        )
        .await
        .expect("process User should seed");
        let secret = generate_api_key_secret();
        let issuance = ApiKeyIssuance::new(database.id_generator().generate_id(), &secret, None);
        UserKeyRepository::issue(
            &database,
            CreateUserKeyInput {
                user_id: user.user_id,
                name: "process-partial-body-key".to_owned(),
                description: None,
                is_enabled: true,
                expires_at: None,
                created_at: 1_700_000_000_000,
            },
            &issuance,
        )
        .await
        .expect("process API Key should seed under its User");
        let report = database.close_and_drain().await;
        assert!(report.completed, "seed database should close cleanly");
        secret
    })
}

fn open_partial_proxy_request(port: u16, api_key: &str) -> TcpStream {
    let mut stream =
        TcpStream::connect(("127.0.0.1", port)).expect("partial proxy request should connect");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("partial proxy read timeout should set");
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .expect("partial proxy write timeout should set");
    let headers = format!(
        concat!(
            "POST /ai/openai/v1/chat/completions?trace={url_canary} HTTP/1.1\r\n",
            "Host: 127.0.0.1:{port}\r\n",
            "Authorization: Bearer {api_key}\r\n",
            "Content-Type: application/json\r\n",
            "Content-Length: 4096\r\n",
            "Expect: 100-continue\r\n",
            "Connection: keep-alive\r\n\r\n",
        ),
        url_canary = TEST_URL_CANARY,
        port = port,
        api_key = api_key,
    );
    stream
        .write_all(headers.as_bytes())
        .expect("partial proxy headers should write");
    let interim = read_http_head(&mut stream);
    assert!(
        interim.starts_with("HTTP/1.1 100 Continue"),
        "server must begin polling the authenticated request Body: {interim}"
    );
    let partial_body = format!(
        r#"{{"model":"missing-model","messages":[{{"role":"user","content":"{TEST_REQUEST_BODY_CANARY}"}}]"#
    );
    stream
        .write_all(partial_body.as_bytes())
        .expect("partial proxy body should write");
    stream
}

fn read_http_head(stream: &mut TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut byte = [0_u8; 1];
    while !bytes.ends_with(b"\r\n\r\n") {
        let read = stream
            .read(&mut byte)
            .expect("interim HTTP response should read");
        assert_ne!(read, 0, "interim HTTP response must not end early");
        bytes.push(byte[0]);
        assert!(bytes.len() <= 4096, "interim HTTP head must remain bounded");
    }
    String::from_utf8(bytes).expect("interim HTTP response should be UTF-8")
}

fn wait_for_listener_closed(port: u16, timeout: Duration) {
    let deadline = Instant::now() + timeout;
    loop {
        if TcpStream::connect(("127.0.0.1", port)).is_err() {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "listener still accepted new connections after DRAINING"
        );
        thread::yield_now();
    }
}

fn assert_log_has_safe_order(output: &str, events: &[&str]) {
    let mut previous = None;
    for event in events {
        let offset = output
            .find(event)
            .unwrap_or_else(|| panic!("missing ordered event {event}"));
        if let Some(previous) = previous {
            assert!(previous < offset, "event {event} was emitted out of order");
        }
        previous = Some(offset);
    }
}

fn assert_no_secret_canary(output: &str, additional: &[&str]) {
    for secret in [
        TEST_JWT_SECRET,
        TEST_ENCRYPTION_KEY,
        TEST_REQUEST_BODY_CANARY,
        TEST_URL_CANARY,
        TEST_OBJECT_KEY_CANARY,
    ]
    .into_iter()
    .chain(additional.iter().copied())
    {
        assert!(
            !output.contains(secret),
            "process logs leaked a secret canary"
        );
    }
    assert!(!output.contains("Authorization: Bearer"));
}

fn spawn_reader(
    stream: impl Read + Send + 'static,
    output: Arc<Mutex<Vec<String>>>,
    sender: mpsc::Sender<String>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            output
                .lock()
                .expect("process output mutex should not be poisoned")
                .push(line.clone());
            let _ = sender.send(line);
        }
    })
}

fn process_config(
    port: u16,
    database_path: &Path,
    artifact_root: &Path,
    request_grace_seconds: u64,
    force_cancel_grace_seconds: u64,
    total_timeout_seconds: u64,
) -> String {
    format!(
        concat!(
            "host: '127.0.0.1'\n",
            "port: {port}\n",
            "log_level: info\n",
            "prometheus:\n  enabled: true\n",
            "jwt_secret: '{test_jwt_secret}'\n",
            "db_url: '{database}'\n",
            "shutdown:\n",
            "  request_grace_seconds: {request_grace_seconds}\n",
            "  force_cancel_grace_seconds: {force_cancel_grace_seconds}\n",
            "  total_timeout_seconds: {total_timeout_seconds}\n",
            "request_artifact:\n",
            "  backend:\n",
            "    type: LOCAL\n",
            "    root: '{artifact}'\n",
            "secret_encryption:\n",
            "  encryption_key: '{test_encryption_key}'\n",
        ),
        test_jwt_secret = TEST_JWT_SECRET,
        test_encryption_key = TEST_ENCRYPTION_KEY,
        database = database_path.display().to_string().replace('\'', "''"),
        artifact = artifact_root.display().to_string().replace('\'', "''"),
        port = port,
        request_grace_seconds = request_grace_seconds,
        force_cancel_grace_seconds = force_cancel_grace_seconds,
        total_timeout_seconds = total_timeout_seconds,
    )
}
