use std::fs;

use crate::config::PrometheusSecret;
use crate::config::test_support::TEST_JWT_SECRET;

use super::*;

const TEST_ENCRYPTION_KEY: &str =
    "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const DEFAULT_PROMETHEUS_SECRET: &str = "default-prometheus-secret-marker-1234567890";
const USER_PROMETHEUS_SECRET: &str = "user-prometheus-secret-marker-0987654321";

fn load_user_yaml(yaml: &str) -> Result<FinalConfig, ConfigLoadError> {
    load_user_yaml_with_encryption_key(yaml, true)
}

fn load_user_yaml_with_encryption_key(
    yaml: &str,
    include_encryption_key: bool,
) -> Result<FinalConfig, ConfigLoadError> {
    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
    let jwt_yaml = if yaml
        .lines()
        .any(|line| line.trim_start().starts_with("jwt_secret:"))
    {
        String::new()
    } else {
        format!("jwt_secret: '{TEST_JWT_SECRET}'\n")
    };
    let encryption_yaml = if include_encryption_key && !yaml.contains("secret_encryption:") {
        format!("secret_encryption:\n  encryption_key: '{TEST_ENCRYPTION_KEY}'\n")
    } else {
        String::new()
    };
    let user_yaml = format!("{jwt_yaml}{encryption_yaml}{yaml}");
    fs::write(&paths.user_config_path, user_yaml).expect("user config should be written");

    load_effective_config(
        &paths,
        ConfigLoadOptions {
            include_environment: false,
        },
    )
}

fn code_default_yaml(paths: &ConfigPaths) -> String {
    crate::config::spec::ConfigSpec::default_yaml(paths).expect("code defaults should serialize")
}

fn write_valid_user_config(paths: &ConfigPaths, extra_yaml: &str) {
    if let Some(parent) = paths.user_config_path.parent() {
        fs::create_dir_all(parent).expect("user config parent should be created");
    }
    fs::write(
        &paths.user_config_path,
        format!(
            "jwt_secret: '{TEST_JWT_SECRET}'\nsecret_encryption:\n  encryption_key: '{TEST_ENCRYPTION_KEY}'\n{extra_yaml}"
        ),
    )
    .expect("valid user config should be written");
}

#[test]
fn effective_config_ignores_unknown_top_level_fields() {
    let config = load_user_yaml("port: 9123\nrouting_resilience: {}\n")
        .expect("unknown top-level fields should be ignored");

    assert_eq!(config.port, 9123);
}

#[test]
fn wallet_currency_defaults_to_usd_accepts_cny_and_rejects_other_values() {
    let default = load_user_yaml("").unwrap();
    assert_eq!(
        default.wallet.default_currency,
        cyder_domain::credit::AccountCurrency::Usd
    );
    let cny = load_user_yaml("wallet:\n  default_currency: CNY\n").unwrap();
    assert_eq!(
        cny.wallet.default_currency,
        cyder_domain::credit::AccountCurrency::Cny
    );
    assert_eq!(
        serde_json::to_value(&cny).unwrap()["wallet"]["default_currency"],
        "CNY"
    );
    for invalid in ["EUR", "usd", "", "null", "123"] {
        let document = if invalid == "null" || invalid == "123" {
            format!("wallet:\n  default_currency: {invalid}\n")
        } else {
            format!("wallet:\n  default_currency: '{invalid}'\n")
        };
        let error = load_user_yaml(&document).expect_err("recognized invalid currency must fail");
        assert!(
            error.to_string().contains("wallet.default_currency"),
            "{error}"
        );
    }
}

#[test]
fn prometheus_config_defaults_to_disabled_and_accepts_anonymous_enablement() {
    let omitted = load_user_yaml("").expect("legacy config without Prometheus should load");
    assert!(!omitted.prometheus.enabled);
    assert!(omitted.prometheus.secret.is_none());

    let anonymous = load_user_yaml("prometheus:\n  enabled: true\n  secret: null\n")
        .expect("enabled Prometheus without a secret should load");
    assert!(anonymous.prometheus.enabled);
    assert!(anonymous.prometheus.secret.is_none());

    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
    let generated = code_default_yaml(&paths);
    assert!(generated.contains("prometheus:"));
    assert!(generated.contains("enabled: false"));
    assert!(generated.contains("secret: null"));
}

#[test]
fn prometheus_config_validates_secret_boundaries_without_disclosing_values() {
    for secret in ["a".repeat(32), "z".repeat(256)] {
        let config = load_user_yaml(&format!(
            "prometheus:\n  enabled: true\n  secret: '{secret}'\n"
        ))
        .expect("inclusive Prometheus secret boundary should load");
        assert_eq!(
            config
                .prometheus
                .secret
                .as_ref()
                .map(PrometheusSecret::expose),
            Some(secret.as_str())
        );
    }

    let invalid = [
        ("empty-prometheus-secret-marker", "''".to_string()),
        ("short-prometheus-secret-marker", "'short'".to_string()),
        (
            "long-prometheus-secret-marker",
            format!("'{}'", "x".repeat(257)),
        ),
        (
            "whitespace-prometheus-secret-marker",
            "'prometheus-secret-marker-has space-123456'".to_string(),
        ),
        (
            "control-prometheus-secret-marker",
            "\"prometheus-secret-marker-123456789\\u0001\"".to_string(),
        ),
        (
            "unicode-prometheus-secret-marker",
            "'prometheus-secret-marker-123456789界'".to_string(),
        ),
    ];
    for (case_marker, encoded_secret) in invalid {
        let error = load_user_yaml(&format!(
            "prometheus:\n  enabled: true\n  secret: {encoded_secret}\n"
        ))
        .expect_err("invalid Prometheus secret should fail startup");
        let message = error.to_string();
        assert!(
            message.contains("prometheus.secret"),
            "unexpected error: {message}"
        );
        assert!(!message.contains(case_marker));
        assert!(!message.contains(&encoded_secret));
    }
}

#[test]
fn malformed_prometheus_config_does_not_disclose_values_in_startup_errors() {
    let secret_marker = "misplaced-prometheus-secret-marker-1234567890";
    let cases = [
        (
            format!("prometheus: '{secret_marker}'\n"),
            "prometheus must be a mapping",
        ),
        (
            format!("prometheus:\n  enabled: '{secret_marker}'\n"),
            "prometheus.enabled must be a boolean",
        ),
        (
            format!("prometheus:\n  secret:\n    nested: '{secret_marker}'\n"),
            "prometheus.secret must be a string or null",
        ),
    ];

    for (yaml, expected_error) in cases {
        let error = load_user_yaml(&yaml)
            .expect_err("malformed Prometheus configuration should fail startup")
            .to_string();
        assert!(
            error.contains(expected_error),
            "unexpected startup error: {error}"
        );
        assert!(!error.contains(secret_marker));
    }
}

#[test]
fn prometheus_secret_is_loaded_from_the_user_yaml_source() {
    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
    fs::write(
        &paths.user_config_path,
        format!(
            "jwt_secret: '{TEST_JWT_SECRET}'\nsecret_encryption:\n  encryption_key: '{TEST_ENCRYPTION_KEY}'\nprometheus:\n  enabled: true\n  secret: '{DEFAULT_PROMETHEUS_SECRET}'\n"
        ),
    )
    .expect("user config should be written");

    let from_default = load_effective_config(
        &paths,
        ConfigLoadOptions {
            include_environment: false,
        },
    )
    .expect("Prometheus secret should load from user YAML");
    assert_eq!(
        from_default
            .prometheus
            .secret
            .as_ref()
            .map(PrometheusSecret::expose),
        Some(DEFAULT_PROMETHEUS_SECRET)
    );

    fs::write(
        &paths.user_config_path,
        format!(
            "jwt_secret: '{TEST_JWT_SECRET}'\nsecret_encryption:\n  encryption_key: '{TEST_ENCRYPTION_KEY}'\nprometheus:\n  enabled: true\n  secret: '{USER_PROMETHEUS_SECRET}'\n"
        ),
    )
    .expect("user config should be written");
    let from_user = load_effective_config(
        &paths,
        ConfigLoadOptions {
            include_environment: false,
        },
    )
    .expect("user Prometheus secret should override the default source");
    assert_eq!(
        from_user
            .prometheus
            .secret
            .as_ref()
            .map(PrometheusSecret::expose),
        Some(USER_PROMETHEUS_SECRET)
    );

    let debug = format!("{from_user:?}");
    let serialized = serde_yaml::to_string(&from_user).expect("config should serialize safely");
    for output in [debug, serialized] {
        assert!(!output.contains(DEFAULT_PROMETHEUS_SECRET));
        assert!(!output.contains(USER_PROMETHEUS_SECRET));
    }
}

