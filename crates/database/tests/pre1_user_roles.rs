#[path = "fixtures/sensitive_content/mod.rs"]
mod previous;

use cyder_database::{
    TestDatabase,
    api_key::ApiKeyIssuance,
    runtime::DatabaseBackendKind,
    startup::StartupDatabaseConnection,
    user::{CreateUserKeyInput, UserKeyRepository},
    user_auth::{
        CreateAuthenticatedUserInput, NewUserSession, UserAuthRepository, UserAuthRepositoryError,
        UserSecurityFailurePoint, UserSecurityMutationInput, UserSessionRepository,
    },
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    user::{ExpectedUserRevisions, UserRole},
};
use previous::rows;
use std::time::Duration;

const PG_DB: &str = cyder_database::test_support::phase2_source28_postgres::DATABASE;
const NOW: i64 = 1_800_000_000;
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";

fn pg_url() -> String {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
    url
}
fn start(db: &TestDatabase) -> Result<StartupDatabaseConnection, String> {
    StartupDatabaseConnection::establish_with_id_generator_and_currency(
        db.database_url(),
        Duration::from_secs(5),
        db.runtime().id_generator().as_ref(),
        AccountCurrency::Usd,
    )
    .map_err(|e| e.to_string())
}
fn start_source27(db: &TestDatabase) -> Result<StartupDatabaseConnection, String> {
    StartupDatabaseConnection::establish_facts_only27_for_test(
        db.database_url(),
        Duration::from_secs(5),
        db.runtime().id_generator(),
    )
    .map_err(|error| error.to_string())
}
// Explicit Source20 rows for upgrade preservation; Current writers are exercised below.
async fn source20_user(db: &TestDatabase, name: &str, with_key: bool) -> i64 {
    let runtime = db.runtime();
    let generator = runtime.id_generator();
    let id = generator.generate_id();
    let account = generator.generate_id();
    let transaction = generator.generate_id();
    let mut sql=format!("BEGIN;
INSERT INTO users(id,username,nickname,is_enabled,rate_limit_rpm,max_concurrent_requests,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision,credential_created_at,credential_updated_at) VALUES({id},'{name}','{name}',TRUE,NULL,NULL,0,{ms},{ms},'user','{VERIFIER}','{epoch}',1,{NOW},{NOW});
INSERT INTO credit_account(id,user_id,currency_code,status,revision,created_at,updated_at) VALUES({account},{id},'USD','OPEN',0,{ms},{ms});
INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,created_at) VALUES({transaction},{account},'OPENING_GRANT',25000000,{ms});
INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES({account},1,25000000,0,0,{ms});",ms=NOW*1000,epoch=uuid::Uuid::new_v4());
    if with_key {
        let key = generator.generate_id();
        let hash = {
            use sha2::Digest;
            format!("{:x}", sha2::Sha256::digest(b"retained-role-key"))
        };
        sql.push_str(&format!("INSERT INTO api_key(id,user_id,current_version_id,current_name,description,revision,deleted_at,created_at,updated_at) VALUES({key},{id},{key},'retained key',NULL,0,NULL,{ms},{ms});
INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,expires_at,default_action,rate_limit_rpm,max_concurrent_requests,quota_daily_requests,quota_daily_tokens,quota_monthly_tokens,created_at) VALUES({key},{key},1,'retained key',TRUE,NULL,'DENY',NULL,NULL,NULL,NULL,NULL,{ms});
INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at,revoked_at) VALUES({key},{key},'{hash}','retained','-key',{ms},NULL);",ms=NOW*1000));
    }
    sql.push_str("COMMIT;");
    db.execute_batch(sql).await.unwrap();
    id
}

