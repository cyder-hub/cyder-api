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
async fn consumer(db: &cyder_database::TestDatabase) -> i64 {
    let now = Utc::now().timestamp_millis();
    let user=UserAuthRepository::create_user(&db.runtime(),CreateAuthenticatedUserInput {
        username:"diagnostic_settings_owner".into(),nickname:"private-consumer".into(),currency:AccountCurrency::Usd,opening_balance:ManagerAmountMicros::try_new(0).unwrap(),
        password_verifier:"$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00".into(),credential_epoch:uuid::Uuid::new_v4().to_string(),now_ms:now,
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
    key.id
}
async fn contract(cancel: bool, log_fault: bool) {
    let db = current_database(if cancel {
        "diagnostic-settings-owner.sqlite"
    } else {
        "diagnostic-settings-saved.sqlite"
    })
    .await;
    let key = consumer(&db).await;
    let catalog = Arc::new(crate::service::catalog::CatalogService::new(db.runtime(), true).await);
    let runner = Arc::new(AdminMutationRunner::new(catalog));
    let service = ModelDiagnosticsAdminService::new(
        Arc::clone(&runner),
        Arc::new(OperationAuditService::new(db.runtime())),
    );
    if log_fault {
        db.execute_batch("CREATE TRIGGER diagnostic_settings_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic operation log failure'); END;").await.unwrap();
    }
    let gate = runner.pause_before_effects_for_test();
    let actor = VerifiedOperationActor::from_verified_identity(
        UserIdentity::try_new(7, "operator").unwrap(),
        UserRole::Admin,
        UserOperation::DiagnosticsSettingsWrite,
    )
    .unwrap();
    let task_service = service.clone();
    let mut task = tokio::spawn(async move {
        task_service
            .update_settings_audited(
                &actor,
                UpdateDiagnosticSettingsInput {
                    expected_revision: 0,
                    default_api_key_id: Some(key),
                },
            )
            .await
    });
    tokio::select! {
        reached = tokio::time::timeout(std::time::Duration::from_secs(5), gate.wait_until_reached()) => reached.unwrap(),
        result = &mut task => panic!("settings mutation ended before its publication gate: {result:?}"),
    }
    assert_eq!(service.get_settings().await.unwrap().revision, 1);
    assert_eq!(
        rows(
            db.database_url(),
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        ["0"]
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
        db.execute_batch("ALTER TABLE api_key_credential RENAME TO unavailable_key_metadata;")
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
        db.execute_batch("ALTER TABLE unavailable_key_metadata RENAME TO api_key_credential;")
            .await
            .unwrap();
    }
    assert_eq!(service.get_settings().await.unwrap().revision, 1);
    if !log_fault {
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while rows(
                db.database_url(),
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit",
            ) == ["0"]
            {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let saved = rows(
            db.database_url(),
            "SELECT detail_json AS value FROM operation_audit",
        );
        assert_eq!(saved.len(), 1);
        let detail: serde_json::Value = serde_json::from_str(&saved[0]).unwrap();
        assert_eq!(detail["content"]["kind"], "APPLIED");
        if !cancel {
            assert_eq!(
                detail["content"]["post_commit_failure"],
                "RESULT_READ_FAILED"
            );
        }
        assert_eq!(
            rows(
                db.database_url(),
                "SELECT result AS value FROM operation_audit"
            ),
            ["SUCCESS"]
        );
        for forbidden in [
            "private-consumer",
            "private-key",
            "private-key-hash",
            "operator",
            "api_key_hash",
            "key_mask",
        ] {
            assert!(!saved[0].contains(forbidden), "{forbidden}");
        }
    } else {
        assert_eq!(
            rows(
                db.database_url(),
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
            ),
            ["0"]
        );
    }
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn cancelled_diagnostic_settings_command_keeps_its_commit_and_finishes_owned_followup() {
    contract(true, true).await;
}
#[tokio::test]
async fn committed_diagnostic_settings_readback_failure_returns_saved_receipt_without_failed_commit()
 {
    contract(false, true).await;
}

#[tokio::test]
async fn diagnostic_settings_require_the_current_grant_before_input_or_storage() {
    use cyder_domain::system_setting::SystemSettingKey;
    let db = current_database("phase3-diagnostic-settings-permission.sqlite").await;
    let runner = Arc::new(AdminMutationRunner::new(Arc::new(
        crate::service::catalog::CatalogService::new(db.runtime(), true).await,
    )));
    let service = ModelDiagnosticsAdminService::new(
        runner,
        Arc::new(OperationAuditService::new(db.runtime())),
    );
    let before = cyder_database::system_setting::SystemSettingRepository::get(
        &db,
        SystemSettingKey::DiagnosticConsumerKeyId,
    )
    .await
    .unwrap();
    db.execute_batch("CREATE TRIGGER diagnostic_log_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT, 'synthetic log failure'); END;").await.unwrap();
    let actor = crate::service::admin::model::audit_tests::actor(UserOperation::ProviderManagement);
    for input in [
        UpdateDiagnosticSettingsInput {
            expected_revision: 0,
            default_api_key_id: None,
        },
        UpdateDiagnosticSettingsInput {
            expected_revision: -1,
            default_api_key_id: Some(-1),
        },
    ] {
        assert!(matches!(
            service.update_settings_audited(&actor, input).await,
            Err(ModelDiagnosticsAdminError::PermissionDenied)
        ));
    }
    assert_eq!(
        cyder_database::system_setting::SystemSettingRepository::get(
            &db,
            SystemSettingKey::DiagnosticConsumerKeyId
        )
        .await
        .unwrap(),
        before
    );
    assert_eq!(
        rows(
            db.database_url(),
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        ["0"]
    );
    db.runtime().close_and_drain().await;
}

#[tokio::test]
async fn cancelled_settings_change_records_one_result_after_owned_completion() {
    contract(true, false).await;
}
#[tokio::test]
async fn saved_settings_read_failure_records_success_and_post_commit_failure() {
    contract(false, false).await;
}
#[tokio::test]
async fn consumer_selection_records_only_actual_safe_changes_and_cas_results() {
    let db = current_database("phase3-settings-results.sqlite").await;
    let runner = Arc::new(AdminMutationRunner::new(Arc::new(
        crate::service::catalog::CatalogService::new(db.runtime(), true).await,
    )));
    let service = ModelDiagnosticsAdminService::new(
        Arc::clone(&runner),
        Arc::new(OperationAuditService::new(db.runtime())),
    );
    let actor = VerifiedOperationActor::from_verified_identity(
        UserIdentity::try_new(7, "operator").unwrap(),
        UserRole::Admin,
        UserOperation::DiagnosticsSettingsWrite,
    )
    .unwrap();
    let initial = service.get_settings().await.unwrap();
    assert_eq!(
        service
            .update_settings_audited(
                &actor,
                UpdateDiagnosticSettingsInput {
                    expected_revision: initial.revision,
                    default_api_key_id: None,
                }
            )
            .await
            .unwrap(),
        initial
    );
    assert!(runner.drain_mutation_events().is_empty());
    assert!(
        rows(
            db.database_url(),
            "SELECT detail_json AS value FROM operation_audit"
        )
        .is_empty()
    );
    let key = consumer(&db).await;
    let selected = service
        .update_settings_audited(
            &actor,
            UpdateDiagnosticSettingsInput {
                expected_revision: initial.revision,
                default_api_key_id: Some(key),
            },
        )
        .await
        .unwrap();
    assert_eq!(selected.revision, 1);
    assert_eq!(runner.drain_mutation_events().len(), 1);
    assert_eq!(
        service
            .update_settings_audited(
                &actor,
                UpdateDiagnosticSettingsInput {
                    expected_revision: selected.revision,
                    default_api_key_id: Some(key),
                }
            )
            .await
            .unwrap(),
        selected
    );
    assert!(runner.drain_mutation_events().is_empty());
    assert_eq!(
        rows(
            db.database_url(),
            "SELECT operation_kind AS value FROM operation_audit"
        ),
        ["DIAGNOSTIC_SETTINGS_UPDATE"]
    );
    assert!(matches!(
        service
            .update_settings_audited(
                &actor,
                UpdateDiagnosticSettingsInput {
                    expected_revision: 0,
                    default_api_key_id: None,
                }
            )
            .await,
        Err(ModelDiagnosticsAdminError::RevisionConflict { .. })
    ));
    assert_eq!(service.get_settings().await.unwrap(), selected);
    let cleared = service
        .update_settings_audited(
            &actor,
            UpdateDiagnosticSettingsInput {
                expected_revision: selected.revision,
                default_api_key_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(cleared.default_api_key_id, None);
    let saved = rows(
        db.database_url(),
        "SELECT detail_json AS value FROM operation_audit ORDER BY id",
    );
    assert_eq!(saved.len(), 3);
    let details: Vec<cyder_domain::operation_audit::records::RecordDetail> = saved
        .iter()
        .map(|s| {
            cyder_domain::operation_audit::records::RecordDetail::decode(s.as_bytes()).unwrap()
        })
        .collect();
    use cyder_domain::operation_audit::records::RecordContent;
    for (index, before, after) in [(0, None, Some(key)), (2, Some(key), None)] {
        let RecordContent::Applied {
            changes,
            post_commit_failure,
        } = &details[index].content
        else {
            panic!("missing applied change")
        };
        assert_eq!(
            changes.fields,
            vec![FieldChange::DiagnosticConsumerKey(ValueChange {
                before: before.map(|id| EntityId::new(id).unwrap()),
                after: after.map(|id| EntityId::new(id).unwrap()),
            })]
        );
        assert_eq!(*post_commit_failure, None);
    }
    assert!(matches!(
        details[1].content,
        RecordContent::Failed {
            reason: FailureReason::Conflict
        }
    ));
    assert_eq!(
        rows(
            db.database_url(),
            "SELECT CAST(actor_user_id AS TEXT) AS value FROM operation_audit"
        ),
        vec![actor.actor().user_id().to_string(); 3]
    );
    db.execute_batch(format!(
        "UPDATE system_setting SET revision={} WHERE setting_key='diagnostic.consumer_key_id'",
        i64::MAX
    ))
    .await
    .unwrap();
    let exhausted = service.get_settings().await.unwrap();
    assert_eq!(
        service
            .update_settings_audited(
                &actor,
                UpdateDiagnosticSettingsInput {
                    expected_revision: i64::MAX,
                    default_api_key_id: None,
                }
            )
            .await
            .unwrap(),
        exhausted
    );
    assert_eq!(
        rows(
            db.database_url(),
            "SELECT detail_json AS value FROM operation_audit"
        )
        .len(),
        3
    );
    for input in [
        UpdateDiagnosticSettingsInput {
            expected_revision: -1,
            default_api_key_id: None,
        },
        UpdateDiagnosticSettingsInput {
            expected_revision: i64::MAX,
            default_api_key_id: Some(-1),
        },
    ] {
        assert!(matches!(
            service.update_settings_audited(&actor, input).await,
            Err(ModelDiagnosticsAdminError::Persistence(
                PersistenceError::ParamInvalid(_)
            ))
        ));
    }
    assert_eq!(
        rows(
            db.database_url(),
            "SELECT detail_json AS value FROM operation_audit"
        )
        .len(),
        3
    );
    assert!(matches!(
        service
            .update_settings_audited(
                &actor,
                UpdateDiagnosticSettingsInput {
                    expected_revision: i64::MAX,
                    default_api_key_id: Some(999999),
                }
            )
            .await,
        Err(ModelDiagnosticsAdminError::ApiKeyUnavailable(
            DiagnosticApiKeyAvailability::Missing
        ))
    ));
    let failures = rows(
        db.database_url(),
        "SELECT detail_json AS value FROM operation_audit WHERE result='FAILED' ORDER BY id",
    );
    assert_eq!(failures.len(), 2);
    let last = cyder_domain::operation_audit::records::RecordDetail::decode(failures[1].as_bytes())
        .unwrap();
    assert!(matches!(
        last.content,
        RecordContent::Failed {
            reason: FailureReason::NotFound
        }
    ));
    assert_eq!(service.get_settings().await.unwrap(), exhausted);
    db.runtime().close_and_drain().await;
}