#[test]
fn effective_config_ignores_retired_manager_credential_fields_without_reserializing_them() {
    let config =
        load_user_yaml("port: 9123\nsecret_key: retired-secret\npassword_salt: retired-salt\n")
            .expect("retired manager credential fields should be ignored");

    assert_eq!(config.port, 9123);
    let serialized = serde_yaml::to_string(&config).expect("effective config should serialize");
    assert!(!serialized.contains("secret_key"));
    assert!(!serialized.contains("password_salt"));
}

#[test]
fn effective_config_ignores_retired_provider_governance_fields() {
    let config = load_user_yaml(
        "provider_governance:\n  open_cooldown_seconds: 17\n  unknown_policy: true\n",
    )
    .expect("retired provider governance fields should be ignored");

    let serialized = serde_yaml::to_string(&config).expect("effective config should serialize");
    assert!(!serialized.contains("provider_governance"));
    assert!(!serialized.contains("open_cooldown_seconds"));
}

#[test]
fn proxy_credentials_are_available_at_runtime_but_redacted_from_diagnostics() {
    let raw_proxy = "http://operator:proxy-secret@127.0.0.1:8080";
    let config = load_user_yaml(&format!("proxy: '{raw_proxy}'\n"))
        .expect("credential-bearing proxy should load");

    assert_eq!(
        config.proxy.as_ref().map(|proxy| proxy.expose()),
        Some(raw_proxy)
    );

    let debug = format!("{config:?}");
    let serialized =
        serde_yaml::to_string(&config).expect("effective config should serialize safely");
    for output in [debug, serialized] {
        assert!(!output.contains("operator"));
        assert!(!output.contains("proxy-secret"));
        assert!(output.contains("redacted"));
    }
}

#[test]
fn effective_config_rejects_invalid_known_field_values() {
    let error = load_user_yaml("deployment:\n  mode: invalid_mode\n")
        .expect_err("invalid known enum value should be rejected");

    assert!(
        error.to_string().contains("invalid_mode"),
        "unexpected error: {error}"
    );
}

#[test]
fn manager_auth_config_accepts_exact_secure_and_loopback_origins() {
    let secure = load_user_yaml("manager_auth:\n  browser_origin: https://admin.example.com\n")
        .expect("secure browser origin should load");
    assert_eq!(
        secure.manager_auth.browser_origin.as_deref(),
        Some("https://admin.example.com")
    );

    let loopback = load_user_yaml("manager_auth:\n  browser_origin: http://127.0.0.1:29528\n")
        .expect("loopback development origin should load");
    assert_eq!(
        loopback.manager_auth.browser_origin.as_deref(),
        Some("http://127.0.0.1:29528")
    );
}

#[test]
fn manager_auth_config_rejects_insecure_or_non_origin_values() {
    for yaml in [
        "manager_auth:\n  browser_origin: http://admin.example.com\n",
        "manager_auth:\n  browser_origin: https://admin.example.com/path\n",
        "manager_auth:\n  browser_origin: https://user@admin.example.com\n",
        "manager_auth:\n  browser_origin: https://*.example.com\n",
        "manager_auth:\n  browser_origin: https://a.example,https://b.example\n",
    ] {
        let error = load_user_yaml(yaml).expect_err("invalid browser origin should fail");
        assert!(
            error.to_string().contains("manager_auth.browser_origin"),
            "unexpected error: {error}"
        );
    }
}

#[test]
fn manager_auth_config_rejects_short_jwt_secret() {
    let error =
        load_user_yaml("jwt_secret: too-short\n").expect_err("short jwt secret should fail");
    assert!(
        error.to_string().contains("jwt_secret"),
        "unexpected error: {error}"
    );
}

#[test]
fn effective_config_rejects_multi_instance_deployment_mode() {
    let error = load_user_yaml("deployment:\n  mode: multi_instance\n")
        .expect_err("multi-instance deployment must not be accepted");

    assert!(
        error.to_string().contains("multi_instance"),
        "unexpected error: {error}"
    );
}

#[test]
fn client_identity_config_uses_safe_programmatic_and_generated_defaults() {
    let programmatic = crate::config::test_support::valid_config();
    assert!(programmatic.client_identity.trusted_proxy_cidrs.is_empty());
    assert_eq!(programmatic.client_identity.max_forwarded_hops, 8);

    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
    let generated = code_default_yaml(&paths);
    assert!(generated.contains("client_identity:"));
    assert!(generated.contains("trusted_proxy_cidrs: []"));
    assert!(generated.contains("max_forwarded_hops: 8"));

    let config = load_user_yaml("").expect("omitted client identity config should use defaults");
    assert!(config.client_identity.trusted_proxy_cidrs.is_empty());
    assert_eq!(config.client_identity.max_forwarded_hops, 8);
}

#[test]
fn shutdown_defaults_overrides_report_and_reference_match_the_typed_contract() {
    let defaults = crate::config::ShutdownConfig::default();
    assert_eq!(defaults.request_grace_seconds, 60);
    assert_eq!(defaults.force_cancel_grace_seconds, 15);
    assert_eq!(defaults.total_timeout_seconds, 300);

    let omitted = load_user_yaml("").expect("omitted shutdown block should use defaults");
    assert_eq!(omitted.shutdown, defaults);

    let custom = load_user_yaml(
        "shutdown:\n  request_grace_seconds: 7\n  force_cancel_grace_seconds: 2\n  total_timeout_seconds: 30\n",
    )
    .expect("valid shutdown values should override code defaults");
    assert_eq!(custom.shutdown.request_grace_seconds, 7);
    assert_eq!(custom.shutdown.force_cancel_grace_seconds, 2);
    assert_eq!(custom.shutdown.total_timeout_seconds, 30);

    let serialized = serde_yaml::to_value(&custom).expect("effective config should serialize");
    assert_eq!(serialized["shutdown"]["request_grace_seconds"], 7);
    assert_eq!(serialized["shutdown"]["force_cancel_grace_seconds"], 2);
    assert_eq!(serialized["shutdown"]["total_timeout_seconds"], 30);

    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
    let generated = code_default_yaml(&paths);
    let generated: serde_yaml::Value =
        serde_yaml::from_str(&generated).expect("generated defaults should parse");
    assert_eq!(generated["shutdown"]["request_grace_seconds"], 60);
    assert_eq!(generated["shutdown"]["force_cancel_grace_seconds"], 15);
    assert_eq!(generated["shutdown"]["total_timeout_seconds"], 300);

    let reference = include_str!("../../../../config.example.yaml");
    assert_eq!(reference.matches("\nshutdown:\n").count(), 1);
    let reference: serde_yaml::Value =
        serde_yaml::from_str(reference).expect("tracked config example should parse");
    assert_eq!(reference["shutdown"]["request_grace_seconds"], 60);
    assert_eq!(reference["shutdown"]["force_cancel_grace_seconds"], 15);
    assert_eq!(reference["shutdown"]["total_timeout_seconds"], 300);
}

#[test]
fn shutdown_accepts_inclusive_single_field_boundaries() {
    for config in [
        crate::config::ShutdownConfig {
            request_grace_seconds: 0,
            force_cancel_grace_seconds: 1,
            total_timeout_seconds: 30,
        },
        crate::config::ShutdownConfig {
            request_grace_seconds: 0,
            force_cancel_grace_seconds: 300,
            total_timeout_seconds: 3_600,
        },
        crate::config::ShutdownConfig {
            request_grace_seconds: 0,
            force_cancel_grace_seconds: 1,
            total_timeout_seconds: 3_600,
        },
    ] {
        assert!(config.validate().is_ok(), "{config:?} should be valid");
    }

    let request_max = crate::config::ShutdownConfig {
        request_grace_seconds: 3_600,
        force_cancel_grace_seconds: 1,
        total_timeout_seconds: 3_600,
    };
    assert_eq!(
        request_max.validate().unwrap_err(),
        "shutdown.total_timeout_seconds must be greater than the sum of request_grace_seconds and force_cancel_grace_seconds"
    );
}

