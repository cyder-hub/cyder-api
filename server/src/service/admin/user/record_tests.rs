use super::*;
use crate::service::admin::model::audit_tests::current_database;
use cyder_database::user_auth::AuthRequestContext;
use cyder_domain::{
    operation_audit::records::RecordDetail,
    user::{UserOperation, UserRole, Username},
};
use diesel::{QueryableByName, sql_types::Text};
use serde_json::{Value, json};

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
fn records(url: &str) -> Vec<Value> {
    cyder_database::test_support::SqliteFixtureConnection::connect(url).unwrap().load::<Row>(
        "SELECT json_object('kind',operation_kind,'result',result,'actor',CAST(actor_user_id AS TEXT),'target',CAST(target_id AS TEXT),'detail',json(detail_json)) AS value FROM operation_audit ORDER BY id"
    ).unwrap().into_iter().map(|row| {let value:Value=serde_json::from_str(&row.value).unwrap();RecordDetail::decode(value["detail"].to_string().as_bytes()).unwrap();value}).collect()
}
fn actor(role: UserRole, permission: UserOperation) -> VerifiedOperationActor {
    VerifiedOperationActor::from_test_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: String::new(),
            role,
            session_id: 8,
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        permission,
    )
    .unwrap()
}

#[tokio::test]
async fn explicit_user_key_reveal_keeps_admin_permission_current_credential_and_no_secret_in_records()
 {
    let database = current_database("selected-user-key-reveal.sqlite").await;
    let url = database.database_url().to_owned();
    let runtime = database.runtime();
    let catalog = Arc::new(CatalogService::new(Arc::clone(&runtime), true).await);
    let config:crate::config::SecretEncryptionConfig=serde_yaml::from_str("downstream_mode: recoverable\nencryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n").unwrap();
    let service = UserAdminService::new_for_test(
        Arc::clone(&runtime),
        catalog,
        Arc::new(UserGovernanceService::new_memory(Arc::clone(&runtime))),
        Arc::new(SecretEncryptionService::from_config(&config)),
        chrono_tz::UTC,
    );
    let owner = service
        .create_user(CreateUserRequest {
            username: "selected_key_owner".into(),
            nickname: "Owner".into(),
            currency_code: AccountCurrency::Usd,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let issued = service
        .issue_key(
            owner.id,
            CreateUserKeyRequest {
                name: "Selected Key".into(),
                description: None,
                is_enabled: true,
                expires_at: None,
            },
        )
        .await
        .unwrap();
    let denied = actor(UserRole::Manager, UserOperation::GroupManagement);
    assert!(matches!(
        service
            .reveal_key_audited(&denied, owner.id, issued.key.id)
            .await,
        Err(UserAdminError::PermissionDenied)
    ));
    assert!(records(&url).is_empty());
    let permitted = actor(UserRole::Admin, UserOperation::UserManagement);
    assert_eq!(
        service
            .reveal_key_audited(&permitted, owner.id, issued.key.id)
            .await
            .unwrap()
            .api_key,
        issued.api_key
    );
    let rotated = service
        .rotate_key(owner.id, issued.key.id, issued.key.revision)
        .await
        .unwrap();
    assert_ne!(rotated.api_key, issued.api_key);
    assert_eq!(
        service
            .reveal_key_audited(&permitted, owner.id, issued.key.id)
            .await
            .unwrap()
            .api_key,
        rotated.api_key
    );
    let rows = records(&url);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row["kind"] == "USER_KEY_REVEAL"
        && row["actor"] == "7"
        && row["target"] == issued.key.id.to_string()
        && row["detail"] == json!({"content":{"kind":"SECRET_RELEASED"}})));
    assert!(
        service
            .reveal_key_audited(&permitted, owner.id + 1, issued.key.id)
            .await
            .is_err()
    );
    assert_eq!(records(&url)[2]["detail"]["content"]["reason"], "NOT_FOUND");
    cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap().batch_execute("CREATE TRIGGER user_reveal_record_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic record failure'); END;").unwrap();
    assert_eq!(
        service
            .reveal_key_audited(&permitted, owner.id, issued.key.id)
            .await
            .unwrap()
            .api_key,
        rotated.api_key
    );
    assert_eq!(records(&url).len(), 3);
    let rendered = serde_json::to_string(&records(&url)).unwrap();
    assert!(!rendered.contains(&issued.api_key));
    assert!(!rendered.contains(&rotated.api_key));
    assert!(!rendered.contains("encrypted_secret"));
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn manual_wallet_records_exact_receipt_and_posted_transaction_without_replay_or_log_coupling()
{
    let (state, url, _) =
        crate::service::admin::model::audit_tests::fixture("selected-manual-wallet.sqlite").await;
    let service = &state.admin().user;
    let owner = service
        .create_user(CreateUserRequest {
            username: "selected_wallet_owner".into(),
            nickname: "Wallet owner".into(),
            currency_code: AccountCurrency::Usd,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let permitted = actor(UserRole::Admin, UserOperation::WalletManagement);
    let operation_id = uuid::Uuid::new_v4().to_string();
    let request = |id: &str, operation, amount_micros| AdjustUserWalletRequest {
        operation_id: id.into(),
        operation,
        amount_micros,
        reason: "private manual finance reason".into(),
    };
    let saved = service
        .adjust_wallet_audited(
            permitted.clone(),
            owner.id,
            request(&operation_id, CreditAdjustmentOperation::Add, 10),
        )
        .await
        .unwrap();
    assert!(saved.created);
    assert_eq!(saved.applied_delta_picos, "10000000");
    let rows = records(&url);
    let reference = &rows[0]["detail"]["content"]["changes"]["financial"][0];
    assert_eq!(reference["adjustment_receipt_id"], operation_id);
    let posted = cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap().load::<Row>(&format!("SELECT CAST(id AS TEXT) AS value FROM credit_transaction WHERE adjustment_operation_id='{operation_id}'")).unwrap();
    assert_eq!(posted.len(), 1);
    assert_eq!(reference["transaction_id"], posted[0].value);
    assert_eq!(rows[0]["target"], owner.id.to_string());
    let replay = service
        .adjust_wallet_audited(
            permitted.clone(),
            owner.id,
            request(&operation_id, CreditAdjustmentOperation::Add, 10),
        )
        .await
        .unwrap();
    assert!(!replay.created);
    assert_eq!(records(&url).len(), 1);
    assert!(
        service
            .adjust_wallet_audited(
                permitted.clone(),
                owner.id,
                request(&operation_id, CreditAdjustmentOperation::Add, 11)
            )
            .await
            .is_err()
    );
    assert_eq!(records(&url)[1]["detail"]["content"]["reason"], "CONFLICT");
    let zero_id = uuid::Uuid::new_v4().to_string();
    let zero = service
        .adjust_wallet_audited(
            permitted.clone(),
            owner.id,
            request(&zero_id, CreditAdjustmentOperation::SetTo, 10),
        )
        .await
        .unwrap();
    assert!(zero.created);
    assert_eq!(zero.applied_delta_picos, "0");
    let rows = records(&url);
    assert_eq!(
        rows[2]["detail"]["content"]["changes"]["financial"][0]["adjustment_receipt_id"],
        zero_id
    );
    assert!(rows[2]["detail"]["content"]["changes"]["financial"][0]["transaction_id"].is_null());
    cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap().batch_execute("CREATE TRIGGER manual_wallet_record_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic record failure'); END;").unwrap();
    let final_id = uuid::Uuid::new_v4().to_string();
    service
        .adjust_wallet_audited(
            permitted,
            owner.id,
            request(&final_id, CreditAdjustmentOperation::Add, 1),
        )
        .await
        .unwrap();
    assert_eq!(
        service
            .get_user(owner.id)
            .await
            .unwrap()
            .wallet
            .available_amount_picos,
        "11000000"
    );
    assert_eq!(records(&url).len(), 3);
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("private manual finance reason")
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn management_key_commands_record_actual_changes_and_secret_actions_once() {
    let (state, url, _) =
        crate::service::admin::model::audit_tests::fixture("selected-management-keys.sqlite").await;
    let service = &state.admin().user;
    let owner = service
        .create_user(CreateUserRequest {
            username: "selected_keys_owner".into(),
            nickname: "Owner".into(),
            currency_code: AccountCurrency::Usd,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let permitted = actor(UserRole::Admin, UserOperation::UserManagement);
    let input = || CreateUserKeyRequest {
        name: "Selected managed key".into(),
        description: None,
        is_enabled: true,
        expires_at: None,
    };
    assert!(matches!(
        service
            .issue_key_audited(
                actor(UserRole::Manager, UserOperation::GroupManagement),
                owner.id,
                input()
            )
            .await,
        Err(UserAdminError::PermissionDenied)
    ));
    assert!(records(&url).is_empty());
    let issued = service
        .issue_key_audited(permitted.clone(), owner.id, input())
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "USER_KEY_CREATE");
    assert_eq!(rows[0]["target"], issued.key.id.to_string());
    assert_eq!(
        rows[0]["detail"]["content"]["changes"]["owner"],
        json!({"kind":"USER","id":owner.id.to_string()})
    );
    assert_eq!(
        rows[0]["detail"]["content"]["changes"]["secrets"],
        json!([{"field":"USER_KEY","action":"SET"}])
    );
    service
        .update_key_audited(
            permitted.clone(),
            owner.id,
            issued.key.id,
            UpdateUserKeyRequest {
                expected_revision: issued.key.revision,
                name: issued.key.name.clone(),
                description: None,
                is_enabled: true,
                expires_at: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 1);
    let updated = service
        .update_key_audited(
            permitted.clone(),
            owner.id,
            issued.key.id,
            UpdateUserKeyRequest {
                expected_revision: issued.key.revision,
                name: "Renamed managed key".into(),
                description: Some("private key description never record".into()),
                is_enabled: false,
                expires_at: Some(chrono::Utc::now().timestamp_millis() + 600_000),
            },
        )
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(
        rows[1]["detail"]["content"]["changes"]["fields"][0]["change"],
        json!({"before":"Selected managed key","after":"Renamed managed key"})
    );
    assert!(
        service
            .update_key_audited(
                permitted.clone(),
                owner.id,
                issued.key.id,
                UpdateUserKeyRequest {
                    expected_revision: issued.key.revision,
                    name: "Stale".into(),
                    description: None,
                    is_enabled: true,
                    expires_at: None
                }
            )
            .await
            .is_err()
    );
    assert_eq!(records(&url)[2]["detail"]["content"]["reason"], "CONFLICT");
    let rotated = service
        .rotate_key_audited(
            permitted.clone(),
            owner.id,
            issued.key.id,
            updated.key.revision,
        )
        .await
        .unwrap();
    let replaced = service
        .replace_key_secret_audited(
            permitted.clone(),
            owner.id,
            issued.key.id,
            rotated.key.revision,
            "cyder-selected-fixed-operator-secret".into(),
        )
        .await
        .unwrap();
    service
        .revoke_key_audited(
            permitted.clone(),
            owner.id,
            issued.key.id,
            replaced.key.revision,
        )
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(rows.len(), 6);
    for index in [3, 4] {
        assert_eq!(
            rows[index]["detail"]["content"]["changes"]["secrets"],
            json!([{"field":"USER_KEY","action":"REPLACED"}])
        );
    }
    assert_eq!(
        rows[5]["detail"]["content"]["changes"]["secrets"],
        json!([{"field":"USER_KEY","action":"CLEARED"}])
    );
    assert_eq!(
        rows[5]["detail"]["content"]["changes"]["lifecycle"],
        json!(["REVOKED"])
    );
    assert!(rows.iter().all(|row| {
        row["detail"]["content"]["changes"]
            .get("versions")
            .is_none()
    }));
    let rendered = serde_json::to_string(&rows).unwrap();
    for secret in [
        issued.api_key.as_str(),
        rotated.api_key.as_str(),
        replaced.api_key.as_str(),
        "private key description never record",
    ] {
        assert!(!rendered.contains(secret));
    }
    cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap().batch_execute("CREATE TRIGGER managed_key_record_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic record failure'); END;").unwrap();
    let saved = service
        .issue_key_audited(permitted, owner.id, input())
        .await
        .unwrap();
    assert!(service.get_key(owner.id, saved.key.id).await.is_ok());
    assert_eq!(records(&url).len(), 6);
    assert_eq!(
        service
            .get_user(owner.id)
            .await
            .unwrap()
            .wallet
            .available_amount_picos,
        "0"
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn key_policy_records_committed_values_noop_conflict_and_ignores_log_failure() {
    let (state, url, _) =
        crate::service::admin::model::audit_tests::fixture("selected-key-policy.sqlite").await;
    let service = state.user_keys();
    let admin = actor(UserRole::Admin, UserOperation::KeyPolicyManagement);
    let before = service.policy().await.unwrap();
    let after = service
        .update_policy_audited(
            admin.clone(),
            before.revision(),
            3,
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
    assert_eq!(after.max_keys_per_user(), 3);
    let rows = records(&url);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "KEY_POLICY_UPDATE");
    assert_eq!(
        rows[0]["detail"]["content"]["changes"]["fields"][0],
        json!({"field":"MAX_KEYS","change":{"before":5,"after":3}})
    );
    service
        .update_policy_audited(
            admin.clone(),
            after.revision(),
            3,
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 1);
    assert!(
        service
            .update_policy_audited(
                admin.clone(),
                before.revision(),
                4,
                chrono::Utc::now().timestamp_millis()
            )
            .await
            .is_err()
    );
    assert_eq!(records(&url)[1]["detail"]["content"]["reason"], "CONFLICT");
    cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap().batch_execute("CREATE TRIGGER policy_record_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic record failure'); END;").unwrap();
    service
        .update_policy_audited(
            admin,
            after.revision(),
            2,
            chrono::Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
    assert_eq!(service.policy().await.unwrap().max_keys_per_user(), 2);
    assert_eq!(records(&url).len(), 2);
    state.database().close_and_drain().await;
}

#[tokio::test]
async fn user_governance_records_actual_fields_and_disable_session_invalidation() {
    let (state, url, _) =
        crate::service::admin::model::audit_tests::fixture("selected-user-update.sqlite").await;
    let service = &state.admin().user;
    let user = service
        .create_user(CreateUserRequest {
            username: "selected_identity".into(),
            nickname: "Before nickname".into(),
            currency_code: AccountCurrency::Usd,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let admin = actor(UserRole::Admin, UserOperation::UserManagement);
    let input = |revision, policy_revision, nickname: &str, is_enabled| UpdateUserRequest {
        expected_revision: revision,
        expected_policy_revision: policy_revision,
        nickname: nickname.into(),
        is_enabled,
        rate_limit_rpm: Some(3),
        max_concurrent_requests: Some(2),
    };
    let changed = service
        .update_user_audited(
            &admin,
            user.id,
            input(user.revision, user.policy_revision, "New nickname", false),
        )
        .await
        .unwrap();
    assert!(!changed.is_enabled);
    let rows = records(&url);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "USER_UPDATE");
    assert_eq!(
        rows[0]["detail"]["content"]["changes"]["lifecycle"],
        json!(["SESSIONS_INVALIDATED"])
    );
    assert_eq!(
        rows[0]["detail"]["content"]["changes"]["fields"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    service
        .update_user_audited(
            &admin,
            user.id,
            input(
                changed.revision,
                changed.policy_revision,
                "New nickname",
                false,
            ),
        )
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 1);
    assert!(
        service
            .update_user_audited(
                &admin,
                user.id,
                input(user.revision, user.policy_revision, "stale", true)
            )
            .await
            .is_err()
    );
    assert_eq!(records(&url)[1]["detail"]["content"]["reason"], "CONFLICT");
    let again = service
        .update_user_audited(
            &admin,
            user.id,
            input(
                changed.revision,
                changed.policy_revision,
                "Reenabled nickname",
                true,
            ),
        )
        .await
        .unwrap();
    assert!(again.is_enabled);
    assert_eq!(again.nickname, "Reenabled nickname");
    assert_eq!(records(&url).len(), 3);
    assert_eq!(again.wallet.available_amount_picos, "0");
    assert!(
        service
            .update_user_audited(
                &admin,
                user.id,
                input(
                    again.revision,
                    again.policy_revision - 1,
                    &again.nickname,
                    true
                )
            )
            .await
            .is_err()
    );
    assert_eq!(records(&url)[3]["detail"]["content"]["reason"], "CONFLICT");
    let mut invalid = input(again.revision, again.policy_revision, &again.nickname, true);
    invalid.rate_limit_rpm = Some(0);
    assert!(
        service
            .update_user_audited(&admin, user.id, invalid)
            .await
            .is_err()
    );
    assert_eq!(
        records(&url)[4]["detail"]["content"]["reason"],
        "BUSINESS_REJECTED"
    );

    state.database().close_and_drain().await;
}

#[tokio::test]
async fn manual_plan_records_real_versions_and_grant_ids_and_skips_noop() {
    let (state, url, _) =
        crate::service::admin::model::audit_tests::fixture("selected-manual-plan.sqlite").await;
    let service = &state.admin().user;
    let user = service
        .create_user(CreateUserRequest {
            username: "selected_plan".into(),
            nickname: "Plan".into(),
            currency_code: AccountCurrency::Usd,
            opening_balance_micros: 0,
        })
        .await
        .unwrap();
    let admin = actor(UserRole::Admin, UserOperation::WalletManagement);
    let input=serde_json::from_value(json!({"expected_revision":null,"initial_enabled":false,"plan":{"mode":"FIXED_GRANT","interval":"DAILY","grant_amount_micros":10}})).unwrap();
    let plan = service
        .save_plan_audited(admin.clone(), user.id, input)
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "USER_PLAN_REPLACE");
    assert_eq!(
        rows[0]["detail"]["content"]["changes"]["versions"][0]["after"],
        plan.current_version_id.to_string()
    );
    let enabled = service
        .set_plan_enabled_audited(admin.clone(), user.id, plan.revision, true)
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["kind"], "USER_PLAN_ENABLE");
    assert!(
        rows[1]["detail"]["content"]["changes"]
            .get("versions")
            .is_none()
    );
    let link=cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap().load::<Row>(&format!("SELECT json_object('cycle_id',CAST(c.id AS TEXT),'transaction_id',CAST(t.id AS TEXT)) AS value FROM credit_replenishment_cycle c JOIN credit_transaction t ON t.replenishment_cycle_id=c.id WHERE c.user_id={}",user.id)).unwrap();
    assert_eq!(link.len(), 1);
    let link: Value = serde_json::from_str(&link[0].value).unwrap();
    let reference = &rows[1]["detail"]["content"]["changes"]["financial"][0];
    assert_eq!(reference["cycle_id"], link["cycle_id"]);
    assert_eq!(reference["transaction_id"], link["transaction_id"]);
    service
        .set_plan_enabled_audited(admin.clone(), user.id, enabled.revision, true)
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 2);
    assert!(
        service
            .set_plan_enabled_audited(admin.clone(), user.id, plan.revision, false)
            .await
            .is_err()
    );
    assert_eq!(records(&url)[2]["detail"]["content"]["reason"], "CONFLICT");
    let input=serde_json::from_value(json!({"expected_revision":enabled.revision,"initial_enabled":null,"plan":{"mode":"FIXED_GRANT","interval":"DAILY","grant_amount_micros":20}})).unwrap();
    let edited = service
        .save_plan_audited(admin.clone(), user.id, input)
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(rows.len(), 4);
    assert_eq!(
        rows[3]["detail"]["content"]["changes"]["versions"][0]["before"],
        plan.current_version_id.to_string()
    );
    assert_eq!(
        rows[3]["detail"]["content"]["changes"]["versions"][0]["after"],
        edited.current_version_id.to_string()
    );
    assert_eq!(
        service
            .get_user(user.id)
            .await
            .unwrap()
            .wallet
            .available_amount_picos,
        "10000000"
    );
    cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap().batch_execute("CREATE TRIGGER plan_record_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic record failure'); END;").unwrap();
    let off = service
        .set_plan_enabled_audited(admin, user.id, edited.revision, false)
        .await
        .unwrap();
    assert!(!off.enabled);
    assert_eq!(records(&url).len(), 4);
    state.database().close_and_drain().await;
}

#[tokio::test]
async fn plan_grant_requires_the_transaction_returned_with_the_real_cycle() {
    use cyder_database::{
        TestDatabase,
        credit_replenishment::{PlanRepository, PlanSave},
    };
    use cyder_domain::credit::{
        CreditReplenishmentInterval, CreditReplenishmentMode,
        wallet::{CreditPlanRules, CreditTerms},
    };
    let db = TestDatabase::new_sqlite_default("native-plan-grant-record.sqlite").await;
    db.execute_batch("INSERT INTO users VALUES(1,'grant-owner','Owner',TRUE,0,1,1,'user','$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture','00000000-0000-4000-8000-000000000001',1); INSERT INTO user_admission_policy VALUES(1,NULL,NULL,0,1,1); INSERT INTO credit_account VALUES(1,'USD',0,0,0,1);").await.unwrap();
    let mut write = PlanRepository::save(
        &db,
        PlanSave {
            user_id: 1,
            expected_revision: None,
            initial_enabled: Some(true),
            now: 2,
            rules: CreditPlanRules::new(
                CreditTerms::try_new(CreditReplenishmentMode::FixedGrant, 10_000_000, None)
                    .unwrap(),
                CreditReplenishmentInterval::Daily,
                chrono_tz::UTC,
            ),
        },
    )
    .await
    .unwrap();
    let transaction = write.transaction_id.unwrap();
    let changes = record::plan(&write).unwrap();
    let value = serde_json::to_value(&changes).unwrap();
    assert_eq!(
        value["financial"][0]["transaction_id"],
        transaction.to_string()
    );
    write.transaction_id = None;
    assert!(matches!(
        record::plan(&write),
        Err(cyder_domain::operation_audit::records::RecordError::InvalidChange)
    ));
    db.runtime().close_and_drain().await;
}
