use super::*;
use cyder_database::{
    api_key::ApiKeyIssuance, model_diagnostics::DiagnosticSettingsRepository as Settings,
};

async fn settings_contract(db: &TestDatabase) {
    current(db).await;
    let rt = db.runtime();
    let user=cyder_database::user_auth::UserAuthRepository::create_user(&rt,
        cyder_database::user_auth::CreateAuthenticatedUserInput {
            username:"diagnostic_audit_owner".into(),nickname:"private-consumer".into(),
            currency:AccountCurrency::Usd,opening_balance:cyder_domain::credit::ManagerAmountMicros::try_new(0).unwrap(),
            password_verifier:"$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),
            credential_epoch:uuid::Uuid::new_v4().to_string(),now_ms:1_800_000_000_000,
        }).await.unwrap();
    let key = cyder_database::user::UserKeyRepository::issue(
        &rt,
        cyder_database::user::CreateUserKeyInput {
            user_id: user.user_id,
            name: "private-diagnostic-consumer".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: 1_800_000_000_000,
        },
        &ApiKeyIssuance::new(98900, "private-consumer-hash", None),
    )
    .await
    .unwrap()
    .id;
    let before = Settings::get(&rt).await.unwrap();
    assert_eq!(before.default_api_key_id, None);
    assert_eq!(before.revision, 0);
    let at = before.updated_at.checked_add(1).unwrap();
    provider::fail_audit(db, true).await;
    let selected = Settings::update(&rt, 0, Some(key), at).await.unwrap();
    assert_eq!(selected.default_api_key_id, Some(key));
    assert_eq!(selected.revision, 1);
    let repeated = Settings::update(&rt, 1, Some(key), at + 1).await.unwrap();
    assert_eq!(
        repeated, selected,
        "the closed setting does not revise an unchanged selection"
    );
    assert!(Settings::update(&rt, 0, None, at + 2).await.is_err());
    assert_eq!(Settings::get(&rt).await.unwrap(), selected);
    let (first, second) = tokio::join!(
        Settings::update(&rt, 1, None, at + 3),
        Settings::update(&rt, 1, None, at + 4),
    );
    assert_eq!(usize::from(first.is_ok()) + usize::from(second.is_ok()), 1);
    assert_eq!(Settings::get(&rt).await.unwrap().revision, 2);
    assert_eq!(provider::count(db, "operation_audit", "1=1"), 0);
    db.runtime().close_and_drain().await;
}

async fn recovery_contract(db: &TestDatabase) {
    use cyder_domain::operation_audit::records;
    current(db).await;
    let rt = db.runtime();
    let owner = cyder_database::user_auth::UserAuthRepository::create_user(&rt,
        cyder_database::user_auth::CreateAuthenticatedUserInput {
            username: "restart_wallet_owner".into(), nickname: "Restart Owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: cyder_domain::credit::ManagerAmountMicros::try_new(9).unwrap(),
            password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),
            credential_epoch: uuid::Uuid::new_v4().to_string(), now_ms: 1_900_000_000_000,
        }).await.unwrap();
    cyder_database::user::UserWalletRepository::adjust(
        &rt,
        cyder_database::user::UserWalletAdjustmentInput {
            user_id: owner.user_id,
            operation_id: uuid::Uuid::new_v4(),
            operation: cyder_domain::credit::CreditAdjustmentOperation::Add,
            amount: cyder_domain::credit::ManagerAmountMicros::try_new(1).unwrap(),
            reason: "synthetic restart preservation".into(),
            created_at: 1_900_000_000_001,
        },
    )
    .await
    .unwrap();
    let outcomes = [
        records::SingleOutcome::Applied {
            changes: records::Changes {
                fields: vec![records::FieldChange::Name(records::ValueChange {
                    before: Some("before".into()),
                    after: Some("after".into()),
                })],
                ..Default::default()
            },
            post_commit_failure: None,
        },
        records::SingleOutcome::Failed(records::FailureReason::Conflict),
        records::SingleOutcome::Unknown {
            reason: records::UnknownReason::CommitUnconfirmed,
            known_changes: None,
        },
    ];
    for (i, outcome) in outcomes.into_iter().enumerate() {
        let context = records::RecordContext {
            id: records::EntityId::new(99100 + i as i64).unwrap(),
            occurred_at: 100,
            actor_user_id: records::EntityId::new(7).unwrap(),
            operation_kind: records::OperationKind::ProviderUpdate,
            target: records::RecordTarget {
                kind: records::TargetKind::Provider,
                id: Some(records::EntityId::new(10001).unwrap()),
            },
        };
        cyder_database::operation_audit::OperationRecordRepository::insert(
            &rt,
            context.finish(outcome).unwrap().unwrap(),
        )
        .await
        .unwrap();
    }
    let logs_sql = "SELECT CAST(id AS TEXT)||':'||CAST(occurred_at AS TEXT)||':'||CAST(actor_user_id AS TEXT)||':'||operation_kind||':'||result||':'||target_kind||':'||COALESCE(CAST(target_id AS TEXT),'GLOBAL')||':'||detail_json AS value FROM operation_audit ORDER BY id";
    let source_sql = "SELECT CAST(r.record_id AS TEXT)||':'||r.request_id||':'||d.detail_json||':'||d.billing_json AS value FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id ORDER BY r.record_id";
    let money_sql = "SELECT CAST(id AS TEXT)||':'||CAST(amount_picos AS TEXT) AS value FROM credit_transaction ORDER BY id";
    let logs_before = previous::rows(db, logs_sql);
    let source_before = previous::rows(db, source_sql);
    let money_before = previous::rows(db, money_sql);
    assert_eq!(logs_before.len(), 3);
    assert!(!money_before.is_empty());
    for _ in 0..2 {
        start(db).unwrap();
        assert_eq!(previous::markers(db).len(), 30);
        assert_eq!(previous::rows(db, logs_sql), logs_before);
        assert_eq!(previous::rows(db, source_sql), source_before);
        assert_eq!(previous::rows(db, money_sql), money_before);
        assert_eq!(
            cyder_database::user::UserRepository::get(db, owner.user_id)
                .await
                .unwrap()
                .wallet
                .amounts()
                .available(),
            10_000_000
        );
    }
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_diagnostic_selection_cas_and_noop_are_independent_of_logging() {
    settings_contract(
        &TestDatabase::new_sqlite_source16_default("diagnostic-settings-audit.sqlite").await,
    )
    .await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_diagnostic_selection_cas_and_noop_are_independent_of_logging() {
    settings_contract(&TestDatabase::new_postgres_source16(&pg_url()).await).await;
}
#[tokio::test]
async fn sqlite_restart_preserves_one_result_records_and_finance_without_stage_recovery() {
    recovery_contract(
        &TestDatabase::new_sqlite_source16_default("interrupted-execution-audit.sqlite").await,
    )
    .await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL 17 phase2 fixture"]
async fn postgres17_restart_preserves_one_result_records_and_finance_without_stage_recovery() {
    recovery_contract(&TestDatabase::new_postgres_source16(&pg_url()).await).await;
}
