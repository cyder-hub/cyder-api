use std::{sync::Arc, time::Duration};

use cyder_api::{
    config::CONFIG,
    controller::create_application_router,
    ingress::client_identity::ClientIdentityResolver,
    service::{app_state::create_app_state, http_server},
};
use cyder_database::{
    DatabaseIoConfig, fx_rate::FxRateRepository, runtime::DatabaseRuntime,
    startup::StartupDatabaseConnection,
};
use cyder_domain::id::IdGenerator;

#[path = "browser_records.rs"]
mod records;

#[tokio::test]
#[ignore = "native browser observations; owned by front/tests/browser/console.mjs"]
async fn seed_records() {
    records::seed().await;
}

#[tokio::test]
#[ignore = "long-running native browser host; owned by front/tests/browser/console.mjs"]
async fn serve() {
    let data = cyder_api::config::paths::ConfigPaths::current()
        .unwrap()
        .directory()
        .join("data");
    assert!(
        data.is_absolute(),
        "browser owns an absolute private directory"
    );
    let url = data.join("db/test.sqlite").to_string_lossy().into_owned();
    // Match production startup: finish configuration path probes before SQLite takes file locks.
    assert_eq!(CONFIG.db_url, url, "browser must use its private database");
    assert!(
        !std::path::Path::new(&url).exists(),
        "browser starts a fresh native database"
    );
    let generator = Arc::new(IdGenerator::new(31));
    assert!(
        cyder_api::service::id_generator::install_process_id_generator(Arc::clone(&generator))
            .is_ok()
    );
    StartupDatabaseConnection::establish(&url, Duration::from_secs(5)).unwrap();
    let database = Arc::new(
        DatabaseRuntime::connect(&url, 4, DatabaseIoConfig::default(), Arc::clone(&generator))
            .await
            .unwrap(),
    );
    // External FX is excluded; the browser publishes a manual fact through the real API.
    let control = FxRateRepository::control(&database).await.unwrap();
    FxRateRepository::toggle(
        &database,
        control.pair(),
        false,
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
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", CONFIG.port))
        .await
        .unwrap();
    let shutdown_state = Arc::clone(&state);
    let shutdown = tokio::spawn(async move {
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
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        Arc::clone(&state),
    )
    .await;
    state.shutdown_persistence().await;
    shutdown.abort();
    assert_eq!(report.accept_errors, 0);
    assert_eq!(report.unfinished, 0);
    database.close_and_drain().await;
}
