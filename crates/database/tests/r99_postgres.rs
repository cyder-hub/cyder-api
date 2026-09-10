use std::{path::PathBuf, process::Command};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("database crate must be inside the workspace")
        .to_path_buf()
}

#[test]
#[ignore = "requires the dedicated PostgreSQL 17 cyder_schema_test database"]
fn r99_postgres_terminal_schema_contract() {
    let root = workspace_root();
    let output = Command::new("python3")
        .arg(root.join("scripts/schema_contract_check.py"))
        .args(["--backend", "postgres"])
        .current_dir(&root)
        .output()
        .expect("Python 3 must be available for the independent schema checker");

    assert!(
        output.status.success(),
        "schema checker failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("status=passed"),
        "schema checker did not report a passing PostgreSQL contract"
    );
}