async fn install(db: &TestDatabase, steps: usize) {
    install_inner(db, steps, false).await
}
async fn install_inner(db: &TestDatabase, steps: usize, valid_provider: bool) {
    if valid_provider {
        previous::install_current_upgrade_source(db, steps.min(19)).await;
    } else {
        previous::install(db, steps.min(19)).await;
    }
    if steps == 20 {
        let sql = match db.backend() {
            DatabaseBackendKind::Sqlite => {
                include_str!("../migrations/sqlite_r102/2026-09-30-120000_sensitive_content/up.sql")
            }
            DatabaseBackendKind::Postgres => include_str!(
                "../migrations/postgres_r102/2026-09-30-120000_sensitive_content/up.sql"
            ),
        };
        db.execute_batch(format!("BEGIN; {sql} INSERT INTO __diesel_schema_migrations(version,run_on) VALUES('20260930120000',CURRENT_TIMESTAMP); COMMIT;")).await.unwrap();
    }
    assert_eq!(previous::markers(db).len(), steps);
}
async fn current(db: &TestDatabase) {
    install_inner(db, 20, true).await;
    drop(start(db).unwrap());
}
async fn create_user(db: &TestDatabase, name: &str) -> i64 {
    UserAuthRepository::create_user(
        db,
        CreateAuthenticatedUserInput {
            username: name.into(),
            nickname: name.into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(25).unwrap(),
            password_verifier: VERIFIER.into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(),
            now_ms: NOW * 1000,
        },
    )
    .await
    .unwrap()
    .user_id
}
async fn session(db: &TestDatabase, id: i64) -> i64 {
    session_with_unit(db, id, 1000).await
}
async fn session_with_unit(db: &TestDatabase, id: i64, unit: i64) -> i64 {
    let c = UserAuthRepository::load(db, id).await.unwrap();
    if unit == 1 {
        let session = db.runtime().id_generator().generate_id();
        db.execute_batch(format!("INSERT INTO user_auth_session(id,user_id,current_refresh_jti,refresh_generation,session_version,signing_key_id,credential_epoch,created_at,last_rotated_at,idle_expires_at,absolute_expires_at,revoked_at,revoked_reason) VALUES({session},{id},'{jti}',1,1,'source20-role-fixture','{epoch}',{NOW},{NOW},{idle},{absolute},NULL,NULL)",jti=uuid::Uuid::new_v4(),epoch=c.credential_epoch(),idle=NOW+3600,absolute=NOW+7200)).await.unwrap();
        return session;
    }
    UserSessionRepository::create(
        db,
        id,
        c.credential_epoch().into(),
        NOW * unit,
        NewUserSession {
            refresh_jti: uuid::Uuid::new_v4().to_string(),
            signing_key_id: "pre1-role-test".into(),
            idle_expires_at: (NOW + 3600) * unit,
            absolute_expires_at: (NOW + 7200) * unit,
        },
    )
    .await
    .unwrap()
    .unwrap()
    .id
}
fn input(id: i64, revision: i64, credential_revision: i64) -> UserSecurityMutationInput {
    UserSecurityMutationInput {
        user_id: id,
        expected: ExpectedUserRevisions {
            revision,
            credential_revision,
        },
        new_epoch: uuid::Uuid::new_v4().to_string(),
        now_ms: (NOW + 10) * 1000,
    }
}
async fn totp(db: &TestDatabase, id: i64) {
    let (cipher, nonce) = match db.backend() {
        DatabaseBackendKind::Sqlite => ("zeroblob(20)", "zeroblob(24)"),
        DatabaseBackendKind::Postgres => (
            "decode(repeat('00',20),'hex')",
            "decode(repeat('00',24),'hex')",
        ),
    };
    db.execute_batch(format!("INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,last_accepted_step,enabled_at,binding_version) VALUES({id},{cipher},{nonce},1,'{}',10,{NOW},'USER_V1'); INSERT INTO user_totp_recovery_code(user_id,code_id,code_verifier) VALUES({id},'AAAA','{VERIFIER}');", "a".repeat(64))).await.unwrap();
}