#[test]
fn shutdown_rejects_out_of_range_null_wrong_type_and_cross_field_values() {
    for (yaml, expected) in [
        ("shutdown: null\n", "shutdown"),
        (
            "shutdown:\n  request_grace_seconds: null\n",
            "shutdown.request_grace_seconds",
        ),
        (
            "shutdown:\n  request_grace_seconds: 3601\n",
            "shutdown.request_grace_seconds must be in 0..=3600",
        ),
        (
            "shutdown:\n  force_cancel_grace_seconds: 0\n",
            "shutdown.force_cancel_grace_seconds must be in 1..=300",
        ),
        (
            "shutdown:\n  force_cancel_grace_seconds: 301\n",
            "shutdown.force_cancel_grace_seconds must be in 1..=300",
        ),
        (
            "shutdown:\n  total_timeout_seconds: 29\n",
            "shutdown.total_timeout_seconds must be in 30..=3600",
        ),
        (
            "shutdown:\n  total_timeout_seconds: 3601\n",
            "shutdown.total_timeout_seconds must be in 30..=3600",
        ),
        (
            "shutdown:\n  request_grace_seconds: 20\n  force_cancel_grace_seconds: 10\n  total_timeout_seconds: 30\n",
            "shutdown.total_timeout_seconds must be greater than the sum of request_grace_seconds and force_cancel_grace_seconds",
        ),
        (
            "shutdown:\n  request_grace_seconds: 18446744073709551615\n  force_cancel_grace_seconds: 18446744073709551615\n  total_timeout_seconds: 18446744073709551615\n",
            "shutdown.request_grace_seconds must be in 0..=3600",
        ),
    ] {
        let error = load_user_yaml(yaml)
            .expect_err("invalid shutdown configuration must fail startup")
            .to_string();
        assert!(
            error.contains(expected),
            "unexpected error for {yaml:?}: {error}"
        );
    }
}

#[test]
fn database_io_uses_generated_defaults_and_validates_all_boundaries() {
    let programmatic = crate::config::test_support::valid_config();
    assert_eq!(programmatic.db_pool_size, 5);
    assert_eq!(programmatic.database_io.max_waiters, 64);
    assert_eq!(programmatic.database_io.queue_wait_timeout_seconds, 1);
    assert_eq!(programmatic.database_io.operation_deadline_seconds, 30);
    assert_eq!(programmatic.database_io.sqlite_busy_timeout_seconds, 5);

    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
    let generated = code_default_yaml(&paths);
    for expected in [
        "database_io:",
        "max_waiters: 64",
        "queue_wait_timeout_seconds: 1",
        "operation_deadline_seconds: 30",
        "sqlite_busy_timeout_seconds: 5",
    ] {
        assert!(generated.contains(expected), "missing {expected}");
    }

    let sample = include_str!("../../../../config.example.yaml");
    let sample: serde_yaml::Value =
        serde_yaml::from_str(sample).expect("tracked config example should parse");
    assert_eq!(sample["db_pool_size"], 5);
    assert_eq!(sample["database_io"]["max_waiters"], 64);
    assert_eq!(sample["database_io"]["queue_wait_timeout_seconds"], 1);
    assert_eq!(sample["database_io"]["operation_deadline_seconds"], 30);
    assert_eq!(sample["database_io"]["sqlite_busy_timeout_seconds"], 5);

    let boundary = load_user_yaml(
            "db_pool_size: 128\ndatabase_io:\n  max_waiters: 4096\n  queue_wait_timeout_seconds: 60\n  operation_deadline_seconds: 300\n  sqlite_busy_timeout_seconds: 60\n",
        )
        .expect("inclusive database boundaries should load");
    assert_eq!(boundary.db_pool_size, 128);
    assert_eq!(boundary.database_io.max_waiters, 4_096);

    for yaml in [
        "db_pool_size: 0\n",
        "db_pool_size: 129\n",
        "database_io:\n  max_waiters: 4097\n",
        "database_io:\n  queue_wait_timeout_seconds: 0\n",
        "database_io:\n  queue_wait_timeout_seconds: 61\n",
        "database_io:\n  operation_deadline_seconds: 0\n",
        "database_io:\n  operation_deadline_seconds: 301\n",
        "database_io:\n  sqlite_busy_timeout_seconds: 0\n",
        "database_io:\n  sqlite_busy_timeout_seconds: 61\n",
        "database_io:\n  operation_deadline_seconds: 4\n  sqlite_busy_timeout_seconds: 5\n",
        "database_io: null\n",
        "database_io:\n  max_waiters: null\n",
    ] {
        let error = load_user_yaml(yaml).expect_err("invalid database config must fail");
        assert!(
            error.to_string().contains("database_io") || error.to_string().contains("db_pool_size"),
            "unexpected error for {yaml:?}: {error}"
        );
    }
}

#[test]
fn cost_analysis_defaults_sample_and_boundaries_are_startup_validated() {
    let defaults = crate::config::CostAnalysisConfig::default();
    assert_eq!(defaults.reconciliation_batch_size, 500);
    assert_eq!(defaults.reconciliation_worker_interval_seconds, 60);
    assert_eq!(defaults.reconciliation_safety_lag_seconds, 5);

    let omitted = load_user_yaml("").expect("omitted cost analysis config should load");
    assert_eq!(omitted.cost_analysis, defaults);

    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
    let generated = code_default_yaml(&paths);
    for expected in [
        "cost_analysis:",
        "reconciliation_batch_size: 500",
        "reconciliation_worker_interval_seconds: 60",
        "reconciliation_safety_lag_seconds: 5",
    ] {
        assert!(generated.contains(expected), "missing {expected}");
    }
    assert!(!generated.contains("cost_analysis:\n  enabled:"));

    let sample: serde_yaml::Value =
        serde_yaml::from_str(include_str!("../../../../config.example.yaml"))
            .expect("tracked config example should parse");
    let sample = &sample["cost_analysis"];
    assert_eq!(sample["reconciliation_batch_size"], 500);
    assert_eq!(sample["reconciliation_worker_interval_seconds"], 60);
    assert_eq!(sample["reconciliation_safety_lag_seconds"], 5);

    let minimum = load_user_yaml(
            "cost_analysis:\n  reconciliation_batch_size: 1\n  reconciliation_worker_interval_seconds: 1\n  reconciliation_safety_lag_seconds: 0\n",
        )
        .expect("inclusive minimum Cost Analysis values should load");
    assert_eq!(minimum.cost_analysis.reconciliation_batch_size, 1);

    let maximum = load_user_yaml(
            "cost_analysis:\n  reconciliation_batch_size: 5000\n  reconciliation_worker_interval_seconds: 3600\n  reconciliation_safety_lag_seconds: 300\n",
        )
        .expect("inclusive maximum Cost Analysis values should load");
    assert_eq!(maximum.cost_analysis.reconciliation_batch_size, 5_000);

    for yaml in [
        "cost_analysis: null\n",
        "cost_analysis:\n  reconciliation_batch_size: null\n",
        "cost_analysis:\n  reconciliation_batch_size: 0\n",
        "cost_analysis:\n  reconciliation_batch_size: 5001\n",
        "cost_analysis:\n  reconciliation_worker_interval_seconds: 0\n",
        "cost_analysis:\n  reconciliation_worker_interval_seconds: 3601\n",
        "cost_analysis:\n  reconciliation_safety_lag_seconds: 301\n",
    ] {
        let error = load_user_yaml(yaml)
            .expect_err("invalid Cost Analysis configuration must fail startup");
        assert!(
            error.to_string().contains("cost_analysis"),
            "unexpected error for {yaml:?}: {error}"
        );
    }

    let no_enabled = load_user_yaml("cost_analysis:\n  enabled: false\n")
        .expect("unknown development field should remain ignored");
    assert_eq!(no_enabled.cost_analysis, defaults);
    assert!(
        !serde_yaml::to_string(&no_enabled.cost_analysis)
            .unwrap()
            .contains("enabled")
    );
}

#[test]
fn server_timezone_accepts_iana_names_and_rejects_other_syntax() {
    for value in ["UTC", "Asia/Shanghai", "America/New_York"] {
        let config = load_user_yaml(&format!("timezone: '{value}'\n"))
            .expect("valid IANA timezone should load");
        assert_eq!(config.timezone.as_deref(), Some(value));
    }
    for value in ["", " UTC", "UTC ", "+08:00", "EST", "Not/AZone"] {
        let result = load_user_yaml(&format!("timezone: '{value}'\n"));
        assert!(result.is_err(), "invalid server timezone must fail startup");
        let error = result.unwrap_err();
        assert!(error.to_string().contains("timezone"));
    }
}

