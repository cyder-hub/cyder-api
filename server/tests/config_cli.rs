mod support;

use support::{http::NetworkSentinel, process::isolated_command};

use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs::{self, OpenOptions},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use serde_json::Value;
use sha2::{Digest as _, Sha256};

const BINARY: &str = env!("CARGO_BIN_EXE_cyder-api");
const TEST_JWT_SECRET: &str = "VALID_JWT_SECRET_CANARY_0123456789_ABCDEFGHIJ";
const TEST_ENCRYPTION_KEY: &str =
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[derive(Debug, PartialEq, Eq)]
struct TreeSnapshot {
    exists: bool,
    entries: Vec<SnapshotEntry>,
}

#[derive(Debug, PartialEq, Eq)]
struct SnapshotEntry {
    relative_path: PathBuf,
    kind: &'static str,
    length: u64,
    content_hash: Option<[u8; 32]>,
    mode: Option<u32>,
}

#[test]
fn executable_default_is_independent_of_the_working_directory_and_has_no_fallback() {
    // The hard link gives this test its own executable directory on the build filesystem.
    let install = tempfile::tempdir_in(Path::new(BINARY).parent().unwrap()).unwrap();
    let binary = install.path().join("cyder-api");
    fs::hard_link(BINARY, &binary).unwrap();
    let config = install.path().join("config.yaml");
    let other = tempfile::tempdir().unwrap();
    let check = |cwd: &Path| {
        Command::new(&binary)
            .current_dir(cwd)
            .env_clear()
            .args(["check", "config", "--format=json"])
            .output()
            .unwrap()
    };
    let config_text = local_config(
        Path::new("custom/../db/site.sqlite"),
        Path::new("objects"),
        "performance_log:\n  directory: logs/private\n",
    );
    fs::write(other.path().join("config.yaml"), &config_text).unwrap();
    let missing = check(other.path());
    assert_exit(&missing, 1);
    assert!(
        parse_json(&missing)["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "config_file_missing" && d["source"] == config.to_str().unwrap())
    );
    fs::write(&config, config_text).unwrap();
    let first = check(install.path());
    let second = check(other.path());
    assert_exit(&first, 0);
    assert_eq!(first.stdout, second.stdout);
    let report = parse_json(&first);
    for (name, relative) in [
        ("sqlite_database", "db/site.sqlite"),
        ("local_artifact_root", "objects"),
        ("performance_log_directory", "logs/private"),
    ] {
        let fact = report["paths"]
            .as_array()
            .unwrap()
            .iter()
            .find(|fact| fact["name"] == name)
            .unwrap();
        assert_eq!(
            fact["path"],
            install.path().join(relative).to_str().unwrap()
        );
        assert!(!install.path().join(relative).exists());
    }
}

#[test]
fn database_selection_is_required_before_check_or_serve_creates_any_files() {
    let temp = tempfile::tempdir().unwrap();
    let selected = temp.path().join("config.yaml");
    for db_field in [
        "",
        "db_url: null",
        "db_url: ''",
        "db_url: '   '",
        "db_url: 123",
    ] {
        fs::write(&selected, format!("jwt_secret: '{TEST_JWT_SECRET}'\nsecret_encryption:\n  encryption_key: '{TEST_ENCRYPTION_KEY}'\n{db_field}\n")).unwrap();
        let before = snapshot_tree(temp.path());
        let check = base_command(temp.path(), &selected)
            .args(["check", "config", "--format=json"])
            .output()
            .unwrap();
        assert_exit(&check, 1);
        let report = parse_json(&check);
        assert!(report["effective_config"].is_null());
        assert!(
            report["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["severity"] == "error" && d["field"] == "db_url")
        );
        let serve = base_command(temp.path(), &selected)
            .arg("serve")
            .output()
            .unwrap();
        assert_exit(&serve, 1);
        assert!(utf8(&serve.stderr).contains("db_url"));
        assert_eq!(snapshot_tree(temp.path()), before);
    }
}

#[test]
fn shipped_examples_validate_with_only_their_requested_secrets() {
    let temp = tempfile::tempdir().unwrap();
    let selected = temp.path().join("config.yaml");
    for (template, external) in [
        (include_str!("../../config.example.yaml"), false),
        (include_str!("../../config.example.full.yaml"), false),
        (
            include_str!("../../deploy/minimal/config.example.yaml"),
            false,
        ),
        (include_str!("../../deploy/full/config.example.yaml"), true),
    ] {
        let text = template
            .replace("REPLACE_ME", TEST_JWT_SECRET)
            .replace("REPLACE_WITH_64_HEX_CHARACTERS", TEST_ENCRYPTION_KEY)
            .replace("REPLACE_WITH_POSTGRES_PASSWORD", "test-pg")
            .replace("REPLACE_WITH_REDIS_PASSWORD", "test-redis")
            .replace("REPLACE_WITH_MINIO_ROOT_PASSWORD", "test-minio");
        fs::write(&selected, text).unwrap();
        let output = base_command(temp.path(), Path::new("config.yaml"))
            .args(["check", "config", "--format=json"])
            .output()
            .unwrap();
        assert_exit(&output, 0);
        let report = parse_json(&output);
        assert_eq!(report["diagnostics"], serde_json::json!([]));
        let paths = report["paths"].as_array().unwrap();
        for (name, default) in [
            ("sqlite_database", "data/db/cyder.sqlite"),
            ("local_artifact_root", "data/artifacts"),
        ] {
            let fact = paths.iter().find(|fact| fact["name"] == name).unwrap();
            if external {
                assert_eq!(fact["status"], "not_applicable");
            } else {
                assert_eq!(fact["path"], temp.path().join(default).to_str().unwrap());
            }
        }
        assert!(!temp.path().join("data").exists());
    }
}

#[test]
fn full_example_matches_its_compose_dependencies() {
    let config: serde_yaml::Value =
        serde_yaml::from_str(include_str!("../../deploy/full/config.example.yaml")).unwrap();
    let compose: serde_yaml::Value =
        serde_yaml::from_str(include_str!("../../deploy/full/compose.yaml")).unwrap();
    let dotenv = include_str!("../../deploy/full/.env");
    let services = &compose["services"];
    let artifact = &config["request_artifact"]["backend"];
    let pg = url::Url::parse(config["db_url"].as_str().unwrap()).unwrap();
    let redis = url::Url::parse(config["redis"]["url"].as_str().unwrap()).unwrap();
    let s3 = url::Url::parse(artifact["endpoint_url"].as_str().unwrap()).unwrap();
    let dependencies = &services["cyder-api"]["depends_on"];
    for (url, port) in [(&pg, 5432), (&redis, 6379), (&s3, 9000)] {
        let host = url.host_str().unwrap();
        assert!(dependencies[host].is_mapping() && services[host].is_mapping());
        assert_eq!(url.port(), Some(port));
    }
    let pg_env = &services[pg.host_str().unwrap()]["environment"];
    let s3_env = &services[s3.host_str().unwrap()]["environment"];
    assert_eq!(
        pg_env["POSTGRES_USER"],
        format!("${{POSTGRES_USER:-{}}}", pg.username())
    );
    assert_eq!(
        pg_env["POSTGRES_DB"],
        format!("${{POSTGRES_DB:-{}}}", pg.path().trim_start_matches('/'))
    );
    assert_eq!(
        s3_env["MINIO_ROOT_USER"],
        format!(
            "${{MINIO_ROOT_USER:-{}}}",
            artifact["access_key_id"].as_str().unwrap()
        )
    );
    assert_eq!(
        compose["x-cyder-operator"]["minio_bucket"],
        format!(
            "${{MINIO_BUCKET:-{}}}",
            artifact["bucket"].as_str().unwrap()
        )
    );
    for (name, secret, env) in [
        ("POSTGRES_PASSWORD", pg.password(), pg_env),
        (
            "REDIS_PASSWORD",
            redis.password(),
            &services[redis.host_str().unwrap()]["environment"],
        ),
        (
            "MINIO_ROOT_PASSWORD",
            artifact["secret_access_key"].as_str(),
            s3_env,
        ),
    ] {
        assert_eq!(secret.unwrap(), format!("REPLACE_WITH_{name}"));
        assert!(dotenv.lines().any(|line| line == format!("{name}=")));
        assert!(
            env[name]
                .as_str()
                .unwrap()
                .starts_with(&format!("${{{name}:?"))
        );
    }
    assert_eq!(config["cache"]["catalog"]["backend"], "redis");
    assert_eq!(config["runtime_state"]["backend"], "redis");
    assert_eq!(config["runtime_state"]["fallback_to_memory"], false);
    assert_eq!(artifact["type"], "S3");
}

#[test]
fn config_example_is_exact_without_configuration_network_or_writes() {
    let temp = tempfile::tempdir().expect("temporary directory should be created");
    let root = temp.path();
    let data_dir = root.join("runtime-data-must-not-exist");
    let config_path = root.join("config-must-not-exist.yaml");
    let provider = NetworkSentinel::bind("provider");
    let before_root = snapshot_tree(root);
    let before_tmp = snapshot_tree(Path::new("/tmp/cyder-api"));

    let output = base_command(root, &config_path)
        .env(
            "CYDER_PROVIDER_URL",
            format!("http://{}/PROVIDER_EXAMPLE_CANARY", provider.address),
        )
        .args(["config", "example"])
        .output()
        .expect("config example process should run");

    assert_exit(&output, 0);
    assert!(output.stderr.is_empty());
    assert_eq!(output.stdout, include_bytes!("../../config.example.yaml"));
    assert_eq!(snapshot_tree(root), before_root);
    assert_eq!(snapshot_tree(Path::new("/tmp/cyder-api")), before_tmp);
    assert!(!data_dir.exists());
    assert!(!config_path.exists());
    provider.assert_no_connection();
}

#[test]
fn query_read_budget_default_explicit_and_overflow_checks_are_read_only() {
    for (name, extra, exit, seconds) in [
        ("default", "", 0, 300),
        (
            "explicit",
            "query_read:\n  timeout_seconds: 3600\n",
            0,
            3600,
        ),
        ("zero", "query_read:\n  timeout_seconds: 0\n", 1, 0),
        (
            "overflow",
            "query_read:\n  timeout_seconds: 18446744073709551615\n",
            1,
            0,
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let data = root.join("must-not-exist");
        let yaml = root.join(format!("{name}/config.yaml"));
        write_read_only_config(
            &yaml,
            &local_config(&data.join("db.sqlite"), &data.join("artifacts"), extra),
        );
        let before = snapshot_tree(root);
        let output = base_command(root, &yaml)
            .args(["check", "config", "--format=json"])
            .output()
            .unwrap();
        assert_exit(&output, exit);
        assert!(output.stderr.is_empty());
        let report = parse_json(&output);
        if exit == 0 {
            assert_eq!(
                report["effective_config"]["query_read"]["timeout_seconds"],
                seconds
            );
        } else {
            assert!(
                report["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|item| item["field"] == "query_read.timeout_seconds"
                        && item["code"] == "invalid_value")
            );
        }
        assert_eq!(snapshot_tree(root), before);
        assert!(!data.exists());
    }
}

#[test]
fn wallet_currency_checker_is_read_only_and_rejects_invalid_recognized_value() {
    for (name, extra, expected_exit, expected_currency) in [
        ("default", "", 0, "USD"),
        ("cny", "wallet:\n  default_currency: CNY\n", 0, "CNY"),
        ("invalid", "wallet:\n  default_currency: EUR\n", 1, ""),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let data_dir = root.join("runtime-data-must-not-exist");
        let config_path = root.join(format!("{name}/config.yaml"));
        write_read_only_config(
            &config_path,
            &local_config(
                &data_dir.join("db.sqlite"),
                &data_dir.join("artifacts"),
                extra,
            ),
        );
        let before = snapshot_tree(root);
        let output = base_command(root, &config_path)
            .env("CYDER_WALLET_DEFAULT_CURRENCY", "CNY")
            .args(["check", "config", "--format=json"])
            .output()
            .unwrap();
        assert_exit(&output, expected_exit);
        assert!(output.stderr.is_empty());
        let report = parse_json(&output);
        if expected_exit == 0 {
            assert_eq!(
                report["effective_config"]["wallet"]["default_currency"],
                expected_currency
            );
        } else {
            assert!(
                report["diagnostics"].as_array().unwrap().iter().any(
                    |diagnostic| diagnostic["field"] == "wallet.default_currency"
                        && diagnostic["code"] == "invalid_value"
                )
            );
        }
        assert_eq!(snapshot_tree(root), before);
        assert!(!data_dir.exists());
    }
}

#[test]
fn performance_collection_defaults_overrides_and_invalid_limits_are_offline() {
    for (name, extra, code, enabled, threshold) in [
        ("default", "", 0, true, 1000),
        (
            "disabled",
            "performance_log:\n  enabled: false\n  slow_request_ms: 7000\n",
            0,
            false,
            7000,
        ),
        (
            "zero",
            "performance_log:\n  queue_capacity: 0\n",
            1,
            true,
            1000,
        ),
        (
            "overflow",
            "performance_log:\n  max_total_size_mib: 18446744073709551615\n",
            1,
            true,
            1000,
        ),
        (
            "inconsistent",
            "performance_log:\n  rotate_size_mib: 64\n  max_total_size_mib: 32\n",
            1,
            true,
            1000,
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let data = root.join("runtime-data-must-not-exist");
        let yaml = root.join(format!("{name}/config.yaml"));
        write_read_only_config(
            &yaml,
            &local_config(&data.join("db.sqlite"), &data.join("artifacts"), extra),
        );
        let before = snapshot_tree(root);
        let output = base_command(root, &yaml)
            .args(["check", "config", "--format=json"])
            .output()
            .unwrap();
        assert_exit(&output, code);
        assert!(output.stderr.is_empty());
        let report = parse_json(&output);
        if code == 0 {
            assert_eq!(
                report["effective_config"]["performance_log"]["enabled"],
                enabled
            );
            assert_eq!(
                report["effective_config"]["performance_log"]["slow_request_ms"],
                threshold
            );
        } else {
            assert!(
                report["diagnostics"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|diagnostic| diagnostic["field"]
                        .as_str()
                        .is_some_and(|field| field.starts_with("performance_log")))
            );
        }
        assert_eq!(snapshot_tree(root), before);
        assert!(!data.exists());
    }
}

#[test]
fn old_base_path_yaml_and_environment_are_unknown_warnings_without_writes() {
    for (name, extra, environment) in [
        ("yaml-null", "base_path: null\n", None),
        ("yaml-value", "base_path: /gateway\n", None),
        ("env-empty", "", Some("")),
        ("env-value", "", Some("/ai")),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let data_dir = root.join("runtime-data-must-not-exist");
        let config_path = root.join(format!("{name}/config.yaml"));
        write_read_only_config(
            &config_path,
            &local_config(
                &data_dir.join("db.sqlite"),
                &data_dir.join("artifacts"),
                extra,
            ),
        );
        let before = snapshot_tree(root);
        let mut command = base_command(root, &config_path);
        if let Some(value) = environment {
            command.env("CYDER_BASE_PATH", value);
        }
        let output = command
            .args(["check", "config", "--format=json"])
            .output()
            .unwrap();
        assert_exit(&output, 0);
        assert!(output.stderr.is_empty());
        let report = parse_json(&output);
        assert!(report["effective_config"].is_object());
        let diagnostic = report["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| {
                if environment.is_some() {
                    item["source"] == "CYDER_BASE_PATH"
                } else {
                    item["field"] == "base_path"
                }
            })
            .unwrap();
        assert_eq!(diagnostic["severity"], "warning");
        assert_eq!(
            diagnostic["code"],
            if environment.is_some() {
                "unknown_environment_variable"
            } else {
                "unknown_field"
            }
        );
        assert_eq!(snapshot_tree(root), before);
        assert!(!data_dir.exists());
    }
}

#[test]
fn invalid_configuration_diagnostics_are_separated_and_have_field_specific_remediation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let data_dir = root.join("runtime-data-must-not-exist");
    let config_path = root.join("input/config.yaml");
    let unknown_canary = "UNKNOWN_CONFIG_VALUE_CANARY";
    write_read_only_config(
        &config_path,
        &local_config(
            &data_dir.join("db.sqlite"),
            &data_dir.join("artifacts"),
            &format!(
                "db_pool_size: 0\nmetrics:\n  provider_runtime_default_window_seconds: 0\nquery_read:\n  timeout_seconds: 0\nfuture_field: '{unknown_canary}'\n"
            ),
        ),
    );
    let before = snapshot_tree(root);

    let serve = base_command(root, &config_path)
        .arg("serve")
        .output()
        .unwrap();
    let human = base_command(root, &config_path)
        .args(["check", "config", "--format=human"])
        .output()
        .unwrap();
    let json = base_command(root, &config_path)
        .args(["check", "config", "--format=json"])
        .output()
        .unwrap();
    for output in [&serve, &human, &json] {
        assert_exit(output, 1);
        assert_no_canaries(
            output,
            &[TEST_JWT_SECRET, TEST_ENCRYPTION_KEY, unknown_canary],
        );
    }
    assert!(serve.stdout.is_empty());
    assert!(human.stderr.is_empty());
    assert!(json.stderr.is_empty());

    let startup = utf8(&serve.stderr);
    assert_eq!(
        startup.lines().next().unwrap().trim_end(),
        "configuration is invalid:"
    );
    let blocks = startup.split("\n\n").collect::<Vec<_>>();
    assert_eq!(blocks.len(), 3);
    for (index, field) in [
        "db_pool_size",
        "metrics.provider_runtime_default_window_seconds",
        "query_read.timeout_seconds",
    ]
    .into_iter()
    .enumerate()
    {
        assert!(blocks[index].contains(&format!("  {}. InvalidValue [{field}]:", index + 1)));
        assert!(!blocks[index].contains("\n     Source: "));
        assert!(blocks[index].contains("\n     Remediation: "));
    }
    assert!(!startup.contains("future_field"));

    let human = utf8(&human.stdout);
    let diagnostics = human
        .split_once("Warnings/Errors\n")
        .unwrap()
        .1
        .split_once("\nPaths\n")
        .unwrap()
        .0
        .trim_end();
    assert_eq!(diagnostics.split("\n\n").count(), 4);
    let report = parse_json(&json);
    let diagnostics = report["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 4);
    for field in [
        "db_pool_size",
        "metrics.provider_runtime_default_window_seconds",
        "query_read.timeout_seconds",
    ] {
        let diagnostic = diagnostics
            .iter()
            .find(|item| item["field"] == field)
            .unwrap();
        assert_eq!(diagnostic["severity"], "error");
        assert_eq!(diagnostic["code"], "invalid_value");
        assert!(diagnostic["source"].is_null());
        let remediation = diagnostic["remediation"].as_str().unwrap();
        assert!(!remediation.is_empty());
        assert!(startup.contains(remediation));
        assert!(human.contains(remediation));
    }
    assert_eq!(snapshot_tree(root), before);
    assert!(!data_dir.exists());
}

#[test]
fn valid_human_and_json_checks_share_facts_and_leave_read_only_inputs_unchanged() {
    let temp = tempfile::tempdir().expect("temporary directory should be created");
    let root = temp.path();
    let data_dir = root.join("runtime-data-must-not-exist");
    let db_path = data_dir.join("db/cyder.sqlite");
    let artifact_root = data_dir.join("artifacts");
    let config_path = root.join("input/config.yaml");
    write_read_only_config(&config_path, &local_config(&db_path, &artifact_root, ""));
    let before_root = snapshot_tree(root);
    let before_tmp = snapshot_tree(Path::new("/tmp/cyder-api"));

    let default_human = base_command(root, &config_path)
        .args(["check", "config"])
        .output()
        .expect("default human check should run");
    let explicit_human = base_command(root, &config_path)
        .args(["check", "config", "--format=human"])
        .output()
        .expect("explicit human check should run");
    let json = base_command(root, &config_path)
        .args(["check", "config", "--format", "json"])
        .output()
        .expect("JSON check should run");

    for output in [&default_human, &explicit_human, &json] {
        assert_exit(output, 0);
        assert!(output.stderr.is_empty());
        assert_no_canaries(output, &[TEST_JWT_SECRET, TEST_ENCRYPTION_KEY]);
    }
    assert_eq!(default_human.stdout, explicit_human.stdout);
    let human = utf8(&default_human.stdout);
    assert!(human.starts_with("Summary\n  Status: Valid\n"));
    assert!(human.contains("  Warnings: 0\n  Errors: 0\n"));
    for heading in [
        "Sources\n",
        "Warnings/Errors\n",
        "Paths\n",
        "Redacted Effective Config\n",
    ] {
        assert!(human.contains(heading));
    }

    let document = parse_json(&json);

    assert_eq!(document["status"], "valid");
    assert_eq!(document["diagnostics"], serde_json::json!([]));
    assert_top_level_schema(&document);
    assert_sorted_by_string_key(&document["sources"], "field");
    assert!(
        document["paths"]
            .as_array()
            .is_some_and(|paths| paths.iter().any(|path| path["status"] == "will_create"))
    );

    assert_eq!(snapshot_tree(root), before_root);
    assert_eq!(snapshot_tree(Path::new("/tmp/cyder-api")), before_tmp);
    assert!(!data_dir.exists());
    assert!(!db_path.exists());
    assert!(!artifact_root.exists());
}

#[test]
fn valid_warning_check_redacts_all_canaries_and_connects_to_no_dependency() {
    const JWT_CANARY: &str = "NETWORK_JWT_SECRET_CANARY_0123456789_ABCDEFG";
    const ENCRYPTION_CANARY: &str =
        "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
    const DB_USER: &str = "DB_USER_CANARY";
    const DB_PASSWORD: &str = "DB_PASSWORD_CANARY";
    const REDIS_USER: &str = "REDIS_USER_CANARY";
    const REDIS_PASSWORD: &str = "REDIS_PASSWORD_CANARY";
    const PROXY_USER: &str = "PROXY_USER_CANARY";
    const PROXY_PASSWORD: &str = "PROXY_PASSWORD_CANARY";
    const S3_REGION: &str = "region-canary";
    const S3_BUCKET: &str = "bucket-canary";
    const S3_PREFIX: &str = "config/key-prefix-canary";
    const S3_ACCESS: &str = "S3_ACCESS_CANARY";
    const S3_SECRET: &str = "S3_SECRET_CANARY";
    const UNKNOWN_VALUE: &str = "UNKNOWN_VALUE_CANARY";
    const PROVIDER_VALUE: &str = "PROVIDER_URL_CANARY";
    const ENV_USER: &str = "ENV_DB_USER_CANARY";
    const ENV_PASSWORD: &str = "ENV_DB_PASSWORD_CANARY";

    let postgres = NetworkSentinel::bind("PostgreSQL");
    let redis = NetworkSentinel::bind("Redis");
    let proxy = NetworkSentinel::bind("proxy");
    let provider = NetworkSentinel::bind("provider");
    let temp = tempfile::tempdir().expect("temporary directory should be created");
    let root = temp.path();
    let data_dir = root.join("runtime-data-must-not-exist");
    let config_path = root.join("input/config.yaml");
    let document = format!(
        concat!(
            "jwt_secret: '{JWT_CANARY}'\n",
            "db_url: 'postgres://{DB_USER}:{DB_PASSWORD}@{}/cyder'\n",
            "proxy: 'http://{PROXY_USER}:{PROXY_PASSWORD}@{}'\n",
            "redis:\n",
            "  url: 'redis://{REDIS_USER}:{REDIS_PASSWORD}@{}/0'\n",
            "  pool_size: 4\n",
            "  key_prefix: 'config-fixture:'\n",
            "cache:\n",
            "  catalog:\n",
            "    backend: redis\n",
            "runtime_state:\n",
            "  backend: redis\n",
            "  fallback_to_memory: false\n",
            "request_artifact:\n",
            "  backend:\n",
            "    type: S3\n",
            "    endpoint_url: 'http://minio:9000'\n",
            "    region: '{S3_REGION}'\n",
            "    bucket: '{S3_BUCKET}'\n",
            "    key_prefix: '{S3_PREFIX}'\n",
            "    access_key_id: '{S3_ACCESS}'\n",
            "    secret_access_key: '{S3_SECRET}'\n",
            "secret_encryption:\n",
            "  encryption_key: '{ENCRYPTION_CANARY}'\n",
            "config_unknown_field: '{UNKNOWN_VALUE}'\n",
            "provider_probe_url: 'http://{provider_address}/{PROVIDER_VALUE}'\n",
        ),
        postgres.address,
        proxy.address,
        redis.address,
        provider_address = provider.address,
        JWT_CANARY = JWT_CANARY,
        DB_USER = DB_USER,
        DB_PASSWORD = DB_PASSWORD,
        PROXY_USER = PROXY_USER,
        PROXY_PASSWORD = PROXY_PASSWORD,
        REDIS_USER = REDIS_USER,
        REDIS_PASSWORD = REDIS_PASSWORD,
        S3_REGION = S3_REGION,
        S3_BUCKET = S3_BUCKET,
        S3_PREFIX = S3_PREFIX,
        S3_ACCESS = S3_ACCESS,
        S3_SECRET = S3_SECRET,
        ENCRYPTION_CANARY = ENCRYPTION_CANARY,
        UNKNOWN_VALUE = UNKNOWN_VALUE,
        PROVIDER_VALUE = PROVIDER_VALUE,
    );
    write_read_only_config(&config_path, &document);
    let before_root = snapshot_tree(root);
    let before_tmp = snapshot_tree(Path::new("/tmp/cyder-api"));
    let canaries = [
        JWT_CANARY,
        ENCRYPTION_CANARY,
        DB_USER,
        DB_PASSWORD,
        REDIS_USER,
        REDIS_PASSWORD,
        PROXY_USER,
        PROXY_PASSWORD,
        S3_REGION,
        S3_BUCKET,
        S3_PREFIX,
        S3_ACCESS,
        S3_SECRET,
        UNKNOWN_VALUE,
        PROVIDER_VALUE,
        ENV_USER,
        ENV_PASSWORD,
    ];

    let output = base_command(root, &config_path)
        .env(
            "CYDER_DB_URL",
            format!("postgres://{ENV_USER}:{ENV_PASSWORD}@ignored.invalid/cyder"),
        )
        .args(["check", "config", "--format=json"])
        .output()
        .expect("dependency-isolated JSON check should run");

    assert_exit(&output, 0);
    assert!(output.stderr.is_empty());
    assert_no_canaries(&output, &canaries);
    let report = parse_json(&output);

    assert_eq!(report["status"], "valid");
    let codes = report["diagnostics"]
        .as_array()
        .expect("diagnostics must be an array")
        .iter()
        .map(|diagnostic| diagnostic["code"].as_str().expect("code must be a string"))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        codes,
        BTreeSet::from(["unknown_environment_variable", "unknown_field"])
    );
    assert_eq!(
        report["effective_config"]["request_artifact"]["backend"]["endpoint_url"],
        "<redacted>"
    );
    assert_eq!(
        report["effective_config"]["secret_encryption"]["encryption_key"],
        "<redacted>"
    );

    assert_eq!(snapshot_tree(root), before_root);
    assert_eq!(snapshot_tree(Path::new("/tmp/cyder-api")), before_tmp);
    assert!(!data_dir.exists());
    for sentinel in [&postgres, &redis, &proxy, &provider] {
        sentinel.assert_no_connection();
    }
}

#[test]
fn invalid_secret_types_and_credential_urls_are_value_free_exit_one_reports() {
    let cases = [
        (
            format!(
                "db_url: test.sqlite\njwt_secret:\n  - INVALID_JWT_VALUE_CANARY\nsecret_encryption:\n  encryption_key: '{TEST_ENCRYPTION_KEY}'\n"
            ),
            vec!["INVALID_JWT_VALUE_CANARY", TEST_ENCRYPTION_KEY],
        ),
        (
            format!(
                "db_url: test.sqlite\njwt_secret: '{TEST_JWT_SECRET}'\nproxy: 'socks5://BAD_PROXY_USER_CANARY:BAD_PROXY_PASSWORD_CANARY@127.0.0.1:9'\nsecret_encryption:\n  encryption_key: '{TEST_ENCRYPTION_KEY}'\n"
            ),
            vec![
                TEST_JWT_SECRET,
                TEST_ENCRYPTION_KEY,
                "BAD_PROXY_USER_CANARY",
                "BAD_PROXY_PASSWORD_CANARY",
            ],
        ),
        (
            format!(
                "db_url: test.sqlite\njwt_secret: '{TEST_JWT_SECRET}'\nrequest_artifact:\n  backend:\n    type: S3\n    endpoint_url: 'http://BAD_S3_USER_CANARY:BAD_S3_PASSWORD_CANARY@127.0.0.1:9/'\n    region: region\n    bucket: bucket\n    access_key_id: BAD_S3_ACCESS_CANARY\n    secret_access_key: BAD_S3_SECRET_CANARY\nsecret_encryption:\n  encryption_key: '{TEST_ENCRYPTION_KEY}'\n"
            ),
            vec![
                TEST_JWT_SECRET,
                TEST_ENCRYPTION_KEY,
                "BAD_S3_USER_CANARY",
                "BAD_S3_PASSWORD_CANARY",
                "BAD_S3_ACCESS_CANARY",
                "BAD_S3_SECRET_CANARY",
            ],
        ),
    ];

    for (index, (document, canaries)) in cases.into_iter().enumerate() {
        let temp = tempfile::tempdir().expect("temporary directory should be created");
        let root = temp.path();
        let data_dir = root.join(format!("runtime-data-{index}-must-not-exist"));
        let config_path = root.join("input/config.yaml");
        write_read_only_config(&config_path, &document);
        let before_root = snapshot_tree(root);
        let output = base_command(root, &config_path)
            .args(["check", "config", "--format", "json"])
            .output()
            .expect("invalid JSON check should run");

        assert_exit(&output, 1);
        assert!(output.stderr.is_empty());
        assert_no_canaries(&output, &canaries);
        let report = parse_json(&output);

        assert_eq!(report["status"], "invalid");
        assert!(report["effective_config"].is_null());
        assert!(report["diagnostics"].as_array().is_some_and(|diagnostics| {
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic["severity"] == "error")
        }));
        assert_eq!(snapshot_tree(root), before_root);
        assert!(!data_dir.exists());
    }
}

#[test]
fn config_default_file_and_directory_have_exactly_zero_effect() {
    const LEGACY_CANARY: &str = "CONFIG_DEFAULT_CONTENT_CANARY";

    let temp = tempfile::tempdir().expect("temporary directory should be created");
    let root = temp.path();
    let data_dir = root.join("data");
    let config_dir = data_dir.join("config");
    let config_path = config_dir.join("config.yaml");
    let db_path = data_dir.join("db/cyder.sqlite");
    let artifact_root = data_dir.join("artifacts");
    write_read_only_config(&config_path, &local_config(&db_path, &artifact_root, ""));

    let baseline = base_command(root, &config_path)
        .args(["check", "config", "--format=json"])
        .output()
        .expect("baseline check should run");
    assert_exit(&baseline, 0);
    assert_no_canaries(&baseline, &[TEST_JWT_SECRET, TEST_ENCRYPTION_KEY]);

    let legacy = config_dir.join("config.default.yaml");
    fs::write(&legacy, format!("jwt_secret: '{LEGACY_CANARY}'\n"))
        .expect("legacy file fixture should be written");
    let before_file = snapshot_tree(root);
    let with_file = base_command(root, &config_path)
        .args(["check", "config", "--format=json"])
        .output()
        .expect("legacy file check should run");
    assert_exit(&with_file, 0);
    assert_no_canaries(
        &with_file,
        &[LEGACY_CANARY, TEST_JWT_SECRET, TEST_ENCRYPTION_KEY],
    );
    assert_eq!(with_file.stdout, baseline.stdout);
    assert_eq!(snapshot_tree(root), before_file);

    fs::remove_file(&legacy).expect("legacy file fixture should be removed");
    fs::create_dir(&legacy).expect("legacy directory fixture should be created");
    fs::write(legacy.join("nested-canary.yaml"), LEGACY_CANARY)
        .expect("legacy nested fixture should be written");
    let before_directory = snapshot_tree(root);
    let with_directory = base_command(root, &config_path)
        .args(["check", "config", "--format=json"])
        .output()
        .expect("legacy directory check should run");
    assert_exit(&with_directory, 0);
    assert_no_canaries(
        &with_directory,
        &[LEGACY_CANARY, TEST_JWT_SECRET, TEST_ENCRYPTION_KEY],
    );
    assert_eq!(with_directory.stdout, baseline.stdout);
    assert_eq!(snapshot_tree(root), before_directory);
}

#[cfg(unix)]
#[test]
fn usage_non_unicode_and_output_failures_are_safe_exit_two_results() {
    use std::os::unix::ffi::OsStringExt as _;

    let temp = tempfile::tempdir().expect("temporary directory should be created");
    let root = temp.path();
    let data_dir = root.join("runtime-data-must-not-exist");
    let config_path = root.join("config-must-not-exist.yaml");
    let before_root = snapshot_tree(root);

    let usage = base_command(root, &config_path)
        .args(["check", "config", "--format", "yaml"])
        .output()
        .expect("usage error process should run");
    assert_exit(&usage, 2);
    assert!(usage.stdout.is_empty());
    assert!(utf8(&usage.stderr).contains("Usage:\n"));

    let non_unicode = base_command(root, &config_path)
        .arg(OsString::from_vec(vec![0xff, b'x']))
        .output()
        .expect("non-Unicode argument process should run");
    assert_exit(&non_unicode, 2);
    assert!(non_unicode.stdout.is_empty());
    assert!(utf8(&non_unicode.stderr).contains("arguments must be valid Unicode"));
    assert!(!non_unicode.stderr.contains(&0xff));

    let full = OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("Linux full device should be available");
    let output_failure = base_command(root, &config_path)
        .args(["config", "example"])
        .stdout(Stdio::from(full))
        .stderr(Stdio::piped())
        .output()
        .expect("output failure process should run");
    assert_exit(&output_failure, 2);
    assert!(output_failure.stdout.is_empty());
    assert_eq!(
        utf8(&output_failure.stderr),
        "failed to write command output\n"
    );

    assert_eq!(snapshot_tree(root), before_root);
    assert!(!data_dir.exists());
    assert!(!config_path.exists());
}

fn base_command(root: &Path, config_path: &Path) -> Command {
    isolated_command(BINARY, root, config_path)
}

fn local_config(db_path: &Path, artifact_root: &Path, extra: &str) -> String {
    format!(
        concat!(
            "jwt_secret: '{TEST_JWT_SECRET}'\n",
            "db_url: '{}'\n",
            "request_artifact:\n",
            "  backend:\n",
            "    type: LOCAL\n",
            "    root: '{}'\n",
            "secret_encryption:\n",
            "  encryption_key: '{TEST_ENCRYPTION_KEY}'\n",
            "{extra}",
        ),
        yaml_single_quoted(db_path),
        yaml_single_quoted(artifact_root),
        TEST_JWT_SECRET = TEST_JWT_SECRET,
        TEST_ENCRYPTION_KEY = TEST_ENCRYPTION_KEY,
        extra = extra,
    )
}

fn yaml_single_quoted(path: &Path) -> String {
    path.display().to_string().replace('\'', "''")
}

fn write_read_only_config(path: &Path, document: &str) {
    fs::create_dir_all(path.parent().expect("config path should have a parent"))
        .expect("config parent should be created");
    fs::write(path, document).expect("config fixture should be written");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let mut permissions = fs::metadata(path)
            .expect("config metadata should be available")
            .permissions();
        permissions.set_mode(0o400);
        fs::set_permissions(path, permissions).expect("config fixture should become read-only");
    }
}