async fn management_totp_step_guard(db: &TestDatabase) {
    use cyder_database::user_auth::UserTotpRepository;
    current(db).await;
    let id = create_user(db, "management_totp").await;
    UserAuthRepository::change_user_role(db, input(id, 0, 1), UserRole::Manager)
        .await
        .unwrap();
    totp(db, id).await;
    let current = UserAuthRepository::load(db, id).await.unwrap();
    let record = UserTotpRepository::load_enabled(db, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(record.binding_version, "USER_V1");
    assert_eq!(record.last_accepted_step, 10);
    assert!(
        !UserTotpRepository::accept_step(db, id, &uuid::Uuid::new_v4().to_string(), 10, 11)
            .await
            .unwrap()
    );
    assert!(
        UserTotpRepository::accept_step(db, id, current.credential_epoch(), 10, 11)
            .await
            .unwrap()
    );
    assert!(
        !UserTotpRepository::accept_step(db, id, current.credential_epoch(), 10, 11)
            .await
            .unwrap()
    );
    assert!(
        !UserTotpRepository::accept_step(db, id, current.credential_epoch(), 10, 12)
            .await
            .unwrap()
    );
    assert_eq!(
        UserTotpRepository::load_enabled(db, id)
            .await
            .unwrap()
            .unwrap()
            .last_accepted_step,
        11
    );
    db.execute_batch(format!("UPDATE users SET is_enabled=FALSE,revision=revision+1,updated_at=updated_at+1,credential_epoch='{}' WHERE id={id}",uuid::Uuid::new_v4())).await.unwrap();
    assert!(
        UserTotpRepository::load_enabled(db, id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !UserTotpRepository::accept_step(db, id, current.credential_epoch(), 11, 12)
            .await
            .unwrap()
    );
}
fn graph(db: &TestDatabase) -> std::collections::BTreeMap<String, (Vec<String>, Vec<String>)> {
    previous::previous::source_graph(db)
}
fn assets(db: &TestDatabase) -> std::collections::BTreeMap<String, (Vec<String>, Vec<String>)> {
    let mut g = graph(db);
    g.remove("users");
    g.remove("user_auth_session");
    g
}

async fn upgrade(db: &TestDatabase, steps: usize) {
    install(db, steps).await;
    if steps == 20 {
        let id = source20_user(db, "retained_role_owner", true).await;
        session_with_unit(db, id, 1).await;
        db.execute_batch(format!("INSERT INTO user_group(id,name,default_action,is_enabled,revision,created_at,updated_at) VALUES(990002,'retained group','ALLOW',TRUE,0,{NOW},{NOW}); INSERT INTO user_group_member(user_id,group_id,created_at) VALUES({id},990002,{NOW});")).await.unwrap();
    }
    let before = graph(db);
    drop(start_source27(db).unwrap());
    assert_eq!(previous::markers(db).len(), 27);
    assert_eq!(previous::markers(db).last().unwrap(), "20261012090000");
    let after = graph(db);
    // Older origins introduce new columns and a migrated admin; the 20-step
    // origin must preserve every original table, column, row and binary byte.
    if steps == 20 {
        let source_only =
            |graph: &std::collections::BTreeMap<String, (Vec<String>, Vec<String>)>| {
                graph
                    .iter()
                    .filter(|(table, _)| {
                        !cyder_database::TestDatabase::is_retired_derived_table_for_test(table)
                            && !["operation_audit", "operation_audit_stage"]
                                .contains(&table.as_str())
                    })
                    .map(|(table, rows)| (table.clone(), rows.clone()))
                    .collect::<std::collections::BTreeMap<_, _>>()
            };
        let mut retained_after = source_only(&after);
        for table in [
            "operations_notification_settings",
            "operations_notification_gate",
            "operations_event",
            "operations_event_stage",
            "operations_notification_admission",
            "operations_notification_outbox",
            "operations_notification_attempt",
        ] {
            assert!(
                !before.contains_key(table),
                "source unexpectedly contains {table}"
            );
            let added = retained_after
                .remove(table)
                .expect("registered notification table");
            assert_eq!(
                added.1.len(),
                usize::from(matches!(
                    table,
                    "operations_notification_settings" | "operations_notification_gate"
                )),
                "initial rows in {table}"
            );
        }
        assert_eq!(retained_after, source_only(&before));
        assert_eq!(
            rows(
                db,
                "SELECT CAST(revision AS TEXT)||':'||CAST(updated_at AS TEXT) AS value FROM operations_notification_settings WHERE id=1"
            ),
            ["1:0"]
        );
        let settings = rows(
            db,
            "SELECT settings_payload AS value FROM operations_notification_settings WHERE id=1",
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&settings[0]).unwrap(),
            serde_json::json!({"revision":1,"webhook":{"enabled":false,"endpoint_configured":false,"signing_key_configured":false},"smtp":null,"rules":[]})
        );
        assert_eq!(
            rows(
                db,
                "SELECT secrets_payload AS value FROM operations_notification_settings WHERE id=1"
            ),
            ["{}"]
        );
        assert_eq!(
            rows(
                db,
                "SELECT CAST(pending_count AS TEXT)||':'||CAST(dispatching_count AS TEXT)||':'||CAST(scan_due_at AS TEXT)||':'||CAST(scan_id AS TEXT) AS value FROM operations_notification_gate WHERE id=1"
            ),
            ["0:0:0:0"]
        );
    } else {
        for (table, snapshot) in &before {
            if cyder_database::TestDatabase::is_retired_derived_table_for_test(table) {
                continue;
            }
            if [
                "users",
                "manager_credential",
                "manager_auth_instance",
                "manager_totp_recovery_code",
                "api_key_quota_rollup",
                "credit_account",
                "credit_balance_projection",
            ]
            .contains(&table.as_str())
            {
                continue;
            }
            let actual = after
                .get(table)
                .unwrap_or_else(|| panic!("retained source {steps} table {table} must exist"));
            if actual.0 == snapshot.0 {
                assert_eq!(actual, snapshot, "source {steps} {table}");
            }
        }
    }
    let stable = graph(db);
    drop(start_source27(db).unwrap());
    assert_eq!(graph(db), stable);
    if db.backend() == DatabaseBackendKind::Sqlite {
        assert!(
            rows(
                db,
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM pragma_foreign_key_check"
            )[0] == "0"
        );
    }
}
async fn migration_rollback(db: &TestDatabase) {
    install(db, 20).await;
    let id = source20_user(db, "rollback_owner", false).await;
    match db.backend() {
        DatabaseBackendKind::Sqlite=>db.execute_batch("CREATE TRIGGER trg_admin_no_delete BEFORE INSERT ON user_group BEGIN SELECT 1; END").await.unwrap(),
        DatabaseBackendKind::Postgres=>db.execute_batch("CREATE FUNCTION guard_admin_no_delete() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RETURN OLD; END $$").await.unwrap(),
    }
    let before = graph(db);
    assert!(start_source27(db).is_err());
    assert_eq!(graph(db), before);
    assert_eq!(previous::markers(db).len(), 20);
    assert!(db.execute_batch(format!("UPDATE users SET role='manager',revision=revision+1,credential_revision=credential_revision+1,credential_epoch='018fa7d8-6a00-7c9a-8f7e-111111111111' WHERE id={id}")).await.is_err(), "old role constraint must also roll back");
    assert_eq!(graph(db), before);
    db.execute_batch(match db.backend() {
        DatabaseBackendKind::Sqlite => "DROP TRIGGER trg_admin_no_delete",
        DatabaseBackendKind::Postgres => "DROP FUNCTION guard_admin_no_delete()",
    })
    .await
    .unwrap();
    drop(start_source27(db).unwrap());
    assert_eq!(previous::markers(db).len(), 27);
}
async fn constraints(db: &TestDatabase) {
    current(db).await;
    let id = create_user(db, "role_constraints").await;
    for sql in [
        "UPDATE users SET is_enabled=FALSE WHERE role='admin'".into(),
        "DELETE FROM users WHERE role='admin'".into(),
        "UPDATE users SET role='user',revision=revision+1,credential_revision=credential_revision+1,credential_epoch='018fa7d8-6a00-7c9a-8f7e-111111111111' WHERE role='admin'".into(),
        format!("UPDATE users SET role='manager' WHERE id={id}"),
        format!("UPDATE users SET role='manager',revision=revision+1,credential_revision=credential_revision+1 WHERE id={id}"),
        format!("UPDATE users SET role='manager',revision=revision+1,credential_epoch='018fa7d8-6a00-7c9a-8f7e-111111111111' WHERE id={id}"),
        format!("UPDATE users SET role='manager',credential_revision=credential_revision+1,credential_epoch='018fa7d8-6a00-7c9a-8f7e-111111111111' WHERE id={id}"),
        format!("UPDATE users SET role='owner' WHERE id={id}"),
        format!("UPDATE users SET username='renamed' WHERE id={id}"),
        format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision,credential_created_at,credential_updated_at) VALUES(990000,'extra_admin','Admin',TRUE,0,{NOW},{NOW},'admin','{VERIFIER}','018fa7d8-6a00-7c9a-8f7e-111111111111',1,{NOW},{NOW})"),
    ] {
        let before=graph(db);assert!(db.execute_batch(sql.clone()).await.is_err(),"must reject {sql}");assert_eq!(graph(db),before);
    }
    let promoted = UserAuthRepository::change_user_role(db, input(id, 0, 1), UserRole::Manager)
        .await
        .unwrap();
    assert_eq!(promoted.role, UserRole::Manager);
    assert!(
        db.execute_batch(format!("UPDATE users SET is_enabled=FALSE WHERE id={id}"))
            .await
            .is_err()
    );
    totp(db, id).await; // manager TOTP; ordinary enabled User also owns TOTP.
    let other = create_user(db, "totp_user").await;
    totp(db, other).await;
    let disabled = create_user(db, "disabled_totp").await;
    UserAuthRepository::disable_user(
        db,
        disabled,
        0,
        uuid::Uuid::new_v4().to_string(),
        (NOW + 10) * 1000,
    )
    .await
    .unwrap();
    let (cipher, nonce) = match db.backend() {
        DatabaseBackendKind::Sqlite => ("zeroblob(20)", "zeroblob(24)"),
        DatabaseBackendKind::Postgres => (
            "decode(repeat('00',20),'hex')",
            "decode(repeat('00',24),'hex')",
        ),
    };
    assert!(db.execute_batch(format!("INSERT INTO user_totp(user_id,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,last_accepted_step,enabled_at,binding_version) VALUES({disabled},{cipher},{nonce},1,'{}',10,{NOW},'USER_V1')","a".repeat(64))).await.is_err());
    assert!(
        db.execute_batch(format!(
            "UPDATE user_totp SET user_id={other} WHERE user_id={id}"
        ))
        .await
        .is_err()
    );
    let reset = UserAuthRepository::reset_user_password(
        db,
        id,
        2,
        VERIFIER.into(),
        uuid::Uuid::new_v4().to_string(),
        (NOW + 10) * 1000,
    )
    .await
    .unwrap();
    assert_eq!(reset, 3);
    assert_eq!(
        rows(
            db,
            &format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_totp WHERE user_id={id}")
        ),
        ["1"]
    );
    UserAuthRepository::disable_user(
        db,
        id,
        1,
        uuid::Uuid::new_v4().to_string(),
        (NOW + 10) * 1000,
    )
    .await
    .unwrap();
}
async fn commands(db: &TestDatabase) {
    current(db).await;
    let id = create_user(db, "role_commands").await;
    let first_session = session(db, id).await;
    session(db, id).await;
    let key = UserKeyRepository::issue(
        db,
        CreateUserKeyInput {
            user_id: id,
            name: "role key".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: NOW * 1000,
        },
        &ApiKeyIssuance::new(
            db.runtime().id_generator().generate_id(),
            "cyder-role-synthetic-key",
            None,
        ),
    )
    .await
    .unwrap();
    db.execute_batch(format!("INSERT INTO user_group(id,name,description,default_action,is_enabled,revision,created_at,updated_at) VALUES(990001,'role group',NULL,'ALLOW',TRUE,0,{NOW},{NOW}); INSERT INTO user_group_member(user_id,group_id) VALUES({id},990001);")).await.unwrap();
    totp(db, id).await;
    let retained = assets(db);
    let old = UserAuthRepository::load(db, id).await.unwrap();
    let result = UserAuthRepository::change_user_role(db, input(id, 0, 1), UserRole::Manager)
        .await
        .unwrap();
    assert!(result.changed);
    assert_eq!(
        result.replaced_credential_epoch(),
        Some(old.credential_epoch())
    );
    assert!(!format!("{result:?}").contains(old.credential_epoch()));
    assert_eq!(result.revoked_sessions, 2);
    assert_eq!((result.revision, result.credential_revision), (1, 2));
    assert_eq!(assets(db), retained);
    let promoted = UserAuthRepository::load(db, id).await.unwrap();
    assert_eq!(promoted.role(), UserRole::Manager);
    assert_eq!(promoted.password_verifier(), old.password_verifier());
    assert_ne!(promoted.credential_epoch(), old.credential_epoch());
    assert_eq!(
        rows(
            db,
            &format!(
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_auth_session WHERE user_id={id} AND revoked_at IS NOT NULL"
            )
        ),
        ["2"]
    );
    assert!(
        UserSessionRepository::get_owned(db, id, first_session)
            .await
            .unwrap()
            .unwrap()
            .revoked_at
            .is_some()
    );
    assert_eq!(
        rows(
            db,
            &format!(
                "SELECT CAST(user_id AS TEXT) AS value FROM api_key WHERE id={}",
                key.id
            )
        ),
        [id.to_string()]
    );
    let active = session(db, id).await;
    let before = graph(db);
    let noop = UserAuthRepository::change_user_role(db, input(id, 1, 2), UserRole::Manager)
        .await
        .unwrap();
    assert!(!noop.changed);
    assert_eq!(noop.replaced_credential_epoch(), None);
    assert_eq!(noop.revoked_sessions, 0);
    assert_eq!(graph(db), before);
    assert!(matches!(
        UserAuthRepository::change_user_role(db, input(id, 0, 2), UserRole::Manager).await,
        Err(UserAuthRepositoryError::UserRevisionConflict)
    ));
    assert!(matches!(
        UserAuthRepository::change_user_role(db, input(id, 1, 1), UserRole::Manager).await,
        Err(UserAuthRepositoryError::CredentialRevisionConflict)
    ));
    assert!(matches!(
        UserAuthRepository::change_user_role(db, input(id, 1, 2), UserRole::Admin).await,
        Err(UserAuthRepositoryError::AdministratorTarget)
    ));
    assert_eq!(graph(db), before);
    for fail in [
        UserSecurityFailurePoint::AfterUser,
        UserSecurityFailurePoint::AfterSessionRevocation,
    ] {
        assert!(
            UserAuthRepository::change_user_role_with_failure(
                db,
                input(id, 1, 2),
                UserRole::User,
                fail
            )
            .await
            .is_err()
        );
        assert_eq!(graph(db), before);
    }
    let demoted = UserAuthRepository::change_user_role(db, input(id, 1, 2), UserRole::User)
        .await
        .unwrap();
    assert_eq!((demoted.revision, demoted.credential_revision), (2, 3));
    assert_eq!(assets(db), retained);
    assert!(
        UserSessionRepository::get_owned(db, id, active)
            .await
            .unwrap()
            .unwrap()
            .revoked_at
            .is_some()
    );
}
async fn clear_totp(db: &TestDatabase) {
    current(db).await;
    let id = create_user(db, "totp_clear").await;
    session(db, id).await;
    totp(db, id).await;
    let before = graph(db);
    for fail in [
        UserSecurityFailurePoint::AfterUser,
        UserSecurityFailurePoint::AfterTotpDelete,
        UserSecurityFailurePoint::AfterSessionRevocation,
    ] {
        assert!(
            UserAuthRepository::clear_user_totp_with_failure(db, input(id, 0, 1), fail)
                .await
                .is_err()
        );
        assert_eq!(graph(db), before);
    }
    assert!(matches!(
        UserAuthRepository::clear_user_totp(db, input(id, 1, 1)).await,
        Err(UserAuthRepositoryError::UserRevisionConflict)
    ));
    assert!(matches!(
        UserAuthRepository::clear_user_totp(db, input(id, 0, 2)).await,
        Err(UserAuthRepositoryError::CredentialRevisionConflict)
    ));
    assert_eq!(graph(db), before);
    let old_epoch = UserAuthRepository::load(db, id)
        .await
        .unwrap()
        .credential_epoch()
        .to_owned();
    let cleared = UserAuthRepository::clear_user_totp(db, input(id, 0, 1))
        .await
        .unwrap();
    assert!(cleared.changed);
    assert_eq!(
        cleared.replaced_credential_epoch(),
        Some(old_epoch.as_str())
    );
    assert_eq!(cleared.revoked_sessions, 1);
    assert_eq!((cleared.revision, cleared.credential_revision), (1, 2));
    for table in ["user_totp", "user_totp_recovery_code"] {
        assert_eq!(
            rows(
                db,
                &format!("SELECT CAST(COUNT(*) AS TEXT) AS value FROM {table} WHERE user_id={id}")
            ),
            ["0"]
        );
    }
    session(db, id).await;
    let before = graph(db);
    assert!(
        !UserAuthRepository::clear_user_totp(db, input(id, 1, 2))
            .await
            .unwrap()
            .changed
    );
    assert_eq!(graph(db), before);
    let admin = rows(
        db,
        "SELECT CAST(id AS TEXT) AS value FROM users WHERE role='admin'",
    )[0]
    .parse()
    .unwrap();
    assert!(matches!(
        UserAuthRepository::clear_user_totp(db, input(admin, 0, 1)).await,
        Err(UserAuthRepositoryError::AdministratorTarget)
    ));
    assert_eq!(graph(db), before);
}
async fn races(db: &TestDatabase) {
    current(db).await;
    for order in 0..3 {
        let id = create_user(db, &format!("race_{order}")).await;
        session(db, id).await;
        totp(db, id).await;
        let (a, b, c) = tokio::join!(
            UserAuthRepository::change_user_role(db, input(id, 0, 1), UserRole::Manager),
            UserAuthRepository::clear_user_totp(db, input(id, 0, 1)),
            UserAuthRepository::reset_user_password(
                db,
                id,
                1,
                VERIFIER.into(),
                uuid::Uuid::new_v4().to_string(),
                (NOW + 10) * 1000
            ),
        );
        assert_eq!(
            usize::from(a.is_ok()) + usize::from(b.is_ok()) + usize::from(c.is_ok()),
            1
        );
        for error in [a.err(), b.err(), c.err()].into_iter().flatten() {
            assert!(
                matches!(
                    error,
                    UserAuthRepositoryError::UserRevisionConflict
                        | UserAuthRepositoryError::CredentialRevisionConflict
                ),
                "explicit conflict: {error}"
            );
        }
        assert_eq!(
            UserAuthRepository::load(db, id)
                .await
                .unwrap()
                .credential_revision(),
            2
        );
        assert_eq!(
            rows(
                db,
                &format!(
                    "SELECT CAST(COUNT(*) AS TEXT) AS value FROM user_auth_session WHERE user_id={id} AND revoked_at IS NULL"
                )
            ),
            ["0"]
        );
    }
}

