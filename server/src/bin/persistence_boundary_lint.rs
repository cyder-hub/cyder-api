use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Violation {
    path: PathBuf,
    line: usize,
    reason: &'static str,
    excerpt: String,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<(), String> {
    println!("Running persistence boundary lint...");
    let root = workspace_root();
    let violations = collect_violations(&root)?;
    if violations.is_empty() {
        println!("Persistence boundary lint passed.");
        return Ok(());
    }

    eprintln!(
        "Persistence boundary lint failed with {} violation(s):",
        violations.len()
    );
    for violation in violations {
        let path = violation
            .path
            .strip_prefix(&root)
            .unwrap_or(&violation.path)
            .display();
        eprintln!(
            "  {path}:{}: {} :: {}",
            violation.line, violation.reason, violation.excerpt
        );
    }
    Err("persistence boundary lint failed".to_string())
}

fn collect_violations(root: &Path) -> Result<Vec<Violation>, String> {
    let server_src = root.join("server/src");
    let database_src = root.join("crates/database/src");
    let lint_path = server_src.join("bin/persistence_boundary_lint.rs");
    let mut files = Vec::new();
    collect_files_with_extension(&server_src, "rs", &mut files)?;
    collect_files_with_extension(&database_src, "rs", &mut files)?;

    let mut violations = Vec::new();
    for path in files {
        if path == lint_path {
            continue;
        }
        let contents = fs::read_to_string(&path)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        violations.extend(scan_source(
            &path,
            &contents,
            path.starts_with(&database_src),
        ));
    }

    let mut migrations = Vec::new();
    collect_files_with_extension(
        &root.join("crates/database/migrations"),
        "sql",
        &mut migrations,
    )?;
    for path in migrations {
        let contents = fs::read_to_string(&path)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        violations.extend(scan_request_artifact_sql(&path, &contents));
    }

    for manifest in [
        root.join("server/Cargo.toml"),
        root.join("crates/database/Cargo.toml"),
    ] {
        let manifest_contents = fs::read_to_string(&manifest)
            .map_err(|error| format!("read {}: {error}", manifest.display()))?;
        violations.extend(find_patterns(
            &manifest,
            &manifest_contents,
            &[("r2d2", "database r2d2 dependency or feature is forbidden")],
        ));
    }

    violations.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.line.cmp(&right.line))
            .then(left.reason.cmp(right.reason))
    });
    Ok(violations)
}

fn scan_source(path: &Path, contents: &str, is_database_file: bool) -> Vec<Violation> {
    let mut violations = find_patterns(
        path,
        contents,
        &[
            (
                "get_connection",
                "implicit database connection lookup is forbidden",
            ),
            ("DbPool", "legacy synchronous database pool is forbidden"),
            (
                "DbConnection",
                "legacy pooled database connection is forbidden",
            ),
            ("r2d2", "runtime r2d2 usage is forbidden"),
            (
                "LegacyTestDbContext",
                "implicit test database context is forbidden",
            ),
            (
                "TestDbContext",
                "implicit test database context is forbidden",
            ),
            (
                "ACTIVE_TEST_DB",
                "task-local test database selector is forbidden",
            ),
            (
                "TEST_DB_SCOPE",
                "thread-local test database selector is forbidden",
            ),
            (
                "CURRENT_DATABASE",
                "implicit current database selector is forbidden",
            ),
        ],
    );

    let normalized_path = path.to_string_lossy().replace('\\', "/");
    // This cfg(test)-only application acceptance fixture deliberately builds a
    // frozen R9.9 database that the current database crate must not model as a
    // live repository. Keep the exception exact so production proxy code and
    // every other test remain behind cyder-database APIs.
    let is_cross_layer_transfer_fixture = normalized_path
        .ends_with("/proxy/direct_execution_regression/harness/transfer_acceptance.rs")
        || normalized_path.ends_with("/proxy/direct_execution_regression/images/r102_postgres.rs");
    if !is_database_file && !is_cross_layer_transfer_fixture {
        violations.extend(find_patterns(
            path,
            contents,
            &[
                (
                    "RunQueryDsl",
                    "raw Diesel query execution must stay in database modules",
                ),
                (
                    "diesel_async::",
                    "raw Diesel query execution must stay in database modules",
                ),
                ("diesel::sql_query", "raw SQL must stay in database modules"),
                ("sql_query(", "raw SQL must stay in database modules"),
                (
                    "PgConnection::establish",
                    "raw database connection establishment is forbidden",
                ),
                (
                    "SqliteConnection::establish",
                    "raw database connection establishment is forbidden",
                ),
                (
                    "diesel::Connection::establish",
                    "raw database connection establishment is forbidden",
                ),
            ],
        ));
    }

    let is_request_evidence_file = normalized_path.starts_with("service/request_evidence/")
        || normalized_path.contains("/service/request_evidence/");
    if is_database_file || is_request_evidence_file {
        violations.extend(find_patterns(
            path,
            contents,
            &[
                (
                    "ArtifactS3Endpoint",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "ArtifactS3Bucket",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "ArtifactS3Region",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "ArtifactS3KeyPrefix",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "ArtifactS3ObjectKey",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "ArtifactS3MultipartUploadId",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "endpoint_url",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "artifact_bucket",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "s3_bucket",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "artifact_key_prefix",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "s3_key_prefix",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "physical_key",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "upload_id",
                    "physical Artifact S3 locator persistence is forbidden",
                ),
                (
                    "access_key_id",
                    "Artifact S3 credential persistence is forbidden",
                ),
                (
                    "secret_access_key",
                    "Artifact S3 credential persistence is forbidden",
                ),
            ],
        ));
    }

    // TestDatabase owns raw fixture setup. Its unbounded loader cannot pass
    // through production startup admission because fixtures intentionally add
    // failure triggers and historical shapes.
    let is_database_test_support = normalized_path.ends_with("crates/database/src/test_support.rs");
    if !is_database_test_support {
        violations.extend(scan_spawn_blocking(path, contents));
    }
    violations
}

