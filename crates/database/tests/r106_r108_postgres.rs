//! Explicit sequential R10.6/R10.8 PostgreSQL 17 acceptance entry point.

use std::{env, path::Path, process::Command};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("database crate belongs to the workspace")
}

fn run_exact_library_case(database_url: &str, name: &str) {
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
        .env("CYDER_TEST_POSTGRES_URL", database_url)
        .output()
        .unwrap_or_else(|error| panic!("cannot start PostgreSQL case {name}: {error}"));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("1 passed; 0 failed; 0 ignored;"),
        "PostgreSQL case must execute exactly once: {name}\n{stdout}\n{stderr}"
    );
}

#[test]
#[ignore = "requires dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL"]
fn r106_r108_postgres() {
    let database_url = env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must select the dedicated PostgreSQL database");

    let gate = Command::new("python3")
        .current_dir(root())
        .args(["scripts/schema_contract_check.py", "--backend", "postgres"])
        .env("CYDER_TEST_POSTGRES_URL", &database_url)
        .output()
        .expect("native PostgreSQL checker must be available");
    let stdout = String::from_utf8_lossy(&gate.stdout);
    assert!(
        gate.status.success()
            && stdout.contains("backend=postgres")
            && stdout.contains("tables=86")
            && stdout.contains("columns=893")
            && stdout.contains("R10.4-R10.7")
            && stdout.contains("cases=20 status=passed"),
        "current native PostgreSQL gate failed\n{stdout}\n{}",
        String::from_utf8_lossy(&gate.stderr)
    );

    run_exact_library_case(
        &database_url,
        "startup::tests::postgres_r106_r108_current_prefix_preserves_rows_and_rolls_back_failures",
    );
    println!("R106_R108_POSTGRES cases=14 status=passed");
}
