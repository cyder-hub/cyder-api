//! One explicitly invoked, sequential PostgreSQL acceptance orchestrator.
//! The native storage gate does not substitute for actual Rust repositories.
//! Every child reuses only the guarded, dedicated loopback test database.

use std::{env, path::Path, process::Command};

const POSTGRES_LIBRARY_CASES: &[&str] = &[
    "channel_migration_smoke_tests::postgres_channel_baseline_installs_fifty_tables_and_rolls_back_all_owned_objects",
    "channel_migration_smoke_tests::postgres_channel_dispatched_record_requires_its_frozen_snapshot_at_transaction_boundary",
    "channel_migration_smoke_tests::postgres_channel_roots_reject_existing_foreign_current_versions_at_transaction_boundary",
    "channel_migration_smoke_tests::postgres_channel_snapshot_and_existing_credentials_survive_instance_type_switch",
    "configuration_repository_tests::postgres_current_configuration_repositories_preserve_cas_and_credential_contracts",
    "cost_analysis::tests::postgres17_shared_writer_and_exclusive_rebuild_gate_interleavings",
    "cost_usd::tests::postgres_backfill_matches_sqlite_cutoff_and_cursor_contract",
    "credit_replenishment::tests::postgres17_replenishment_cycle_matches_sqlite_atomic_contract",
    "logical_model::tests::postgres_logical_model_repository_contract",
    "logical_model_lifecycle::tests::postgres_terminal_lifecycle_repository_contract",
    "logical_public_name::tests::postgres_r53_logical_public_name_contract",
    "manager_auth::credential::tests::postgres_manager_totp_repository_matches_sqlite_contract",
    "migration_smoke_tests::postgres_complete_terminal_legacy_schema_upgrades_in_place_and_preserves_unrelated_domains",
    "migration_smoke_tests::postgres_incomplete_legacy_prefixes_are_refused_without_upgrading",
    "migration_smoke_tests::postgres_channel_loader_installs_restarts_and_preserves_financial_schema",
    "migration_smoke_tests::postgres_missing_constraints_or_disabled_fk_triggers_are_refused",
    "migration_smoke_tests::postgres_non_table_relations_and_function_only_schemas_are_not_empty",
    "rate_card::versioned_write::tests::r97_postgres_rate_card_root_and_first_version_are_atomic_and_owner_bound",
    "request_patch::tests::postgres_main_patch_repository_contract_suite",
    "request_record::tests::artifact::postgres_artifact_lifecycle_repository_matches_sqlite_contract",
    "request_record::tests::credit::postgres_admitted_credit_and_history_survive_channel_switch_and_owned_delete",
    "request_record::tests::credit::postgres_concurrent_exact_and_distinct_credit_graphs_debit_each_request_once",
    "request_record::tests::credit::postgres_current_terminal_credit_contracts",
    "request_record::tests::credit::postgres_every_credit_stage_rolls_back_and_ambiguous_retry_commits_once",
    "request_record::tests::persist::postgres_ambiguous_commit_and_retry_preserve_one_complete_current_graph",
    "request_record::tests::persist::postgres_terminal_persistence_matches_sqlite_contract",
    "request_record::tests::persist::postgres_v15_initial_usd_payload_matches_sqlite_contract",
    "request_record::tests::query::postgres_terminal_repository_matches_sqlite_contract",
    "runtime::tests::postgres_background_capacity_four_preserves_foreground_fairness",
    "runtime::tests::postgres_runtime_transactions_timeouts_and_pool_recovery_are_preserved",
    "schema::db_enum::tests::postgres_round_trip_covers_every_database_enum_mapping",
    "stat::tests::postgres_request_record_fallback_queries_preserve_snapshot_and_timing_semantics",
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

fn run_one(target: &[&str], name: &str) {
    let output = cargo_command()
        .args(target)
        .args(["--", "--ignored", "--exact", name, "--nocapture"])
        .output()
        .unwrap_or_else(|error| panic!("cannot start PostgreSQL case {name}: {error}"));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && stdout.contains("1 passed; 0 failed; 0 ignored;"),
        "PostgreSQL case must execute exactly once: {name}\n{stdout}\n{stderr}"
    );
    println!("R101_POSTGRES case={name} status=passed");
}

#[test]
#[ignore = "C6 acceptance: explicit dedicated loopback CYDER_TEST_POSTGRES_URL; sequential reset groups"]
fn r101_postgres() {
    env::var("CYDER_TEST_POSTGRES_URL")
        .expect("explicit CYDER_TEST_POSTGRES_URL must select the dedicated test database");
    // Before any repository reset, the native checker verifies loopback URL,
    // dedicated database/role, PG17 and UTF8. Failure aborts the whole target.
    let gate = Command::new("python3")
        .current_dir(root())
        .args(["scripts/schema_contract_check.py", "--backend", "postgres"])
        .output()
        .expect("native PostgreSQL checker must be available");
    assert!(
        gate.status.success()
            && String::from_utf8_lossy(&gate.stdout).contains("cases=292 status=passed"),
        "current native PG gate failed\n{}\n{}",
        String::from_utf8_lossy(&gate.stdout),
        String::from_utf8_lossy(&gate.stderr)
    );

    let listing = cargo_command()
        .args(["--lib", "--", "--ignored", "--list"])
        .output()
        .expect("list actual ignored PostgreSQL library cases");
    assert!(listing.status.success(), "PG test discovery must compile");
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
        "PG acceptance inventory changed; do not silently skip new or renamed cases"
    );
    for name in POSTGRES_LIBRARY_CASES {
        run_one(&["--lib"], name);
    }
    run_one(
        &["--test", "account_balance_postgres"],
        "account_balance_identity_and_projection_share_one_postgres_snapshot",
    );
    run_one(
        &["--test", "provider_balance_postgres"],
        "provider_balance_root_cas_and_target_filter_match_postgres",
    );
    run_one(
        &["--test", "r99_postgres"],
        "r99_postgres_terminal_schema_contract",
    );
    run_one(&["--test", "r99_capacity"], "r99_capacity");
}