#[tokio::test]
async fn sqlite_supported_origins_upgrade_preserves_history() {
    for steps in 16..=20 {
        let db =
            TestDatabase::new_sqlite_source16_default(&format!("role-origin-{steps}.sqlite")).await;
        upgrade(&db, steps).await;
        db.runtime().close_and_drain().await;
    }
    let db = TestDatabase::new_sqlite_source16_default("role-empty.sqlite").await;
    drop(start(&db).unwrap());
    assert_eq!(previous::markers(&db).len(), 32);
    db.runtime().close_and_drain().await;
}
macro_rules! sqlite_case {
    ($name:ident,$body:ident) => {
        #[tokio::test]
        async fn $name() {
            let db =
                TestDatabase::new_sqlite_source16_default(concat!(stringify!($name), ".sqlite"))
                    .await;
            $body(&db).await;
            db.runtime().close_and_drain().await;
        }
    };
}
sqlite_case!(sqlite_role_constraints, constraints);
sqlite_case!(sqlite_role_commands_preserve_assets_and_noop, commands);
sqlite_case!(sqlite_clear_totp_is_atomic_and_versioned, clear_totp);
sqlite_case!(sqlite_role_password_totp_concurrency_has_one_winner, races);
sqlite_case!(sqlite_migration_failure_rolls_back, migration_rollback);
sqlite_case!(
    sqlite_management_totp_step_guard,
    management_totp_step_guard
);