fn scan_request_artifact_sql(path: &Path, contents: &str) -> Vec<Violation> {
    let mut violations = Vec::new();
    let mut statement_offset = 0;
    for statement in contents.split_inclusive(';') {
        if statement.to_ascii_lowercase().contains("request_artifact") {
            for (needle, reason) in [
                (
                    "endpoint_url",
                    "request_artifact SQL must not persist an S3 locator",
                ),
                (
                    "bucket",
                    "request_artifact SQL must not persist an S3 locator",
                ),
                (
                    "key_prefix",
                    "request_artifact SQL must not persist an S3 locator",
                ),
                (
                    "physical_key",
                    "request_artifact SQL must not persist an S3 locator",
                ),
                (
                    "upload_id",
                    "request_artifact SQL must not persist an S3 locator",
                ),
                (
                    "local_root",
                    "request_artifact SQL must not persist a storage locator",
                ),
                (
                    "staging_path",
                    "request_artifact SQL must not persist a storage locator",
                ),
                (
                    "final_path",
                    "request_artifact SQL must not persist a storage locator",
                ),
                (
                    "access_key_id",
                    "request_artifact SQL must not persist an S3 credential",
                ),
                (
                    "secret_access_key",
                    "request_artifact SQL must not persist an S3 credential",
                ),
            ] {
                let mut offset = 0;
                while let Some(relative) = statement[offset..].find(needle) {
                    let index = statement_offset + offset + relative;
                    violations.push(Violation {
                        path: path.to_path_buf(),
                        line: line_number(contents, index),
                        reason,
                        excerpt: compact_excerpt(
                            contents[index..].lines().next().unwrap_or_default(),
                        ),
                    });
                    offset += relative + needle.len();
                }
            }
        }
        statement_offset += statement.len();
    }
    violations
}

fn scan_spawn_blocking(path: &Path, contents: &str) -> Vec<Violation> {
    let mut violations = Vec::new();
    for spawn_call in ["tokio::task::spawn_blocking", "tokio::spawn_blocking"] {
        let mut offset = 0;
        while let Some(relative) = contents[offset..].find(spawn_call) {
            let index = offset + relative;
            let end = index.saturating_add(1_200).min(contents.len());
            let snippet = &contents[index..end];
            if [
                "diesel::",
                "diesel_async::",
                "RunQueryDsl",
                "sql_query(",
                "SqliteConnection",
            ]
            .iter()
            .any(|needle| snippet.contains(needle))
            {
                violations.push(Violation {
                    path: path.to_path_buf(),
                    line: line_number(contents, index),
                    reason: "bare spawn_blocking database execution is forbidden",
                    excerpt: compact_excerpt(snippet),
                });
            }
            offset = index + spawn_call.len();
        }
    }
    violations
}

fn find_patterns(
    path: &Path,
    contents: &str,
    patterns: &[(&'static str, &'static str)],
) -> Vec<Violation> {
    let mut violations = Vec::new();
    for (needle, reason) in patterns {
        let mut offset = 0;
        while let Some(relative) = contents[offset..].find(needle) {
            let index = offset + relative;
            violations.push(Violation {
                path: path.to_path_buf(),
                line: line_number(contents, index),
                reason,
                excerpt: compact_excerpt(contents[index..].lines().next().unwrap_or_default()),
            });
            offset = index + needle.len();
        }
    }
    violations
}