#[test]
fn evidence_writer_block_and_fields_are_optional_with_finite_defaults() {
    let programmatic = crate::config::test_support::valid_config();
    let config = &programmatic.evidence_writer;
    assert_eq!(config.queue_capacity, 256);
    assert_eq!(config.max_admission_waiters, 64);
    assert_eq!(config.admission_wait_timeout_ms, 25);
    assert_eq!(config.max_buffered_bytes, 268_435_456);
    assert_eq!(config.max_persist_attempts, 3);
    assert_eq!(config.retry_initial_backoff_ms, 100);
    assert_eq!(config.retry_max_backoff_ms, 1_000);

    let omitted = load_user_yaml("").expect("omitted evidence writer block should load");
    assert_eq!(omitted.evidence_writer, *config);

    let partial = load_user_yaml("evidence_writer:\n  queue_capacity: 1024\n")
        .expect("omitted evidence writer fields should use defaults");
    assert_eq!(partial.evidence_writer.queue_capacity, 1_024);
    assert_eq!(partial.evidence_writer.max_admission_waiters, 64);
    assert_eq!(partial.evidence_writer.max_buffered_bytes, 268_435_456);
}

#[test]
fn evidence_writer_generated_default_and_sample_match_runtime_defaults() {
    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
    let generated = code_default_yaml(&paths);
    for expected in [
        "evidence_writer:",
        "queue_capacity: 256",
        "max_admission_waiters: 64",
        "admission_wait_timeout_ms: 25",
        "max_buffered_bytes: 268435456",
        "max_persist_attempts: 3",
        "retry_initial_backoff_ms: 100",
        "retry_max_backoff_ms: 1000",
    ] {
        assert!(
            generated.contains(expected),
            "generated config is missing {expected}"
        );
    }

    let sample: serde_yaml::Value =
        serde_yaml::from_str(include_str!("../../../../config.example.yaml"))
            .expect("tracked config example should parse");
    let evidence = &sample["evidence_writer"];
    assert_eq!(evidence["queue_capacity"], 256);
    assert_eq!(evidence["max_admission_waiters"], 64);
    assert_eq!(evidence["admission_wait_timeout_ms"], 25);
    assert_eq!(evidence["max_buffered_bytes"], 268_435_456);
    assert_eq!(evidence["max_persist_attempts"], 3);
    assert_eq!(evidence["retry_initial_backoff_ms"], 100);
    assert_eq!(evidence["retry_max_backoff_ms"], 1_000);
}

#[test]
fn evidence_writer_custom_values_propagate_without_aliases() {
    let config = load_user_yaml(
            "evidence_writer:\n  queue_capacity: 1024\n  max_admission_waiters: 128\n  admission_wait_timeout_ms: 50\n  max_buffered_bytes: 536870912\n  max_persist_attempts: 4\n  retry_initial_backoff_ms: 200\n  retry_max_backoff_ms: 2000\n",
        )
        .expect("custom evidence writer values should load");
    assert_eq!(config.evidence_writer.queue_capacity, 1_024);
    assert_eq!(config.evidence_writer.max_admission_waiters, 128);
    assert_eq!(config.evidence_writer.admission_wait_timeout_ms, 50);
    assert_eq!(config.evidence_writer.max_buffered_bytes, 536_870_912);
    assert_eq!(config.evidence_writer.max_persist_attempts, 4);
    assert_eq!(config.evidence_writer.retry_initial_backoff_ms, 200);
    assert_eq!(config.evidence_writer.retry_max_backoff_ms, 2_000);

    let no_alias = load_user_yaml(
            "evidence_queue_capacity: 999\nrequest_evidence_writer:\n  queue_capacity: 999\nevidence_writer:\n  future_policy: ignored\n",
        )
        .expect("unknown development fields should remain ignored");
    assert_eq!(
        no_alias.evidence_writer,
        crate::config::EvidenceWriterConfig::default()
    );
}

#[test]
fn evidence_writer_accepts_any_positive_platform_value_for_byte_budget() {
    for value in [1_usize, 268_435_456, usize::MAX] {
        let config = load_user_yaml(&format!(
            "evidence_writer:\n  max_buffered_bytes: {value}\n"
        ))
        .expect("positive platform byte budget should load");
        assert_eq!(config.evidence_writer.max_buffered_bytes, value);
    }
}

#[test]
fn evidence_writer_rejects_null_wrong_type_zero_overflow_and_invalid_relations() {
    for yaml in [
        "evidence_writer: null\n",
        "evidence_writer:\n  queue_capacity: null\n",
        "evidence_writer:\n  queue_capacity: many\n",
        "evidence_writer:\n  queue_capacity: 0\n",
        "evidence_writer:\n  queue_capacity: 65537\n",
        "evidence_writer:\n  max_admission_waiters: 0\n",
        "evidence_writer:\n  max_admission_waiters: 65537\n",
        "evidence_writer:\n  admission_wait_timeout_ms: 0\n",
        "evidence_writer:\n  admission_wait_timeout_ms: 60001\n",
        "evidence_writer:\n  max_buffered_bytes: 0\n",
        "evidence_writer:\n  max_buffered_bytes: -1\n",
        "evidence_writer:\n  max_buffered_bytes: unlimited\n",
        "evidence_writer:\n  max_buffered_bytes: 18446744073709551616\n",
        "evidence_writer:\n  max_persist_attempts: 0\n",
        "evidence_writer:\n  max_persist_attempts: 17\n",
        "evidence_writer:\n  retry_initial_backoff_ms: 0\n",
        "evidence_writer:\n  retry_max_backoff_ms: 3600001\n",
        "evidence_writer:\n  retry_initial_backoff_ms: 1000\n  retry_max_backoff_ms: 999\n",
    ] {
        let error = load_user_yaml(yaml)
            .expect_err("invalid evidence writer configuration must fail startup");
        assert!(
            error.to_string().contains("evidence_writer"),
            "unexpected error for {yaml:?}: {error}"
        );
    }
}

#[test]
fn request_artifact_defaults_yaml_and_resolved_root_match_the_contract() {
    let programmatic = crate::config::test_support::valid_config();
    let artifact = &programmatic.request_artifact;
    let local = artifact
        .local_backend()
        .expect("default backend must be Local");
    assert_eq!(local.root, None);
    assert_eq!(artifact.queue_capacity, 256);
    assert_eq!(artifact.worker_concurrency, 2);
    assert_eq!(artifact.max_buffered_plaintext_bytes, 536_870_912);
    assert_eq!(artifact.completion_timeout_seconds, 120);
    assert_eq!(artifact.shutdown_drain_timeout_seconds, 120);
    assert_eq!(artifact.orphan_grace_seconds, 3_600);
    assert_eq!(artifact.reconcile_interval_seconds, 300);
    assert_eq!(artifact.reconcile_batch_size, 128);
    assert_eq!(local.min_free_bytes, 1_073_741_824);
    assert_eq!(local.min_free_percent, 5);

    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::for_test(temp_dir.path());
    write_valid_user_config(&paths, "");
    let effective = load_effective_config(
        &paths,
        ConfigLoadOptions {
            include_environment: false,
        },
    )
    .expect("default request Artifact config should load");
    assert_eq!(
        effective
            .request_artifact
            .local_backend()
            .and_then(|local| local.root.as_deref()),
        Some(
            paths
                .persistence
                .data_dir
                .as_deref()
                .expect("test data dir should be resolved")
                .join("artifacts")
                .as_path()
        )
    );

    let generated = code_default_yaml(&paths);
    for expected in [
        "request_artifact:",
        "backend:",
        "type: LOCAL",
        "root: null",
        "queue_capacity: 256",
        "worker_concurrency: 2",
        "max_buffered_plaintext_bytes: 536870912",
        "completion_timeout_seconds: 120",
        "shutdown_drain_timeout_seconds: 120",
        "orphan_grace_seconds: 3600",
        "reconcile_interval_seconds: 300",
        "reconcile_batch_size: 128",
        "min_free_bytes: 1073741824",
        "min_free_percent: 5",
    ] {
        assert!(
            generated.contains(expected),
            "generated config is missing {expected}"
        );
    }

    let sample: serde_yaml::Value =
        serde_yaml::from_str(include_str!("../../../../config.example.yaml"))
            .expect("tracked config example should parse");
    assert_eq!(sample["max_body_size"], 104_857_600);
    assert_eq!(sample["request_artifact"]["backend"]["type"], "LOCAL");
    assert!(sample["request_artifact"]["backend"]["root"].is_null());
    assert_eq!(sample["request_artifact"]["queue_capacity"], 256);
    assert_eq!(sample["request_artifact"]["worker_concurrency"], 2);
    assert_eq!(
        sample["request_artifact"]["max_buffered_plaintext_bytes"],
        536_870_912
    );
    assert_eq!(sample["request_artifact"]["backend"]["min_free_percent"], 5);
}

