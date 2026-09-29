use std::{
    io::{self, Write},
    net::SocketAddr,
    process::ExitCode,
    sync::Arc,
    time::Duration,
};

use cyder_api::cli::{self, Command};
use cyder_api::config::{CONFIG, load_and_prepare_config};
use cyder_api::controller::{create_application_router, log_anonymous_access_warning};
use cyder_api::ingress::client_identity::ClientIdentityResolver;
use cyder_api::logging::{self, THIRD_PARTY_DEBUG_ENV};
use cyder_api::service::app_state::{ServeOutcome, create_app_state};
use cyder_api::service::http_server;
use cyder_api::service::id_generator::install_process_id_generator;
use cyder_api::service::secret_encryption::{
    ManagerTotpPreparationState, prepare_secrets_before_startup,
};
use cyder_database::startup::StartupDatabaseConnection;
use cyder_database::{DatabaseInitError, runtime::DatabaseRuntime};

struct ShutdownSignals {
    #[cfg(unix)]
    terminate: tokio::signal::unix::Signal,
    #[cfg(unix)]
    interrupt: tokio::signal::unix::Signal,
}

impl ShutdownSignals {
    fn new() -> Self {
        Self {
            #[cfg(unix)]
            terminate: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("failed to install signal handler"),
            #[cfg(unix)]
            interrupt: tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
                .expect("failed to install signal handler"),
        }
    }

    async fn recv(&mut self) {
        #[cfg(not(unix))]
        {
            tokio::signal::ctrl_c()
                .await
                .expect("failed to install Ctrl+C handler");
        }

        #[cfg(unix)]
        {
            tokio::select! {
                _ = self.interrupt.recv() => {},
                _ = self.terminate.recv() => {},
            }
        }
        cyder_api::info_event!(
            "startup.shutdown_signal_received",
            action = "graceful_shutdown"
        );
    }
}

async fn drive_shutdown_events(
    app_state: Arc<cyder_api::service::app_state::AppState>,
    first_outcome: tokio::sync::oneshot::Sender<ServeOutcome>,
    mut signals: ShutdownSignals,
) {
    let critical_app_state = Arc::clone(&app_state);
    let critical = async move {
        critical_app_state
            .select_shutdown_outcome(std::future::pending())
            .await
    };
    tokio::pin!(critical);
    let mut critical_seen = false;
    let mut first_outcome = Some(first_outcome);
    let mut shutdown_task = None;

    loop {
        let outcome = tokio::select! {
            () = signals.recv() => app_state.notify_external_shutdown(),
            outcome = &mut critical, if !critical_seen => {
                critical_seen = true;
                outcome
            }
        };
        if let Some(sender) = first_outcome.take() {
            let _ = sender.send(outcome);
        }
        if shutdown_task.is_none() {
            let shutdown_app_state = Arc::clone(&app_state);
            shutdown_task = Some(tokio::spawn(async move {
                shutdown_app_state.shutdown_persistence().await
            }));
        }
    }
}

struct ServeRunResult {
    outcome: ServeOutcome,
    runtime_shutdown_budget: Duration,
}

fn main() -> ExitCode {
    let command = match cli::parse_args(std::env::args_os().skip(1)) {
        Ok(command) => command,
        Err(error) => return emit(cli::usage_error(&error)),
    };
    if let Some(result) = cli::run_offline(command) {
        return emit(result);
    }
    debug_assert_eq!(command, Command::Serve);
    run_serve()
}

fn emit(result: cli::OfflineResult) -> ExitCode {
    if !result.stdout.is_empty() {
        let mut stdout = io::stdout().lock();
        if stdout
            .write_all(result.stdout.as_bytes())
            .and_then(|()| stdout.flush())
            .is_err()
        {
            let _ = writeln!(io::stderr().lock(), "failed to write command output");
            return ExitCode::from(2);
        }
    }
    if !result.stderr.is_empty() {
        let mut stderr = io::stderr().lock();
        if stderr
            .write_all(result.stderr.as_bytes())
            .and_then(|()| stderr.flush())
            .is_err()
        {
            return ExitCode::from(2);
        }
    }
    result.process_exit_code()
}