fn collect_files_with_extension(
    directory: &Path,
    extension: &str,
    files: &mut Vec<PathBuf>,
) -> Result<(), String> {
    for entry in fs::read_dir(directory)
        .map_err(|error| format!("read directory {}: {error}", directory.display()))?
    {
        let entry =
            entry.map_err(|error| format!("iterate directory {}: {error}", directory.display()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_files_with_extension(&path, extension, files)?;
        } else if path.extension().and_then(|value| value.to_str()) == Some(extension) {
            files.push(path);
        }
    }
    Ok(())
}

fn line_number(contents: &str, index: usize) -> usize {
    contents[..index]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count()
        + 1
}

fn compact_excerpt(value: &str) -> String {
    let compact = value.split_whitespace().collect::<Vec<_>>().join(" ");
    const LIMIT: usize = 160;
    if compact.len() <= LIMIT {
        compact
    } else {
        format!("{}...", &compact[..LIMIT])
    }
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("server crate should have a workspace root parent")
        .to_path_buf()
}

#[cfg(test)]
mod tests {
    use super::{scan_request_artifact_sql, scan_source};
    use std::path::Path;

    #[test]
    fn rejects_implicit_and_business_raw_database_access() {
        let source = "get_connection(); diesel::sql_query(\"SELECT 1\");";
        let violations = scan_source(Path::new("service/sample.rs"), source, false);
        assert_eq!(violations.len(), 3);
    }

    #[test]
    fn allows_raw_execution_inside_database_modules() {
        let source = "diesel::sql_query(\"SELECT 1\"); RunQueryDsl::execute(query, conn);";
        assert!(scan_source(Path::new("database/startup.rs"), source, true).is_empty());
    }

    #[test]
    fn allows_only_the_explicit_cross_layer_transfer_acceptance_fixture() {
        let source = "use diesel::RunQueryDsl; diesel::sql_query(\"SELECT 1\"); PgConnection::establish(url);";
        assert!(
            scan_source(
                Path::new(
                    "server/src/proxy/direct_execution_regression/harness/transfer_acceptance.rs"
                ),
                source,
                false,
            )
            .is_empty()
        );
        assert!(
            scan_source(
                Path::new("server/src/proxy/direct_execution_regression/images/r102_postgres.rs"),
                source,
                false,
            )
            .is_empty()
        );
        assert!(!scan_source(Path::new("server/src/proxy/runtime.rs"), source, false).is_empty());
    }

    #[test]
    fn allows_database_test_support_to_load_unbounded_fixture_batches() {
        let source = "tokio::task::spawn_blocking(|| diesel::sql_query(\"SELECT 1\"));";
        assert!(
            scan_source(
                Path::new("crates/database/src/test_support.rs"),
                source,
                true,
            )
            .is_empty()
        );
        assert!(
            scan_source(Path::new("crates/database/src/runtime.rs"), source, true)
                .iter()
                .any(|violation| violation.reason.contains("spawn_blocking"))
        );
    }

    #[test]
    fn rejects_database_work_inside_spawn_blocking() {
        let source = "tokio::task::spawn_blocking(|| diesel::sql_query(\"SELECT 1\"));";
        assert!(
            scan_source(Path::new("service/sample.rs"), source, false)
                .iter()
                .any(|violation| violation.reason.contains("spawn_blocking"))
        );
    }

    #[test]
    fn allows_sync_connection_wrapper_managed_blocking_execution() {
        let source = "connection.spawn_blocking(|conn| conn.register_noarg_sql_function(\"probe\", false, || 1));";
        assert!(scan_source(Path::new("database/runtime.rs"), source, true).is_empty());
    }

    #[test]
    fn rejects_physical_s3_locators_and_credentials_in_persistence_code() {
        let source = r#"
            struct BadArtifactRow {
                endpoint_url: String,
                artifact_bucket: String,
                physical_key: ArtifactS3ObjectKey,
                upload_id: ArtifactS3MultipartUploadId,
                secret_access_key: String,
            }
        "#;
        let violations = scan_source(Path::new("database/request_artifact.rs"), source, true);
        assert!(violations.len() >= 7);
        assert!(violations.iter().any(|violation| {
            violation.reason == "Artifact S3 credential persistence is forbidden"
        }));
        assert!(violations.iter().all(|violation| {
            violation.reason.contains("Artifact S3") || violation.reason.contains("database")
        }));

        let logical_only = "struct Row { object_key: Option<String>, storage_backend: String }";
        assert!(
            scan_source(
                Path::new("database/request_artifact.rs"),
                logical_only,
                true,
            )
            .is_empty()
        );
    }

    #[test]
    fn rejects_storage_locator_columns_only_inside_request_artifact_sql() {
        let sql = r#"
            CREATE TABLE other_table (endpoint_url TEXT, bucket TEXT);
            CREATE TABLE request_artifact (
                object_key TEXT,
                endpoint_url TEXT,
                bucket TEXT,
                secret_access_key TEXT
            );
        "#;
        let violations = scan_request_artifact_sql(Path::new("migration/up.sql"), sql);
        assert_eq!(violations.len(), 3);
        assert!(
            violations
                .iter()
                .all(|violation| violation.reason.starts_with("request_artifact SQL"))
        );
    }
}