#[test]
fn request_artifact_local_and_s3_yaml_are_discriminated_and_redacted() {
    let config = load_user_yaml(
            "max_body_size: 1048576\nproxy_request:\n  non_stream_response:\n    decoded_body_limit_bytes: 1048576\n  image_generation:\n    sse_framing:\n      line_limit_bytes: 1048576\n      event_limit_bytes: 1048576\n      buffer_limit_bytes: 1048576\nrequest_artifact:\n  backend:\n    type: LOCAL\n    root: /srv/cyder-artifacts\n    min_free_bytes: 1\n    min_free_percent: 50\n  queue_capacity: 65536\n  worker_concurrency: 32\n  max_buffered_plaintext_bytes: 1048576\n  completion_timeout_seconds: 3600\n  shutdown_drain_timeout_seconds: 3600\n  orphan_grace_seconds: 604800\n  reconcile_interval_seconds: 3600\n  reconcile_batch_size: 4096\n",
        )
        .expect("inclusive request Artifact boundaries should load");
    let artifact = config.request_artifact;
    let local = artifact
        .local_backend()
        .expect("explicit backend must be Local");
    assert_eq!(
        local.root.as_deref(),
        Some(std::path::Path::new("/srv/cyder-artifacts"))
    );
    assert_eq!(artifact.queue_capacity, 65_536);
    assert_eq!(artifact.worker_concurrency, 32);
    assert_eq!(artifact.max_buffered_plaintext_bytes, 1_048_576);
    assert_eq!(artifact.completion_timeout_seconds, 3_600);
    assert_eq!(artifact.shutdown_drain_timeout_seconds, 3_600);
    assert_eq!(artifact.orphan_grace_seconds, 604_800);
    assert_eq!(artifact.reconcile_interval_seconds, 3_600);
    assert_eq!(artifact.reconcile_batch_size, 4_096);
    assert_eq!(local.min_free_bytes, 1);
    assert_eq!(local.min_free_percent, 50);

    let s3 = load_user_yaml(
            "request_artifact:\n  backend:\n    type: S3\n    endpoint_url: http://secret-endpoint.internal:9000\n    region: us-east-1\n    bucket: secret-bucket\n    key_prefix: secret/prefix\n    access_key_id: secret-access\n    secret_access_key: secret-value\n",
        )
        .expect("valid explicit S3 config should load");
    assert!(s3.request_artifact.s3_backend().is_some());
    let debug = format!("{:?}", s3.request_artifact);
    let serialized =
        serde_yaml::to_string(&s3.request_artifact).expect("S3 config should serialize safely");
    for forbidden in [
        "secret-endpoint",
        "us-east-1",
        "secret-bucket",
        "secret/prefix",
        "secret-access",
        "secret-value",
    ] {
        assert!(!debug.contains(forbidden));
        assert!(!serialized.contains(forbidden));
    }
    assert!(serialized.contains("<redacted>"));
}

#[test]
fn request_artifact_rejects_invalid_types_ranges_and_cross_field_values() {
    for yaml in [
        "max_body_size: 1048575\n",
        "max_body_size: 536870913\n",
        "request_artifact: null\n",
        "request_artifact:\n  backend:\n    type: LOCAL\n    root: relative/artifacts\n",
        "request_artifact:\n  backend:\n    type: LOCAL\n    root: 123\n",
        "request_artifact:\n  queue_capacity: 0\n",
        "request_artifact:\n  queue_capacity: 65537\n",
        "request_artifact:\n  worker_concurrency: 0\n",
        "request_artifact:\n  worker_concurrency: 33\n",
        "max_body_size: 2097152\nrequest_artifact:\n  max_buffered_plaintext_bytes: 2097151\n",
        "request_artifact:\n  completion_timeout_seconds: 0\n",
        "request_artifact:\n  completion_timeout_seconds: 3601\n",
        "request_artifact:\n  shutdown_drain_timeout_seconds: 0\n",
        "request_artifact:\n  orphan_grace_seconds: 59\n",
        "request_artifact:\n  orphan_grace_seconds: 604801\n",
        "request_artifact:\n  reconcile_interval_seconds: 59\n",
        "request_artifact:\n  reconcile_interval_seconds: 3601\n",
        "request_artifact:\n  reconcile_batch_size: 0\n",
        "request_artifact:\n  reconcile_batch_size: 4097\n",
        "request_artifact:\n  backend:\n    type: LOCAL\n    min_free_bytes: 0\n",
        "request_artifact:\n  backend:\n    type: LOCAL\n    min_free_percent: 0\n",
        "request_artifact:\n  backend:\n    type: LOCAL\n    min_free_percent: 51\n",
        "request_artifact:\n  backend:\n    type: LOCAL\n    min_free_percent: five\n",
        "request_artifact:\n  backend:\n    type: LOCAL\n    min_free_bytes: 18446744073709551616\n",
        "request_artifact:\n  backend:\n    type: S3\n    endpoint_url: ftp://remote.example\n    region: us-east-1\n    bucket: bucket-name\n    access_key_id: access\n    secret_access_key: secret\n",
        "request_artifact:\n  backend:\n    type: S3\n    endpoint_url: https://s3.example.internal\n    region: us-east-1\n    bucket: bucket-name\n    access_key_id: access\n    secret_access_key: secret\n    operation_attempt_timeout_seconds: 121\n",
    ] {
        let error = load_user_yaml(yaml)
            .expect_err("invalid request Artifact configuration must fail startup");
        assert!(
            error.to_string().contains("request_artifact")
                || error.to_string().contains("max_body_size"),
            "unexpected error for {yaml:?}: {error}"
        );
    }
}

#[test]
fn request_artifact_rejects_retired_flat_local_fields_with_migration_error() {
    for field in ["local_root", "min_free_bytes", "min_free_percent"] {
        let value = if field == "local_root" {
            "/srv/artifacts"
        } else {
            "1"
        };
        let error = load_user_yaml(&format!("request_artifact:\n  {field}: {value}\n"))
            .expect_err("retired flat Artifact fields must fail startup");
        let message = error.to_string();
        assert!(message.contains(&format!("request_artifact.{field}")));
        assert!(message.contains("request_artifact.backend"));
    }
}

#[test]
fn request_artifact_plaintext_budget_covers_request_and_decoded_response_limits() {
    let exact = load_user_yaml(
            "max_body_size: 1048576\nproxy_request:\n  non_stream_response:\n    decoded_body_limit_bytes: 2097152\n  image_generation:\n    sse_framing:\n      line_limit_bytes: 1048576\n      event_limit_bytes: 2097152\n      buffer_limit_bytes: 2097152\nrequest_artifact:\n  max_buffered_plaintext_bytes: 2097152\n",
        )
        .expect("shared plaintext budget should accept the larger decoded response limit");
    assert_eq!(
        exact.request_artifact.max_buffered_plaintext_bytes,
        exact
            .proxy_request
            .non_stream_response
            .decoded_body_limit_bytes
    );

    let error = load_user_yaml(
            "max_body_size: 1048576\nproxy_request:\n  non_stream_response:\n    decoded_body_limit_bytes: 2097152\n  image_generation:\n    sse_framing:\n      line_limit_bytes: 1048576\n      event_limit_bytes: 2097152\n      buffer_limit_bytes: 2097152\nrequest_artifact:\n  max_buffered_plaintext_bytes: 2097151\n",
        )
        .expect_err("shared plaintext budget below the decoded response limit must fail startup");
    assert!(error.to_string().contains(
            "request_artifact.max_buffered_plaintext_bytes must be >= max(max_body_size, proxy_request.non_stream_response.decoded_body_limit_bytes, proxy_request.image_generation.sse_framing.buffer_limit_bytes)"
        ));
}