fn assert_exit(output: &Output, expected: i32) {
    if output.status.code() != Some(expected) {
        let diagnostics = serde_json::from_slice::<Value>(&output.stdout)
            .ok()
            .and_then(|document| document["diagnostics"].as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .map(|diagnostic| {
                (
                    diagnostic["code"]
                        .as_str()
                        .unwrap_or("non_string_code")
                        .to_string(),
                    diagnostic["field"].as_str().map(str::to_string),
                )
            })
            .collect::<Vec<_>>();
        panic!(
            "child process returned exit {:?}, expected {expected}; diagnostic identities: {diagnostics:?}",
            output.status.code()
        );
    }
}

fn assert_no_canaries(output: &Output, canaries: &[&str]) {
    let stdout = utf8(&output.stdout);
    let stderr = utf8(&output.stderr);
    for (index, canary) in canaries.iter().enumerate() {
        if stdout.contains(canary) || stderr.contains(canary) {
            panic!("sensitive canary at index {index} leaked from the child process");
        }
    }
}

fn utf8(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap_or_else(|_| panic!("child output must be valid UTF-8"))
}

fn parse_json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|_| panic!("child stdout must be one JSON document"))
}

fn assert_top_level_schema(document: &Value) {
    let keys = document
        .as_object()
        .expect("report must be an object")
        .keys()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        keys,
        BTreeSet::from([
            "status",
            "sources",
            "diagnostics",
            "paths",
            "effective_config",
        ])
    );
}

