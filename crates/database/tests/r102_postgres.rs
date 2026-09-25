//! Explicit sequential R10.2 PostgreSQL acceptance orchestrator.
//!
//! The child tests share one guarded disposable PostgreSQL 17 database, so
//! every reset group runs to completion before the next process starts.

use std::{env, path::Path, process::Command};

const POSTGRES_LIBRARY_CASES: &[&str] = &[
    "credit_replenishment::tests::postgres17_replenishment_cycle_matches_sqlite_atomic_contract",
    "logical_public_name::tests::postgres_r53_logical_public_name_contract",
    "manager_auth::credential::tests::postgres_manager_totp_repository_matches_sqlite_contract",
    "model_diagnostics::context::tests::postgres17_request_diagnostic_context_matches_sqlite_contract",
    "model_diagnostics::settings::tests::postgres17_diagnostic_settings_match_sqlite_contract",
    "startup::tests::postgres_r104_r107_current_prefix_preserves_rows_and_rolls_back_failures",
    "startup::tests::postgres_r105_r109_current_prefix_preserves_v2_diagnostics_and_rolls_back_failures",
    "startup::tests::postgres_startup_upgrades_r101_and_r103_prefixes_and_preserves_retained_state",
    "startup::tests::postgres_r106_r108_current_prefix_preserves_rows_and_rolls_back_failures",
    "request_patch::tests::postgres_main_patch_repository_contract_suite",
    "runtime::tests::postgres_background_capacity_four_preserves_foreground_fairness",
    "runtime::tests::postgres_runtime_transactions_timeouts_and_pool_recovery_are_preserved",
    "schema::db_enum::tests::postgres_round_trip_covers_every_database_enum_mapping",
];

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("database crate belongs to the workspace")
}

fn cargo_command() -> Command {
    let mut command = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command
        .current_dir(root())
        .args(["test", "--locked", "-p", "cyder-database"]);
    command
}

fn run_one(target: &[&str], name: &str, extra_env: Option<(&str, &str)>) {
    let mut command = cargo_command();
    command
        .args(target)
        .args(["--", "--ignored", "--exact", name, "--nocapture"]);
    if let Some((key, value)) = extra_env {
        command.env(key, value);
    }
    let output = command
        .output()
        .unwrap_or_else(|error| panic!("cannot start PostgreSQL case {name}: {error}"));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("1 passed; 0 failed; 0 ignored;"),
        "PostgreSQL case must execute exactly once: {name}\n{stdout}\n{stderr}"
    );
    println!("R102_POSTGRES case={name} status=passed");
}

#[test]
#[ignore = "C6 acceptance: dedicated loopback PostgreSQL 17 cyder_schema_test; sequential reset groups"]
fn r102_postgres() {
    let database_url = env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must select the dedicated PostgreSQL database");

    let gate = Command::new("python3")
        .current_dir(root())
        .args(["scripts/schema_contract_check.py", "--backend", "postgres"])
        .env("CYDER_TEST_POSTGRES_URL", &database_url)
        .output()
        .expect("native PostgreSQL checker must be available");
    let gate_stdout = String::from_utf8_lossy(&gate.stdout);
    assert!(
        gate.status.success()
            && gate_stdout.contains("backend=postgres")
            && gate_stdout.contains("tables=86")
            && gate_stdout.contains("columns=893")
            && gate_stdout.contains("max_columns=26")
            && gate_stdout.contains("cases=20 status=passed"),
        "current native PostgreSQL gate failed\n{}\n{}",
        gate_stdout,
        String::from_utf8_lossy(&gate.stderr)
    );

    let listing = cargo_command()
        .args(["--lib", "--", "--ignored", "--list"])
        .output()
        .expect("list actual ignored PostgreSQL library cases");
    assert!(
        listing.status.success(),
        "PostgreSQL test discovery must compile"
    );
    let stdout = String::from_utf8(listing.stdout).expect("Cargo listing uses UTF8");
    let mut actual = stdout
        .lines()
        .filter_map(|line| line.strip_suffix(": test"))
        .collect::<Vec<_>>();
    let mut expected = POSTGRES_LIBRARY_CASES.to_vec();
    actual.sort_unstable();
    expected.sort_unstable();
    assert_eq!(
        actual, expected,
        "PostgreSQL acceptance inventory changed; do not silently skip new or renamed cases"
    );
    for name in POSTGRES_LIBRARY_CASES {
        run_one(&["--lib"], name, None);
    }
}