#[test]
fn request_artifact_s3_budget_reserves_gzip_output_headroom() {
    let maximum_capture = 1_048_576_usize;
    let required_budget = maximum_capture
        + usize::try_from(
            crate::service::artifact::gzip_worst_case_reservation(maximum_capture).unwrap(),
        )
        .unwrap();
    let backend = "  backend:\n    type: S3\n    endpoint_url: https://s3.example.internal\n    region: us-east-1\n    bucket: bucket-name\n    access_key_id: access\n    secret_access_key: secret\n";

    let error = load_user_yaml(&format!(
            "max_body_size: {maximum_capture}\nproxy_request:\n  non_stream_response:\n    decoded_body_limit_bytes: {maximum_capture}\n  image_generation:\n    sse_framing:\n      line_limit_bytes: {maximum_capture}\n      event_limit_bytes: {maximum_capture}\n      buffer_limit_bytes: {maximum_capture}\nrequest_artifact:\n{backend}  max_buffered_plaintext_bytes: {maximum_capture}\n"
        ))
        .expect_err("S3 budget without compressed-output headroom must fail startup");
    assert!(
        error
            .to_string()
            .contains("for S3 to hold the largest finite plaintext capture and its gzip output")
    );

    let config = load_user_yaml(&format!(
            "max_body_size: {maximum_capture}\nproxy_request:\n  non_stream_response:\n    decoded_body_limit_bytes: {maximum_capture}\n  image_generation:\n    sse_framing:\n      line_limit_bytes: {maximum_capture}\n      event_limit_bytes: {maximum_capture}\n      buffer_limit_bytes: {maximum_capture}\nrequest_artifact:\n{backend}  max_buffered_plaintext_bytes: {required_budget}\n"
        ))
        .expect("the exact conservative S3 memory requirement should load");
    assert_eq!(
        config.request_artifact.max_buffered_plaintext_bytes,
        required_budget
    );
}

#[test]
fn request_artifact_debug_and_errors_do_not_disclose_explicit_root() {
    let secret_root = "/srv/tenant-secret/artifacts";
    let config = load_user_yaml(&format!(
        "request_artifact:\n  backend:\n    type: LOCAL\n    root: {secret_root}\n"
    ))
    .expect("absolute request Artifact root should load");
    assert!(!format!("{:?}", config.request_artifact).contains(secret_root));

    let secret_relative = "tenant-secret/artifacts";
    let error = load_user_yaml(&format!(
        "request_artifact:\n  backend:\n    type: LOCAL\n    root: {secret_relative}\n"
    ))
    .expect_err("relative request Artifact root should fail");
    assert!(!error.to_string().contains(secret_relative));
}

#[test]
fn proxy_request_upstream_error_body_limit_uses_generated_and_runtime_default() {
    let programmatic = crate::config::test_support::valid_config();
    assert_eq!(
        programmatic.proxy_request.upstream_error_body_limit_bytes,
        65_536
    );

    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
    let generated = code_default_yaml(&paths);
    assert!(generated.contains("upstream_error_body_limit_bytes: 65536"));

    let config = load_user_yaml("").expect("omitted proxy request limit should use default");
    assert_eq!(config.proxy_request.upstream_error_body_limit_bytes, 65_536);
}

#[test]
fn proxy_request_upstream_error_body_limit_accepts_fixed_boundaries() {
    for limit in [1_024, 65_536, 1_048_576] {
        let config = load_user_yaml(&format!(
            "proxy_request:\n  upstream_error_body_limit_bytes: {limit}\n"
        ))
        .expect("in-range upstream error body limit should load");

        assert_eq!(config.proxy_request.upstream_error_body_limit_bytes, limit);
    }
}

#[test]
fn proxy_request_upstream_error_body_limit_rejects_values_outside_fixed_range() {
    for limit in [1_023, 1_048_577] {
        let error = load_user_yaml(&format!(
            "proxy_request:\n  upstream_error_body_limit_bytes: {limit}\n"
        ))
        .expect_err("out-of-range upstream error body limit must fail startup");

        assert!(
            error
                .to_string()
                .contains("upstream_error_body_limit_bytes must be in 1024..=1048576"),
            "unexpected error for {limit}: {error}"
        );
    }
}

#[test]
fn proxy_request_upstream_error_body_limit_rejects_wrong_yaml_type() {
    let error =
        load_user_yaml("proxy_request:\n  upstream_error_body_limit_bytes: sixty-four-kib\n")
            .expect_err("non-integer upstream error body limit must fail startup");

    assert!(
        error
            .to_string()
            .contains("upstream_error_body_limit_bytes"),
        "unexpected error: {error}"
    );
}

#[test]
fn timeout_policy_defaults_are_finite_and_match_the_contract() {
    let config = load_user_yaml("").expect("default timeout policy should load");
    assert_eq!(config.outbound_http.connect_timeout_seconds, 10);
    assert_eq!(config.outbound_http.auxiliary_total_timeout_seconds, 60);
    assert_eq!(config.proxy_request.timeouts.request_send_seconds, 7_200);
    assert_eq!(config.proxy_request.timeouts.first_byte_seconds, 7_200);
    assert_eq!(config.proxy_request.timeouts.response_idle_seconds, 7_200);
    assert_eq!(config.proxy_request.timeouts.total_seconds, 7_200);
}

#[test]
fn timeout_policy_accepts_exact_boundaries_without_cross_phase_ordering() {
    let config = load_user_yaml(
            "outbound_http:\n  connect_timeout_seconds: 1\n  auxiliary_total_timeout_seconds: 10\nproxy_request:\n  timeouts:\n    request_send_seconds: 86400\n    first_byte_seconds: 60\n    response_idle_seconds: 60\n    total_seconds: 300\n",
        )
        .expect("timeout boundary values should load");
    assert_eq!(config.outbound_http.connect_timeout_seconds, 1);
    assert_eq!(config.proxy_request.timeouts.request_send_seconds, 86_400);

    let config = load_user_yaml(
            "outbound_http:\n  connect_timeout_seconds: 120\n  auxiliary_total_timeout_seconds: 300\nproxy_request:\n  timeouts:\n    request_send_seconds: 60\n    first_byte_seconds: 86400\n    response_idle_seconds: 86400\n    total_seconds: 300\n",
        )
        .expect("phase values must not require a static ordering");
    assert_eq!(config.outbound_http.auxiliary_total_timeout_seconds, 300);
}

#[test]
fn timeout_policy_rejects_out_of_range_wrong_type_and_cross_field_values() {
    for yaml in [
        "outbound_http:\n  connect_timeout_seconds: 0\n",
        "outbound_http:\n  connect_timeout_seconds: 121\n",
        "outbound_http:\n  auxiliary_total_timeout_seconds: 9\n",
        "outbound_http:\n  auxiliary_total_timeout_seconds: 301\n",
        "proxy_request:\n  timeouts:\n    request_send_seconds: 59\n",
        "proxy_request:\n  timeouts:\n    total_seconds: 299\n",
        "proxy_request:\n  timeouts:\n    response_idle_seconds: ninety\n",
        "outbound_http:\n  connect_timeout_seconds: 20\n  auxiliary_total_timeout_seconds: 10\n",
    ] {
        load_user_yaml(yaml).expect_err("invalid timeout policy must fail startup");
    }
}

#[test]
fn retired_timeout_fields_fail_with_their_replacement_paths() {
    for (field, replacement) in [
        (
            "connect_timeout_seconds",
            "outbound_http.connect_timeout_seconds",
        ),
        (
            "first_byte_timeout_seconds",
            "proxy_request.timeouts.first_byte_seconds",
        ),
        (
            "total_timeout_seconds",
            "proxy_request.timeouts.total_seconds",
        ),
    ] {
        let error = load_user_yaml(&format!("proxy_request:\n  {field}: 60\n"))
            .expect_err("retired timeout field must fail startup");
        let message = error.to_string();
        assert!(message.contains(&format!("proxy_request.{field}")));
        assert!(message.contains(replacement));
    }
}

#[test]
fn tracked_config_example_contains_the_upstream_error_disclosure_limit() {
    let sample = include_str!("../../../../config.example.yaml");
    let document: serde_yaml::Value =
        serde_yaml::from_str(sample).expect("tracked config example should parse");

    assert_eq!(
        document["proxy_request"]["upstream_error_body_limit_bytes"],
        65_536
    );
}

#[test]
fn proxy_request_response_limits_use_generated_and_runtime_defaults() {
    let programmatic = crate::config::test_support::valid_config();
    assert_eq!(
        programmatic
            .proxy_request
            .non_stream_response
            .raw_body_limit_bytes,
        33_554_432
    );
    assert_eq!(
        programmatic
            .proxy_request
            .non_stream_response
            .decoded_body_limit_bytes,
        67_108_864
    );
    assert_eq!(
        programmatic.proxy_request.sse_response.line_limit_bytes,
        4_194_304
    );
    assert_eq!(
        programmatic.proxy_request.sse_response.event_limit_bytes,
        8_388_608
    );
    assert_eq!(
        programmatic.proxy_request.sse_response.buffer_limit_bytes,
        16_777_216
    );
    assert_eq!(
        programmatic.proxy_request.sse_response.frame_count_limit,
        1_000_000
    );
    assert_eq!(
        programmatic
            .proxy_request
            .sse_response
            .upstream_body_limit_bytes,
        67_108_864
    );
    assert_eq!(
        programmatic
            .proxy_request
            .sse_response
            .downstream_body_limit_bytes,
        67_108_864
    );

    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
    let generated = code_default_yaml(&paths);
    for expected in [
        "non_stream_response:",
        "raw_body_limit_bytes: 33554432",
        "decoded_body_limit_bytes: 67108864",
        "sse_response:",
        "line_limit_bytes: 4194304",
        "event_limit_bytes: 8388608",
        "buffer_limit_bytes: 16777216",
        "frame_count_limit: 1000000",
        "upstream_body_limit_bytes: 67108864",
        "downstream_body_limit_bytes: 67108864",
    ] {
        assert!(generated.contains(expected), "missing {expected}");
    }
}

