use super::*;

const PREFIXES: &[MigrationState] = &[
    MigrationState::SourceCurrent,
    MigrationState::UserFoundation,
    MigrationState::UserLogin,
    MigrationState::UserConsole,
    MigrationState::SensitiveContent,
    MigrationState::UserRoles,
    MigrationState::SelfStatistics,
    MigrationState::OperationAudit,
    MigrationState::OperationsStatistics,
    MigrationState::OperationsNotifications,
];
#[test]
fn sqlite_empty_and_each_supported_prefix_upgrade_to_85_tables_and_restart_without_summary_reads() {
    let generator = IdGenerator::new(0);
    let mut empty = SqliteConnection::establish(":memory:").unwrap();
    run_sqlite_facts_only27_boundary_for_test(&mut empty, &generator).unwrap();
    facts_only::validate_sqlite(&mut empty).unwrap();
    for (i, state) in PREFIXES
        .iter()
        .copied()
        .chain(std::iter::once(MigrationState::Summary))
        .enumerate()
    {
        let mut connection = SqliteConnection::establish(":memory:").unwrap();
        let target = if state == MigrationState::Summary {
            MigrationTarget::Summary
        } else {
            MigrationTarget::Historical(state)
        };
        run_sqlite_migrations_to_target(&mut connection, &generator, AccountCurrency::Usd, target)
            .unwrap();
        assert_eq!(
            sqlite_registered_versions(&mut connection).unwrap().len(),
            16 + i
        );
        run_sqlite_facts_only27_boundary_for_test(&mut connection, &generator).unwrap();
        assert_eq!(
            sqlite_registered_versions(&mut connection).unwrap().len(),
            27
        );
        facts_only::validate_sqlite(&mut connection).unwrap();
        run_sqlite_facts_only27_boundary_for_test(&mut connection, &generator).unwrap();
        facts_only::validate_sqlite(&mut connection).unwrap();
        validate_sqlite_foreign_keys(&mut connection).unwrap();
    }
}
#[test]
fn sqlite_same_name_different_index_rolls_back_every_drop_and_migration_marker() {
    let generator = IdGenerator::new(0);
    for (name, table) in [
        ("idx_credit_transaction_account_time", "credit_transaction"),
        ("idx_fx_fact_pair_time", "fx_rate_fact"),
        ("idx_fx_fact_effective_time", "fx_rate_fact"),
    ] {
        let mut connection = SqliteConnection::establish(":memory:").unwrap();
        run_sqlite_summary_boundary_for_test(&mut connection, &generator).unwrap();
        connection
            .batch_execute(&format!("CREATE INDEX {name} ON {table}(id)"))
            .unwrap();
        assert!(run_sqlite_facts_only27_boundary_for_test(&mut connection, &generator).is_err());
        assert_eq!(
            sqlite_migration_state(&mut connection).unwrap(),
            MigrationState::Summary
        );
        let tables=diesel::sql_query("SELECT COUNT(*) AS value FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' AND name!='__diesel_schema_migrations'").get_result::<CountRow>(&mut connection).unwrap().value;
        assert_eq!(tables, 114);
        let triggers=diesel::sql_query("SELECT COUNT(*) AS value FROM sqlite_master WHERE type='trigger' AND name LIKE 'trg_statistics_summary_%'").get_result::<CountRow>(&mut connection).unwrap().value;
        assert_eq!(triggers, 9);
        connection
            .batch_execute(&format!("DROP INDEX {name}"))
            .unwrap();
        run_sqlite_facts_only27_boundary_for_test(&mut connection, &generator).unwrap();
        facts_only::validate_sqlite(&mut connection).unwrap();
    }
}
#[test]
#[ignore = "requires named loopback PostgreSQL 17 facts-only migration database"]
fn postgres17_empty_all_prefixes_index_collisions_and_restart() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    let generator = IdGenerator::new(0);
    for state in std::iter::once(MigrationState::Empty)
        .chain(PREFIXES.iter().copied())
        .chain(std::iter::once(MigrationState::Summary))
    {
        crate::TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            "cyder_facts_migration_test",
            "postgres",
        );
        let mut connection = PgConnection::establish(&url).unwrap();
        if state != MigrationState::Empty {
            let target = if state == MigrationState::Summary {
                MigrationTarget::Summary
            } else {
                MigrationTarget::Historical(state)
            };
            run_postgres_migrations_to_target(
                &mut connection,
                &generator,
                AccountCurrency::Usd,
                target,
            )
            .unwrap();
            assert_eq!(postgres_migration_state(&mut connection).unwrap(), state);
        }
        run_postgres_facts_only27_boundary_for_test(&mut connection, &generator).unwrap();
        assert_eq!(
            postgres_registered_versions(&mut connection).unwrap().len(),
            27
        );
        facts_only::validate_postgres(&mut connection).unwrap();
        run_postgres_facts_only27_boundary_for_test(&mut connection, &generator).unwrap();
    }
    for (name, table) in [
        ("idx_credit_transaction_account_time", "credit_transaction"),
        ("idx_fx_fact_pair_time", "fx_rate_fact"),
        ("idx_fx_fact_effective_time", "fx_rate_fact"),
    ] {
        crate::TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            "cyder_facts_migration_test",
            "postgres",
        );
        let mut connection = PgConnection::establish(&url).unwrap();
        run_postgres_summary_boundary_for_test(&mut connection, &generator).unwrap();
        connection
            .batch_execute(&format!("CREATE INDEX {name} ON {table}(id)"))
            .unwrap();
        assert!(run_postgres_facts_only27_boundary_for_test(&mut connection, &generator).is_err());
        assert_eq!(
            postgres_migration_state(&mut connection).unwrap(),
            MigrationState::Summary
        );
        let tables=diesel::sql_query("SELECT COUNT(*)::bigint AS value FROM information_schema.tables WHERE table_schema=current_schema() AND table_type='BASE TABLE' AND table_name!='__diesel_schema_migrations'").get_result::<CountRow>(&mut connection).unwrap().value;
        assert_eq!(tables, 114);
        let functions=diesel::sql_query("SELECT COUNT(*)::bigint AS value FROM pg_proc p JOIN pg_namespace n ON n.oid=p.pronamespace WHERE n.nspname=current_schema() AND p.proname LIKE 'trg_statistics_summary_%_fn'").get_result::<CountRow>(&mut connection).unwrap().value;
        assert_eq!(functions, 9);
        connection
            .batch_execute(&format!("DROP INDEX {name}"))
            .unwrap();
        run_postgres_facts_only27_boundary_for_test(&mut connection, &generator).unwrap();
        facts_only::validate_postgres(&mut connection).unwrap();
    }
}
