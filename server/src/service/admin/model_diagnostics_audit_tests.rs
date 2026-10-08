use super::*;
use crate::service::admin::model::audit_tests::current_database;
use cyder_database::{
    api_key::ApiKeyIssuance,
    user::{CreateUserKeyInput, UserKeyRepository},
    user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
};
use cyder_domain::{
    credit::{AccountCurrency, ManagerAmountMicros},
    user::{UserIdentity, UserOperation, UserRole},
};
use diesel::{QueryableByName, sql_types::Text};
#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
fn rows(url: &str, sql: &str) -> Vec<String> {
    cyder_database::test_support::SqliteFixtureConnection::connect(url)
        .unwrap()
        .load::<Row>(sql)
        .unwrap()
        .into_iter()
        .map(|r| r.value)
        .collect()
}
async fn contract(cancel: bool) {
    let db = current_database(if cancel {
        "diagnostic-settings-owner.sqlite"
    } else {
        "diagnostic-settings-saved.sqlite"
    })
    .await;
    let now = Utc::now().timestamp_millis();
    let user=UserAuthRepository::create_user(&db.runtime(),CreateAuthenticatedUserInput {
        username:"diagnostic_settings_owner".into(),nickname:"private-consumer".into(),currency:AccountCurrency::Usd,opening_balance:ManagerAmountMicros::try_new(0).unwrap(),
        password_verifier:"$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),credential_epoch:uuid::Uuid::new_v4().to_string(),now_ms:now,now_sec:now/1000,
    }).await.unwrap();
    let key = UserKeyRepository::issue(
        &db.runtime(),
        CreateUserKeyInput {
            user_id: user.user_id,
            name: "private-key".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: now,
        },
        &ApiKeyIssuance::new(99800, "private-key-hash", None),
    )
    .await
    .unwrap();
    let catalog = Arc::new(crate::service::catalog::CatalogService::new(db.runtime(), true).await);
    let runner = Arc::new(AdminMutationRunner::new(catalog));
    let service = ModelDiagnosticsAdminService::new(Arc::clone(&runner));
    let gate = runner.pause_before_effects_for_test();
    let actor = VerifiedOperationActor::from_verified_identity(
        UserIdentity::try_new(7, "operator").unwrap(),
        UserRole::Admin,
        UserOperation::DiagnosticsSettingsWrite,
    )
    .unwrap();
    let task_service = service.clone();
    let task = tokio::spawn(async move {
        task_service
            .update_settings_audited(
                &actor,
                UpdateDiagnosticSettingsInput {
                    expected_revision: 0,
                    default_api_key_id: Some(key.id),
                },
            )
            .await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), gate.wait_until_reached())
        .await
        .unwrap();
    assert_eq!(
        rows(
            db.database_url(),
            "SELECT phase AS value FROM operation_audit_stage ORDER BY sequence"
        ),
        ["COMMITTED", "RUNTIME_SYNCHRONIZED"]
    );
    if cancel {
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        gate.resume();
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            gate.wait_until_completed(),
        )
        .await
        .unwrap();
        assert_eq!(runner.drain_mutation_events().len(), 1);
    } else {
        db.execute_batch("ALTER TABLE api_key_version RENAME TO unavailable_key_metadata;")
            .await
            .unwrap();
        gate.resume();
        let error = task.await.unwrap().unwrap_err();
        assert!(matches!(
            error,
            ModelDiagnosticsAdminError::SavedSettings { revision: 1 }
        ));
        use axum::response::IntoResponse;
        let response = crate::controller::ManagerApiError::from(error).into_response();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::SERVICE_UNAVAILABLE
        );
        let body = serde_json::from_slice::<serde_json::Value>(
            &axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(body["code"], 1236);
        assert_eq!(body["committed"], true);
        assert_eq!(body["resource"]["revision"], 1);
        db.execute_batch("ALTER TABLE unavailable_key_metadata RENAME TO api_key_version;")
            .await
            .unwrap();
    }
    assert_eq!(service.get_settings().await.unwrap().revision, 1);
    assert_eq!(
        rows(
            db.database_url(),
            "SELECT phase AS value FROM operation_audit_stage ORDER BY sequence"
        ),
        ["COMMITTED", "RUNTIME_SYNCHRONIZED"]
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn cancelled_diagnostic_settings_command_keeps_its_commit_and_finishes_owned_followup() {
    contract(true).await;
}
#[tokio::test]
async fn committed_diagnostic_settings_readback_failure_returns_saved_receipt_without_failed_commit()
 {
    contract(false).await;
}