#[test]
fn proxy_request_response_limits_accept_exact_boundaries() {
    for (body_limit, sse_limit, frame_limit) in [
        (1_048_576, 1_024, 1),
        (536_870_912, 536_870_912, 10_000_000),
    ] {
        let yaml = format!(
            "proxy_request:\n  upstream_error_body_limit_bytes: 1024\n  non_stream_response:\n    raw_body_limit_bytes: {body_limit}\n    decoded_body_limit_bytes: {body_limit}\n  sse_response:\n    line_limit_bytes: {sse_limit}\n    event_limit_bytes: {sse_limit}\n    buffer_limit_bytes: {sse_limit}\n    frame_count_limit: {frame_limit}\n    upstream_body_limit_bytes: {body_limit}\n    downstream_body_limit_bytes: {body_limit}\n  image_generation:\n    sse_framing:\n      line_limit_bytes: {sse_limit}\n      event_limit_bytes: {sse_limit}\n      buffer_limit_bytes: {sse_limit}\n"
        );
        let config = load_user_yaml(&yaml).expect("exact response boundaries should load");
        assert_eq!(
            config
                .proxy_request
                .non_stream_response
                .raw_body_limit_bytes,
            body_limit
        );
        assert_eq!(
            config.proxy_request.sse_response.frame_count_limit,
            frame_limit
        );
        assert_eq!(
            config.proxy_request.sse_response.upstream_body_limit_bytes,
            body_limit
        );
        assert_eq!(
            config
                .proxy_request
                .sse_response
                .downstream_body_limit_bytes,
            body_limit
        );
    }
}

#[test]
fn proxy_request_response_limits_reject_out_of_range_and_invalid_relations() {
    for yaml in [
        "proxy_request:\n  non_stream_response:\n    raw_body_limit_bytes: 1048575\n",
        "proxy_request:\n  non_stream_response:\n    decoded_body_limit_bytes: 536870913\n",
        "proxy_request:\n  sse_response:\n    line_limit_bytes: 1023\n",
        "proxy_request:\n  sse_response:\n    frame_count_limit: 10000001\n",
        "proxy_request:\n  sse_response:\n    upstream_body_limit_bytes: 1048575\n",
        "proxy_request:\n  sse_response:\n    downstream_body_limit_bytes: 536870913\n",
        "proxy_request:\n  sse_response:\n    line_limit_bytes: 4096\n    event_limit_bytes: 2048\n    buffer_limit_bytes: 8192\n",
        "proxy_request:\n  sse_response:\n    event_limit_bytes: 2097152\n    upstream_body_limit_bytes: 1048576\n",
    ] {
        load_user_yaml(yaml).expect_err("invalid response limits must fail startup");
    }
}

#[test]
fn proxy_request_response_limits_reject_wrong_yaml_types() {
    for yaml in [
        "proxy_request:\n  non_stream_response:\n    raw_body_limit_bytes: thirty-two-mib\n",
        "proxy_request:\n  sse_response:\n    frame_count_limit: one-million\n",
        "proxy_request:\n  sse_response:\n    upstream_body_limit_bytes: sixty-four-mib\n",
    ] {
        load_user_yaml(yaml).expect_err("wrong response limit types must fail startup");
    }
}

#[test]
fn tracked_config_example_contains_all_response_resource_limits() {
    let sample = include_str!("../../../../config.example.yaml");
    let document: serde_yaml::Value =
        serde_yaml::from_str(sample).expect("tracked config example should parse");
    assert_eq!(
        document["proxy_request"]["non_stream_response"]["raw_body_limit_bytes"],
        33_554_432
    );
    assert_eq!(
        document["proxy_request"]["non_stream_response"]["decoded_body_limit_bytes"],
        67_108_864
    );
    assert_eq!(
        document["proxy_request"]["sse_response"]["line_limit_bytes"],
        4_194_304
    );
    assert_eq!(
        document["proxy_request"]["sse_response"]["event_limit_bytes"],
        8_388_608
    );
    assert_eq!(
        document["proxy_request"]["sse_response"]["buffer_limit_bytes"],
        16_777_216
    );
    assert_eq!(
        document["proxy_request"]["sse_response"]["frame_count_limit"],
        1_000_000
    );
    assert_eq!(
        document["proxy_request"]["sse_response"]["upstream_body_limit_bytes"],
        67_108_864
    );
    assert_eq!(
        document["proxy_request"]["sse_response"]["downstream_body_limit_bytes"],
        67_108_864
    );
}

#[test]
fn client_identity_config_accepts_canonical_ipv4_ipv6_and_hop_boundaries() {
    for max_forwarded_hops in [1, 32] {
        let config = load_user_yaml(&format!(
                "client_identity:\n  trusted_proxy_cidrs:\n    - 10.0.0.0/8\n    - 2001:db8::/32\n  max_forwarded_hops: {max_forwarded_hops}\n"
            ))
            .expect("canonical client identity config should load");

        assert_eq!(
            config.client_identity.max_forwarded_hops,
            max_forwarded_hops
        );
        assert_eq!(
            config
                .client_identity
                .trusted_proxy_cidrs
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["10.0.0.0/8", "2001:db8::/32"]
        );
    }
}

#[test]
fn client_identity_config_rejects_invalid_noncanonical_and_duplicate_cidrs() {
    let cases = [
        (
            "client_identity:\n  trusted_proxy_cidrs: [192.0.2.1]\n",
            "explicit CIDRs",
        ),
        (
            "client_identity:\n  trusted_proxy_cidrs: [10.0.0.1/8]\n",
            "canonical network addresses",
        ),
        (
            "client_identity:\n  trusted_proxy_cidrs: [not-an-ip/24]\n",
            "invalid CIDR",
        ),
        (
            "client_identity:\n  trusted_proxy_cidrs: [10.0.0.0/8, 10.0.0.0/8]\n",
            "duplicate CIDR",
        ),
    ];

    for (yaml, expected) in cases {
        let error =
            load_user_yaml(yaml).expect_err("invalid client identity CIDR should be rejected");
        assert!(
            error.to_string().contains(expected),
            "expected {expected:?} in error: {error}"
        );
    }
}

#[test]
fn client_identity_config_rejects_out_of_range_hops_and_ignores_unknown_fields() {
    for max_forwarded_hops in [0, 33] {
        let error = load_user_yaml(&format!(
            "client_identity:\n  max_forwarded_hops: {max_forwarded_hops}\n"
        ))
        .expect_err("out-of-range forwarding hop limit should be rejected");
        assert!(
            error.to_string().contains("must be in 1..=32"),
            "unexpected error: {error}"
        );
    }

    let config = load_user_yaml(
            "client_identity:\n  trusted_proxy_cidrs: []\n  max_forwarded_hops: 12\n  future_policy: ignored\n",
        )
        .expect("unknown nested client identity fields should remain compatible");
    assert_eq!(config.client_identity.max_forwarded_hops, 12);
}

#[test]
fn client_identity_config_tracked_example_matches_safe_defaults() {
    let sample = include_str!("../../../../config.example.yaml");
    let document: serde_yaml::Value =
        serde_yaml::from_str(sample).expect("tracked config example should parse");
    let client_identity = &document["client_identity"];

    assert_eq!(
        client_identity["trusted_proxy_cidrs"],
        serde_yaml::Value::Sequence(Vec::new())
    );
    assert_eq!(
        client_identity["max_forwarded_hops"],
        serde_yaml::Value::Number(8.into())
    );
}

#[test]
fn redis_runtime_state_requires_redis_unless_memory_fallback_is_enabled() {
    let mut config = crate::config::test_support::valid_config();
    config.runtime_state.backend = crate::config::RuntimeStateBackendType::Redis;

    let error = config
        .validate_runtime_state()
        .expect_err("redis runtime state without redis must fail");
    assert_eq!(
        error,
        "runtime_state.backend=redis requires redis configuration"
    );

    config.runtime_state.fallback_to_memory = true;
    config
        .validate_runtime_state()
        .expect("explicit memory fallback should permit missing redis");
}

