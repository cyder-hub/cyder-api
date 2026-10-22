#[path = "fixtures/user_login_baseline/mod.rs"]
mod fixture;

use cyder_database::TestDatabase;

use fixture::foundation::accounting::snapshot::rows;

async fn assert_retained_source(database: &TestDatabase) {
    let original = fixture::install(database, fixture::Case::retained())
        .await
        .unwrap();
    let auth = fixture::auth_snapshot(database);
    let graph = fixture::source_graph(database);
    let markers = fixture::foundation::markers(database);
    assert_eq!(markers.len(), 17);
    assert_eq!(markers.last().unwrap(), fixture::SOURCE_TAIL);
    assert_eq!(
        fixture::foundation::snapshot_migrated(database)["keys"],
        original["keys"]
    );
    assert_eq!(
        fixture::foundation::snapshot_migrated(database)["acl"],
        original["acl"]
    );
    assert_eq!(
        fixture::foundation::snapshot_migrated(database)["request_key_refs"],
        original["request_key_refs"]
    );
    assert_eq!(
        fixture::foundation::snapshot_migrated(database)["usage"],
        original["usage"]
    );
    assert_eq!(
        fixture::foundation::snapshot_migrated(database)["plans"],
        original["plans"]
    );
    assert_eq!(
        fixture::foundation::snapshot_migrated(database)["cycles"],
        original["cycles"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record"
        ),
        ["6"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM api_key_version_acl_rule"
        ),
        ["1"]
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_replenishment_plan"
        ),
        ["1"]
    );
    let wallets = fixture::user_wallets(database);
    assert!(
        wallets
            .iter()
            .any(|wallet| wallet.ends_with(":USD:3000000")),
        "{wallets:?}"
    );
    assert!(
        wallets.iter().any(|wallet| wallet.ends_with(":CNY:0")),
        "{wallets:?}"
    );
    assert!(
        wallets.contains(&"debt_fixture:CNY:-2000000".to_owned()),
        "{wallets:?}"
    );
    assert_eq!(auth["sessions"].len(), 2);
    assert!(auth["sessions"][0].contains("frozen-active-session"));
    assert!(auth["sessions"][1].contains("operator-revoked"));
    assert_eq!(auth["recovery"].len(), 1);
    assert!(auth["recovery"][0].starts_with("AB10:"));
    assert!(
        !auth["recovery"]
            .iter()
            .any(|code| code.starts_with("CD20:"))
    );
    assert!(auth["credential"][0].contains(":123456:1500000000:1700000000"));
    assert_eq!(
        fixture::source_graph(database),
        graph,
        "the complete 17-step source graph must be stable on a fresh connection"
    );
    assert_eq!(fixture::auth_snapshot(database), auth);
    database.runtime().close_and_drain().await;
}

async fn assert_case_matrix(database: &TestDatabase, case: fixture::Case) {
    fixture::install(database, case).await;
    assert_eq!(fixture::foundation::markers(database).len(), 17);
    let auth = fixture::auth_snapshot(database);
    if case.initialized {
        assert_eq!(auth["credential"].len(), 1);
        assert_eq!(auth["sessions"].len(), 2);
        match case.totp {
            fixture::TotpCase::Disabled => {
                assert!(auth["credential"][0].contains(":~:~:"));
                assert!(auth["recovery"].is_empty());
            }
            fixture::TotpCase::Enabled | fixture::TotpCase::Undecryptable => {
                assert_eq!(auth["recovery"].len(), 1);
                let prefix = if matches!(case.totp, fixture::TotpCase::Enabled) {
                    "334eaa"
                } else {
                    "004eaa"
                };
                assert!(auth["credential"][0].contains(prefix));
            }
        }
    } else {
        assert!(auth.values().all(Vec::is_empty));
    }
    if !case.with_users {
        assert!(fixture::user_wallets(database).is_empty());
    }
    if case.admin_name_collision {
        assert_eq!(
            rows(
                database,
                "SELECT username AS value FROM users WHERE username='admin'"
            ),
            ["admin"]
        );
    }
    let graph = fixture::source_graph(database);
    assert_eq!(fixture::source_graph(database), graph);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_17_step_source_retains_auth_and_business_graph() {
    let database = TestDatabase::new_sqlite_source16_default("user-login-retained.sqlite").await;
    assert_retained_source(&database).await;
}

#[tokio::test]
async fn sqlite_17_step_source_covers_auth_states_and_admin_collision() {
    for (name, case) in [
        (
            "uninitialized-empty",
            fixture::Case {
                with_users: false,
                initialized: false,
                totp: fixture::TotpCase::Disabled,
                admin_name_collision: false,
            },
        ),
        (
            "uninitialized-users",
            fixture::Case {
                with_users: true,
                initialized: false,
                totp: fixture::TotpCase::Disabled,
                admin_name_collision: false,
            },
        ),
        (
            "initialized-empty",
            fixture::Case {
                with_users: false,
                initialized: true,
                totp: fixture::TotpCase::Disabled,
                admin_name_collision: false,
            },
        ),
        (
            "totp-disabled",
            fixture::Case {
                with_users: true,
                initialized: true,
                totp: fixture::TotpCase::Disabled,
                admin_name_collision: false,
            },
        ),
        (
            "totp-unavailable",
            fixture::Case {
                with_users: true,
                initialized: true,
                totp: fixture::TotpCase::Undecryptable,
                admin_name_collision: false,
            },
        ),
        (
            "admin-collision",
            fixture::Case {
                with_users: true,
                initialized: true,
                totp: fixture::TotpCase::Enabled,
                admin_name_collision: true,
            },
        ),
    ] {
        let database = TestDatabase::new_sqlite_source16_default(&format!("{name}.sqlite")).await;
        assert_case_matrix(&database, case).await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_17_step_source_retains_auth_and_business_graph() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, fixture::POSTGRES_DATABASE, "postgres");
    let database = TestDatabase::new_postgres_source16(&url).await;
    assert_retained_source(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_user_login_test"]
async fn postgres17_17_step_source_covers_auth_states_and_admin_collision() {
    let url = fixture::foundation::accounting::dedicated_postgres_url(fixture::POSTGRES_DATABASE);
    for case in [
        fixture::Case {
            with_users: false,
            initialized: false,
            totp: fixture::TotpCase::Disabled,
            admin_name_collision: false,
        },
        fixture::Case {
            with_users: true,
            initialized: false,
            totp: fixture::TotpCase::Disabled,
            admin_name_collision: false,
        },
        fixture::Case {
            with_users: false,
            initialized: true,
            totp: fixture::TotpCase::Disabled,
            admin_name_collision: false,
        },
        fixture::Case {
            with_users: true,
            initialized: true,
            totp: fixture::TotpCase::Disabled,
            admin_name_collision: false,
        },
        fixture::Case {
            with_users: true,
            initialized: true,
            totp: fixture::TotpCase::Undecryptable,
            admin_name_collision: false,
        },
        fixture::Case {
            with_users: true,
            initialized: true,
            totp: fixture::TotpCase::Enabled,
            admin_name_collision: true,
        },
    ] {
        TestDatabase::reset_dedicated_postgres17_schema(
            &url,
            fixture::POSTGRES_DATABASE,
            "postgres",
        );
        let database = TestDatabase::new_postgres_source16(&url).await;
        assert_case_matrix(&database, case).await;
    }
}