fn assert_sorted_by_string_key(value: &Value, key: &str) {
    let values = value.as_array().expect("value must be an array");
    assert!(values.windows(2).all(|pair| {
        pair[0][key].as_str().expect("sort key must be a string")
            <= pair[1][key].as_str().expect("sort key must be a string")
    }));
}

fn snapshot_tree(root: &Path) -> TreeSnapshot {
    if !root.exists() {
        return TreeSnapshot {
            exists: false,
            entries: Vec::new(),
        };
    }
    let mut entries = Vec::new();
    collect_snapshot_entries(root, root, &mut entries);
    entries.sort_by(|left, right| left.relative_path.cmp(&right.relative_path));
    TreeSnapshot {
        exists: true,
        entries,
    }
}

fn collect_snapshot_entries(root: &Path, path: &Path, entries: &mut Vec<SnapshotEntry>) {
    let metadata = fs::symlink_metadata(path).expect("snapshot metadata should be readable");
    let relative_path = path
        .strip_prefix(root)
        .expect("snapshot path must be below its root")
        .to_path_buf();
    let file_type = metadata.file_type();
    let (kind, content_hash) = if file_type.is_dir() {
        ("directory", None)
    } else if file_type.is_file() {
        let bytes = fs::read(path).expect("snapshot file should be readable");
        ("file", Some(Sha256::digest(bytes).into()))
    } else if file_type.is_symlink() {
        let target = fs::read_link(path).expect("snapshot symlink should be readable");
        (
            "symlink",
            Some(Sha256::digest(target.as_os_str().as_encoded_bytes()).into()),
        )
    } else {
        ("other", None)
    };
    entries.push(SnapshotEntry {
        relative_path,
        kind,
        length: metadata.len(),
        content_hash,
        mode: file_mode(&metadata),
    });

    if file_type.is_dir() {
        let mut children = fs::read_dir(path)
            .expect("snapshot directory should be readable")
            .map(|entry| entry.expect("snapshot entry should be readable").path())
            .collect::<Vec<_>>();
        children.sort();
        for child in children {
            collect_snapshot_entries(root, &child, entries);
        }
    }
}

#[cfg(unix)]
fn file_mode(metadata: &fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::MetadataExt as _;

    Some(metadata.mode())
}

#[cfg(not(unix))]
fn file_mode(metadata: &fs::Metadata) -> Option<u32> {
    Some(u32::from(metadata.permissions().readonly()))
}
