//! Explicit PostgreSQL 17 acceptance runner for the R10.5/R10.9 increment.
//! The ignored library case must actually run against a dedicated loopback DB.

use std::{env, path::Path, process::Command};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("database crate belongs to the workspace")
}

#[test]
#[ignore = "requires dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL"]
fn r105_r109_postgres() {
    let database_url = env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must select the dedicated PostgreSQL 17 database");
    let rest = database_url
        .strip_prefix("postgres://")
        .expect("test URL must use postgres://");
    let (authority, database) = rest.split_once('/').expect("test URL needs a database");
    let host_port = authority.rsplit('@').next().unwrap();
    assert!(host_port.starts_with("127.0.0.1:") || host_port.starts_with("localhost:"));
    assert_eq!(database, "cyder_r105_r109_test");

    let gate = Command::new("python3")
        .current_dir(root())
        .args(["scripts/schema_contract_check.py", "--backend", "postgres"])
        .env_remove("CYDER_TEST_POSTGRES_URL")
        .output()
        .expect("native PostgreSQL checker must be available");
    let stdout = String::from_utf8_lossy(&gate.stdout);
    assert!(
        gate.status.success()
            && stdout.contains("backend=postgres")
            && stdout.contains("R10.5-R10.9")
            && stdout.contains("tables=86 columns=893")
            && stdout.contains("cases=20 status=passed"),
        "native PostgreSQL gate failed\n{stdout}\n{}",
        String::from_utf8_lossy(&gate.stderr)
    );

    let name = "startup::tests::postgres_r105_r109_current_prefix_preserves_v2_diagnostics_and_rolls_back_failures";
    let output = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(root())
        .args([
            "test",
            "--locked",
            "-p",
            "cyder-database",
            "--lib",
            "--",
            "--ignored",
            "--exact",
            name,
            "--nocapture",
        ])
        .env("CYDER_TEST_POSTGRES_URL", &database_url)
        .output()
        .unwrap_or_else(|error| panic!("cannot start PostgreSQL case {name}: {error}"));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed; 0 failed; 0 ignored;"),
        "PostgreSQL case must execute exactly once: {name}\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    println!("R105_R109_POSTGRES cases=20 status=passed");
}