fn run_serve() -> ExitCode {
    if let Err(error) = load_and_prepare_config() {
        eprintln!("configuration is invalid: {error}");
        return ExitCode::from(1);
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => {
            eprintln!("failed to initialize the service runtime");
            return ExitCode::from(2);
        }
    };
    let result = match runtime.block_on(run_server()) {
        Ok(result) => result,
        Err(error) => {
            eprintln!("{}", startup_database_error_message(&error));
            shutdown_runtime(runtime, Duration::ZERO);
            return ExitCode::from(1);
        }
    };
    let exit_code = ExitCode::from(result.outcome.process_exit_code());
    shutdown_runtime(runtime, result.runtime_shutdown_budget);
    exit_code
}

fn shutdown_runtime(runtime: tokio::runtime::Runtime, remaining_budget: Duration) {
    runtime.shutdown_timeout(remaining_budget);
}

fn startup_database_error_message(error: &DatabaseInitError) -> String {
    format!(
        "failed to prepare startup database: category={}: {error}",
        error.category()
    )
}

async fn run_server() -> Result<ServeRunResult, DatabaseInitError> {
    logging::init(&CONFIG.log_level);
    let addr = format!("{}:{}", &CONFIG.host, CONFIG.port);
    if matches!(
        CONFIG.log_level.to_ascii_lowercase().as_str(),
        "debug" | "trace"
    ) && std::env::var(THIRD_PARTY_DEBUG_ENV).is_err()
    {
        cyder_api::info_event!(
            "startup.third_party_debug_muted",
            env = THIRD_PARTY_DEBUG_ENV,
            log_level = &CONFIG.log_level,
        );
    }
    let id_generator = Arc::new(cyder_domain::id::IdGenerator::new(CONFIG.id.worker_id));
    let mut startup_database = StartupDatabaseConnection::establish_with_id_generator_and_currency(
        &CONFIG.db_url,
        CONFIG.database_io.sqlite_busy_timeout(),
        &id_generator,
        CONFIG.wallet.default_currency,
    )?;
    let secret_preparation =
        prepare_secrets_before_startup(&CONFIG.secret_encryption, &mut startup_database)
            .unwrap_or_else(|error| {
                panic!("failed to prepare encrypted secrets before startup: {error:?}")
            });
    if secret_preparation.downstream.unavailable_preserved > 0 {
        cyder_api::warn_event!(
            "startup.downstream_secret_rotation_degraded",
            current_records = secret_preparation.downstream.current,
            rotated_records = secret_preparation.downstream.rotated,
            unavailable_records = secret_preparation.downstream.unavailable_preserved,
        );
    } else if secret_preparation.downstream.total() > 0 {
        cyder_api::info_event!(
            "startup.downstream_secret_rotation_completed",
            current_records = secret_preparation.downstream.current,
            rotated_records = secret_preparation.downstream.rotated,
        );
    }
    if secret_preparation.provider.total() > 0 {
        cyder_api::info_event!(
            "startup.provider_secret_preparation_completed",
            current_records = secret_preparation.provider.current,
            rotated_records = secret_preparation.provider.rotated,
        );
    }
    match secret_preparation.manager_totp.state {
        ManagerTotpPreparationState::Disabled => {}
        ManagerTotpPreparationState::UnavailablePreserved => {
            cyder_api::warn_event!(
                "startup.manager_totp_rotation_degraded",
                reason = secret_preparation
                    .manager_totp
                    .failure
                    .map(|reason| reason.as_str()),
                secret_format_version = secret_preparation.manager_totp.secret_format_version,
                key_fingerprint_short = secret_preparation.manager_totp.key_fingerprint_short_str(),
            );
        }
        state => {
            cyder_api::info_event!(
                "startup.manager_totp_rotation_completed",
                state = state.as_str(),
                secret_format_version = secret_preparation.manager_totp.secret_format_version,
                key_fingerprint_short = secret_preparation.manager_totp.key_fingerprint_short_str(),
            );
        }
    }
    drop(startup_database);
    install_process_id_generator(Arc::clone(&id_generator))
        .unwrap_or_else(|_| panic!("process ID generator was installed more than once"));
    let database = Arc::new(
        DatabaseRuntime::connect(
            &CONFIG.db_url,
            CONFIG.db_pool_size,
            CONFIG.database_io.clone(),
            Arc::clone(&id_generator),
        )
        .await
        .unwrap_or_else(|error| panic!("failed to initialize database runtime: {error}")),
    );
    database
        .readiness_probe()
        .await
        .unwrap_or_else(|error| panic!("initial database readiness probe failed: {error}"));
    let app_state = create_app_state(database, id_generator).await;
    if let Err(error) = app_state.start_background_workers().await {
        cyder_api::error_event!(
            "startup.task_supervision_failed",
            failure_category = error.as_str(),
        );
        let runtime_shutdown_budget = app_state.shutdown_persistence().await;
        return Ok(ServeRunResult {
            outcome: ServeOutcome::CriticalTaskShutdown,
            runtime_shutdown_budget,
        });
    }
    let client_identity_resolver =
        std::sync::Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity));
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("failed to bind server listener");
    let target_addr = listener
        .local_addr()
        .map(|addr| addr.to_string())
        .unwrap_or(addr.clone());
    let (shutdown_outcome_sender, shutdown_outcome_receiver) = tokio::sync::oneshot::channel();
    let shutdown_signals = ShutdownSignals::new();
    let shutdown_driver = tokio::spawn(drive_shutdown_events(
        Arc::clone(&app_state),
        shutdown_outcome_sender,
        shutdown_signals,
    ));
    cyder_api::info_event!(
        "startup.server_started",
        target_addr = &target_addr,
        ui_root = "/app",
        management_api_root = "/api",
        proxy_root = "/ai",
        log_level = &CONFIG.log_level,
    );
    log_anonymous_access_warning(&app_state, &target_addr);
    let http_report = http_server::run(
        listener,
        create_application_router(
            Arc::clone(&app_state),
            Arc::clone(&client_identity_resolver),
        )
        .with_state(Arc::clone(&app_state))
        .into_make_service_with_connect_info::<SocketAddr>(),
        Arc::clone(&app_state),
    )
    .await;
    cyder_api::info_event!(
        "startup.http_server_stopped",
        accepted = http_report.accepted,
        completed = http_report.completed,
        failed = http_report.failed,
        aborted = http_report.aborted,
        unfinished = http_report.unfinished,
        accept_errors = http_report.accept_errors,
    );

    cyder_api::info_event!(
        "startup.server_shutdown_waiting",
        background_task = "persistence_drain",
    );
    let runtime_shutdown_budget = app_state.shutdown_persistence().await;
    cyder_api::info_event!(
        "startup.server_shutdown_complete",
        background_task = "persistence_drain",
    );
    shutdown_driver.abort();
    let _ = shutdown_driver.await;
    let outcome = shutdown_outcome_receiver
        .await
        .unwrap_or(ServeOutcome::CriticalTaskShutdown);
    Ok(ServeRunResult {
        outcome,
        runtime_shutdown_budget,
    })
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Arc, Condvar, Mutex, mpsc},
        time::Duration,
    };

    use cyder_database::DatabaseInitError;

    #[test]
    fn startup_database_error_includes_category_and_migration_reason() {
        let error = DatabaseInitError::Migration {
            backend: "sqlite",
            source: "existing schema is not the current baseline".to_string(),
        };

        let message = super::startup_database_error_message(&error);

        assert_eq!(
            message,
            "failed to prepare startup database: category=migration: failed to run sqlite migrations: existing schema is not the current baseline"
        );
    }

    #[test]
    fn runtime_shutdown_timeout_does_not_wait_for_a_controlled_blocking_task() {
        let release = Arc::new((Mutex::new(false), Condvar::new()));
        let (started_sender, started_receiver) = mpsc::channel();
        let (returned_sender, returned_receiver) = mpsc::channel();
        let task_release = Arc::clone(&release);
        let owner = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("test runtime should build");
            runtime.spawn_blocking(move || {
                started_sender
                    .send(())
                    .expect("test owner should receive blocking start");
                let (released, changed) = &*task_release;
                let mut released = released.lock().expect("release lock should not poison");
                while !*released {
                    released = changed
                        .wait(released)
                        .expect("release lock should not poison while waiting");
                }
            });
            started_receiver
                .recv()
                .expect("blocking task should enter before runtime shutdown");
            super::shutdown_runtime(runtime, Duration::ZERO);
            returned_sender
                .send(())
                .expect("test should observe bounded runtime shutdown");
        });

        let returned = returned_receiver.recv_timeout(Duration::from_secs(2));
        let (released, changed) = &*release;
        *released.lock().expect("release lock should not poison") = true;
        changed.notify_all();
        owner.join().expect("runtime owner thread should finish");
        returned.expect("zero remaining budget must return without waiting for blocking work");
    }
}