#[tokio::test]
#[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
async fn postgres17_supported_origins_upgrade_preserves_history() {
    let url = pg_url();
    for steps in 16..=20 {
        TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DB, "postgres");
        let db = TestDatabase::new_postgres_source16(&url).await;
        upgrade(&db, steps).await;
        db.runtime().close_and_drain().await;
    }
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DB, "postgres");
    let db = TestDatabase::new_postgres_source16(&url).await;
    drop(start(&db).unwrap());
    assert_eq!(previous::markers(&db).len(), 32);
    db.runtime().close_and_drain().await;
}
macro_rules! postgres_case {
    ($name:ident,$body:ident) => {
        #[tokio::test]
        #[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
        async fn $name() {
            let url = pg_url();
            TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DB, "postgres");
            let db = TestDatabase::new_postgres_source16(&url).await;
            $body(&db).await;
            db.runtime().close_and_drain().await;
        }
    };
}
postgres_case!(postgres17_role_constraints, constraints);
postgres_case!(postgres17_role_commands_preserve_assets_and_noop, commands);
postgres_case!(postgres17_clear_totp_is_atomic_and_versioned, clear_totp);
postgres_case!(
    postgres17_role_password_totp_concurrency_has_one_winner,
    races
);
postgres_case!(postgres17_migration_failure_rolls_back, migration_rollback);
postgres_case!(
    postgres17_management_totp_step_guard,
    management_totp_step_guard
);