#[test]
fn effective_config_rejects_invalid_known_field_types() {
    let error = load_user_yaml("port: not-a-number\n")
        .expect_err("invalid known field type should be rejected");

    assert!(
        error.to_string().contains("port"),
        "unexpected error: {error}"
    );
}

#[test]
fn secret_encryption_requires_current_key_in_every_downstream_mode() {
    for yaml in [
        "port: 9123\n",
        "secret_encryption:\n  downstream_mode: one_time\n",
        "secret_encryption:\n  downstream_mode: recoverable\n",
    ] {
        let error = load_user_yaml_with_encryption_key(yaml, false)
            .expect_err("effective config without current key should fail");
        assert!(
            error
                .to_string()
                .contains("encryption_key is required for all downstream modes")
        );
        assert!(!error.to_string().contains(TEST_ENCRYPTION_KEY));
    }
}

#[test]
fn generated_default_redacts_required_key_as_null_without_bypassing_runtime_validation() {
    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));

    let generated = code_default_yaml(&paths);
    assert!(generated.contains("encryption_key: null"));
    assert!(!generated.contains(TEST_ENCRYPTION_KEY));
    fs::write(
        &paths.user_config_path,
        format!("jwt_secret: '{TEST_JWT_SECRET}'\n"),
    )
    .expect("explicit test JWT configuration should be written");

    let error = load_effective_config(
        &paths,
        ConfigLoadOptions {
            include_environment: false,
        },
    )
    .expect_err("redacted generated default must not satisfy required current key");
    assert!(
        error
            .to_string()
            .contains("encryption_key is required for all downstream modes")
    );
}

#[test]
fn tracked_config_example_marks_current_key_as_required_unusable_input() {
    let sample = include_str!("../../../../config.example.yaml");
    let document: serde_yaml::Value =
        serde_yaml::from_str(sample).expect("tracked config example should parse");
    assert_eq!(
        document["secret_encryption"]["encryption_key"], "REPLACE_WITH_64_HEX_CHARACTERS",
        "tracked example must contain an unusable master-key placeholder"
    );
    assert!(sample.contains("required before serve"));
    assert!(sample.contains("openssl rand -hex 32"));
}

#[test]
fn secret_encryption_accepts_recoverable_current_and_distinct_previous_keys() {
    let current = "000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F";
    let previous = "FFEEDDCCBBAA99887766554433221100FFEEDDCCBBAA99887766554433221100";
    let config = load_user_yaml(&format!(
            "secret_encryption:\n  downstream_mode: recoverable\n  encryption_key: '{current}'\n  previous_encryption_key: '{previous}'\n"
        ))
        .expect("valid secret encryption config should load");

    assert_eq!(
        config.secret_encryption.downstream_mode,
        crate::config::DownstreamSecretMode::Recoverable
    );
    assert!(config.secret_encryption.encryption_key().is_some());
    assert!(config.secret_encryption.has_previous_encryption_key());

    let debug = format!("{:?}", config.secret_encryption);
    let serialized =
        serde_yaml::to_string(&config).expect("effective config should serialize safely");
    for output in [debug, serialized] {
        assert!(!output.contains(current));
        assert!(!output.contains(previous));
    }
}

#[test]
fn secret_encryption_rejects_invalid_key_relationships_without_echoing_values() {
    let valid = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let cases = [
        "secret_encryption:\n  downstream_mode: recoverable\n  encryption_key: 'not-a-key'\n",
        "secret_encryption:\n  downstream_mode: recoverable\n  encryption_key: 'hex:000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
    ];
    for yaml in cases {
        let error = load_user_yaml(yaml).expect_err("invalid secret config should fail");
        assert!(!error.to_string().contains(valid));
    }

    let error = load_user_yaml_with_encryption_key(
            "secret_encryption:\n  previous_encryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
            false,
        )
        .expect_err("previous key without current key should fail");
    assert!(error.to_string().contains("requires encryption_key"));
    assert!(!error.to_string().contains(valid));

    let error = load_user_yaml(&format!(
        "secret_encryption:\n  encryption_key: '{valid}'\n  previous_encryption_key: '{valid}'\n"
    ))
    .expect_err("equal current and previous keys should fail");
    assert!(error.to_string().contains("must differ"));
    assert!(!error.to_string().contains(valid));
}

#[test]
fn legacy_default_path_has_zero_effect_for_absent_file_directory_and_unreadable_file() {
    for scenario in ["absent", "file", "directory", "unreadable"] {
        let temp_dir = tempfile::tempdir().expect("config test directory should be created");
        let paths = ConfigPaths::new(temp_dir.path().join("config.yaml"));
        write_valid_user_config(&paths, "port: 9123\n");
        let legacy = temp_dir.path().join("config.default.yaml");
        let canary = format!("legacy-default-canary-{scenario}");
        match scenario {
            "absent" => {}
            "directory" => fs::create_dir(&legacy).expect("legacy directory should be created"),
            "file" | "unreadable" => {
                fs::write(&legacy, format!("port: 65535\njwt_secret: '{canary}'\n"))
                    .expect("legacy file should be written");
                #[cfg(unix)]
                if scenario == "unreadable" {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&legacy, fs::Permissions::from_mode(0o000))
                        .expect("legacy permissions should be set");
                }
            }
            _ => unreachable!(),
        }

        let config = load_effective_config(
            &paths,
            ConfigLoadOptions {
                include_environment: false,
            },
        )
        .expect("legacy default path must have zero loader effect");
        assert_eq!(config.port, 9123);
        let safe = format!("{config:?}");
        assert!(!safe.contains(&canary));
    }
}

#[test]
fn root_reference_file_is_not_a_runtime_source_and_unfilled_placeholders_fail_by_field() {
    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::new(temp_dir.path().join("config").join("config.yaml"));
    let reference_path = temp_dir.path().join("config.example.yaml");
    fs::write(
        &reference_path,
        crate::config::spec::ConfigSpec::reference_yaml(),
    )
    .expect("reference fixture should be written");

    let absent_selected = resolve_config(
        &paths,
        ConfigLoadOptions {
            include_environment: false,
        },
    )
    .expect("missing implicit config should remain reportable");
    assert!(absent_selected.config.is_none());
    assert!(absent_selected.sources.iter().all(|source| {
        source.source.as_deref() != Some(reference_path.to_string_lossy().as_ref())
    }));
    assert!(absent_selected.diagnostics.iter().all(|diagnostic| {
        diagnostic.source.as_deref() != Some(reference_path.to_string_lossy().as_ref())
    }));

    fs::create_dir_all(paths.user_config_path.parent().unwrap())
        .expect("selected config parent should be created for the fixture");
    fs::write(
        &paths.user_config_path,
        crate::config::spec::ConfigSpec::reference_yaml(),
    )
    .expect("selected reference fixture should be written");
    let selected = resolve_config(
        &paths,
        ConfigLoadOptions {
            include_environment: false,
        },
    )
    .expect("unfilled reference should produce diagnostics");
    assert!(selected.config.is_none());
    assert!(selected.diagnostics.iter().any(|diagnostic| {
        diagnostic.field.as_deref() == Some("secret_encryption.encryption_key")
    }));
}

#[test]
fn missing_required_secrets_fail_before_runtime_directories_are_prepared() {
    let temp_dir = tempfile::tempdir().expect("config test directory should be created");
    let paths = ConfigPaths::for_test(temp_dir.path());
    let data_dir = paths
        .persistence
        .data_dir
        .as_ref()
        .expect("test data dir should resolve")
        .clone();

    let jwt_error = load_effective_config(
        &paths,
        ConfigLoadOptions {
            include_environment: false,
        },
    )
    .expect_err("missing JWT must fail resolution");
    assert!(jwt_error.to_string().contains("jwt_secret"));
    assert!(
        !data_dir.exists(),
        "pure resolution must not create data dir"
    );

    if let Some(parent) = paths.user_config_path.parent() {
        fs::create_dir_all(parent).expect("input config parent should be created by the test");
    }
    fs::write(
        &paths.user_config_path,
        format!("jwt_secret: '{TEST_JWT_SECRET}'\n"),
    )
    .expect("JWT-only input should be written");
    let encryption_error = load_effective_config(
        &paths,
        ConfigLoadOptions {
            include_environment: false,
        },
    )
    .expect_err("missing encryption key must fail resolution");
    assert!(encryption_error.to_string().contains("encryption_key"));
    assert!(!paths.persistence.db_dir.exists());
    assert!(!paths.persistence.tmp_dir.exists());
}
