#[test]
fn main_prepares_state_and_rotates_secrets_before_binding_or_serving() {
    let main_source = include_str!("../../main.rs");
    let startup_connection = main_source
        .find("let mut startup_database = StartupDatabaseConnection::establish")
        .expect("main must establish one explicit startup database connection");
    let rotation = main_source
        .find("prepare_secrets_before_startup(&CONFIG.secret_encryption, &mut startup_database)")
        .expect("main must run startup secret rotation");
    let startup_drop = main_source
        .find("drop(startup_database)")
        .expect("main must destroy the startup connection before app state");
    let id_generator = main_source
        .find("let id_generator = Arc::new(cyder_domain::id::IdGenerator::new")
        .expect("main must construct the shared ID generator once");
    let runtime = main_source
        .find("DatabaseRuntime::connect(")
        .expect("main must establish the production database runtime explicitly");
    let readiness = main_source
        .find(".readiness_probe()")
        .expect("main must verify the initial runtime connection");
    let app_state = main_source
        .find("create_app_state(database, id_generator).await")
        .expect("main must inject the verified runtime and shared ID generator into app state");
    let supervised_start = main_source
        .find("start_background_workers()")
        .expect("main must await the supervised task startup barrier");
    let bind = main_source
        .find("TcpListener::bind")
        .expect("main must bind a listener");
    let serve = main_source
        .find("let http_report = http_server::run(")
        .expect("main must serve the existing axum router through the owned HTTP runtime");

    assert!(id_generator < startup_connection);
    assert!(startup_connection < rotation);
    assert!(rotation < startup_drop);
    assert!(startup_drop < runtime);
    assert!(runtime < readiness);
    assert!(readiness < app_state);
    assert!(app_state < supervised_start);
    assert!(supervised_start < bind);
    assert!(bind < serve);
}

#[test]
fn main_drives_shutdown_events_and_drains_persistence_after_http_runtime() {
    let main_source = include_str!("../../main.rs");
    let signal_install = main_source
        .find("let shutdown_driver = tokio::spawn(drive_shutdown_events(")
        .expect("main must install the persistent shutdown event driver before startup");
    let server_started = main_source
        .find("\"startup.server_started\"")
        .expect("main must announce startup after installing shutdown handling");
    let http_runtime = main_source
        .find("let http_report = http_server::run(")
        .expect("main must await the owned HTTP runtime");
    let persistence_drain = http_runtime
        + main_source[http_runtime..]
            .find("app_state.shutdown_persistence().await")
            .expect("main must drain persistence after HTTP handlers");
    let shutdown_complete = main_source
        .find("\"startup.server_shutdown_complete\"")
        .expect("main must emit shutdown complete after drain");

    assert!(signal_install < server_started);
    assert!(server_started < http_runtime);
    assert!(http_runtime < persistence_drain);
    assert!(persistence_drain < shutdown_complete);
    assert!(main_source.contains(".select_shutdown_outcome(std::future::pending())"));
    assert!(!main_source.contains("axum::serve"));
    assert!(!main_source.contains("with_graceful_shutdown"));
    assert!(
        !main_source.contains("sleep(std::time::Duration::from_secs(1))"),
        "shutdown must not rely on a fixed sleep"
    );
}
