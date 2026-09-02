use std::{
    io::{self, Write},
    net::SocketAddr,
    process::ExitCode,
    sync::Arc,
};

use cyder_api::cli::{self, Command};
use cyder_api::config::{CONFIG, load_and_prepare_config};
use cyder_api::controller::{create_application_router, log_anonymous_access_warning};
use cyder_api::ingress::client_identity::ClientIdentityResolver;
use cyder_api::logging::{self, THIRD_PARTY_DEBUG_ENV};
use cyder_api::service::app_state::create_app_state;
use cyder_api::service::id_generator::install_process_id_generator;
use cyder_api::service::secret_encryption::{
    ManagerTotpPreparationState, prepare_secrets_before_startup,
};
use cyder_database::runtime::DatabaseRuntime;
use cyder_database::startup::StartupDatabaseConnection;

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
    cyder_api::info_event!(
        "startup.shutdown_signal_received",
        action = "graceful_shutdown"
    );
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
    runtime.block_on(run_server());
    ExitCode::SUCCESS
}

async fn run_server() {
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
    let mut startup_database = StartupDatabaseConnection::establish(
        &CONFIG.db_url,
        CONFIG.database_io.sqlite_busy_timeout(),
    )
    .unwrap_or_else(|error| {
        panic!(
            "failed to prepare startup database: category={}",
            error.category()
        )
    });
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
    let id_generator = Arc::new(cyder_domain::id::IdGenerator::new(CONFIG.id.worker_id));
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
    let client_identity_resolver =
        std::sync::Arc::new(ClientIdentityResolver::new(&CONFIG.client_identity));
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .expect("failed to bind server listener");
    let target_addr = listener
        .local_addr()
        .map(|addr| addr.to_string())
        .unwrap_or(addr.clone());
    let shutdown_app_state = std::sync::Arc::clone(&app_state);
    cyder_api::info_event!(
        "startup.server_started",
        target_addr = &target_addr,
        base_path = &CONFIG.base_path,
        log_level = &CONFIG.log_level,
    );
    log_anonymous_access_warning(&app_state, &target_addr);
    axum::serve(
        listener,
        create_application_router(
            Arc::clone(&app_state),
            Arc::clone(&client_identity_resolver),
            &CONFIG.base_path,
        )
        .with_state(app_state) // Call with_state before into_make_service
        .into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .expect("failed to start server");

    cyder_api::info_event!(
        "startup.server_shutdown_waiting",
        background_task = "persistence_drain",
    );
    shutdown_app_state.shutdown_persistence().await;
    cyder_api::info_event!(
        "startup.server_shutdown_complete",
        background_task = "persistence_drain",
    );
}
