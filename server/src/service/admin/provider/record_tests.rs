use super::*;
use crate::service::app_state::create_test_app_state;
use cyder_database::{TestDatabase, user_auth::AuthRequestContext};
use cyder_domain::{
    channel::KnownApiRootConfig,
    user::{UserOperation, UserRole, Username},
};
use diesel::{QueryableByName, sql_types::Text};
use serde_json::Value;

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type=Text)]
    value: String,
}
fn records(url: &str) -> Vec<Value> {
    let mut connection =
        cyder_database::test_support::SqliteFixtureConnection::connect(url).unwrap();
    connection.load::<Row>("SELECT json_object('kind',operation_kind,'result',result,'target',CAST(target_id AS TEXT),'detail',json(detail_json)) AS value FROM operation_audit ORDER BY id")
        .unwrap().into_iter().map(|row| {
            let value:Value=serde_json::from_str(&row.value).unwrap();
            cyder_domain::operation_audit::records::RecordDetail::decode(value["detail"].to_string().as_bytes()).unwrap();value
        }).collect()
}
fn actor() -> VerifiedOperationActor {
    actor_for(UserOperation::ProviderManagement)
}
fn actor_for(permission: UserOperation) -> VerifiedOperationActor {
    VerifiedOperationActor::from_authorized_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: String::new(),
            role: UserRole::Manager,
            session_id: 1,
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        permission,
    )
    .unwrap()
}
fn input() -> ProviderUpsertInput {
    ProviderUpsertInput {
        name: "Selected provider".into(),
        key: "selected-provider".into(),
        is_enabled: true,
        credential_selection_mode: ProviderApiKeyMode::Queue,
        channel_type: ChannelType::Openai,
        channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
    }
}
fn update(provider: &ProviderAggregate, name: &str, enabled: bool) -> ProviderUpdateInput {
    ProviderUpdateInput {
        expected_revision: provider.revision,
        name: name.into(),
        is_enabled: enabled,
        credential_selection_mode: provider.credential_selection_mode.clone(),
        channel_type: provider.channel_type,
        channel_config: provider.channel_config.clone(),
    }
}

#[tokio::test]
async fn selected_provider_records_actual_root_names_versions_noops_conflicts_and_deletion() {
    let db = TestDatabase::new_sqlite_default("selected-provider-records.sqlite").await;
    let url = db.database_url().to_owned();
    let state = create_test_app_state(db).await;
    let service = &state.admin().provider;
    let actor = actor();
    let created = service
        .create_provider_audited(&actor, input())
        .await
        .unwrap();
    let first = records(&url);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["kind"], "PROVIDER_CREATE");
    assert_eq!(
        first[0]["detail"]["content"]["changes"]["versions"][0]["after"],
        created.current_version_id.to_string()
    );
    service
        .update_provider_audited(&actor, created.id, update(&created, &created.name, true))
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 1);
    let renamed = service
        .update_provider_audited(
            &actor,
            created.id,
            update(&created, "Renamed provider", true),
        )
        .await
        .unwrap();
    assert_eq!(renamed.current_version_id, created.current_version_id);
    let rows = records(&url);
    let changes = &rows[1]["detail"]["content"]["changes"];
    assert!(changes.get("versions").is_none());
    assert_eq!(changes["fields"].as_array().unwrap().len(), 1);
    assert_eq!(
        changes["fields"][0]["change"]["before"],
        "Selected provider"
    );
    assert_eq!(changes["fields"][0]["change"]["after"], "Renamed provider");
    let changed = service
        .update_provider_audited(&actor, created.id, update(&renamed, &renamed.name, false))
        .await
        .unwrap();
    assert_ne!(changed.current_version_id, created.current_version_id);
    let rows = records(&url);
    let version = &rows[2]["detail"]["content"]["changes"]["versions"][0];
    assert_eq!(version["before"], created.current_version_id.to_string());
    assert_eq!(version["after"], changed.current_version_id.to_string());
    assert!(matches!(
        service
            .update_provider_audited(&actor, created.id, update(&created, "stale", true))
            .await,
        Err(ProviderAdminError::RevisionConflict { .. })
    ));
    let rows = records(&url);
    assert_eq!(rows[3]["result"], "FAILED");
    assert_eq!(rows[3]["detail"]["content"]["reason"], "CONFLICT");
    service
        .delete_provider_audited(&actor, created.id)
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(rows.len(), 5);
    assert_eq!(
        rows[4]["detail"]["content"]["changes"]["versions"][0]["id"],
        changed.current_version_id.to_string()
    );
    assert_eq!(
        rows[4]["detail"]["content"]["changes"]["lifecycle"],
        serde_json::json!(["DELETED"])
    );
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("channel_config")
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn selected_credentials_keep_secret_actions_and_committed_sync_failure_without_dto_or_revision_versions()
 {
    let db = TestDatabase::new_sqlite_default("selected-credential-records.sqlite").await;
    let url = db.database_url().to_owned();
    let state = create_test_app_state(db).await;
    let service = &state.admin().provider;
    let actor = actor();
    let provider = service.create_provider(input()).await.unwrap();
    let credential = service
        .create_provider_credential_audited(
            &actor,
            provider.id,
            CreateProviderCredentialInput {
                api_key: "private-selected-secret-never-in-record".into(),
                description: Some("private-selected-description".into()),
            },
        )
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 1);
    service
        .update_provider_credential_audited(
            &actor,
            provider.id,
            credential.id,
            UpdateProviderCredentialInput {
                expected_revision: credential.revision,
                description: credential.description.clone(),
                is_enabled: true,
            },
        )
        .await
        .unwrap();
    assert_eq!(records(&url).len(), 1);
    let described = service
        .update_provider_credential_audited(
            &actor,
            provider.id,
            credential.id,
            UpdateProviderCredentialInput {
                expected_revision: credential.revision,
                description: Some("different private description".into()),
                is_enabled: true,
            },
        )
        .await
        .unwrap();
    state
        .catalog()
        .set_provider_api_keys_invalidation_hook(Arc::new(|_| {
            Box::pin(async {
                Err(crate::service::app_state::AppStoreError::CacheError(
                    "controlled synchronization failure".into(),
                ))
            })
        }))
        .await;
    assert!(matches!(
        service
            .update_provider_credential_audited(
                &actor,
                provider.id,
                credential.id,
                UpdateProviderCredentialInput {
                    expected_revision: described.revision,
                    description: described.description.clone(),
                    is_enabled: false
                }
            )
            .await,
        Err(ProviderAdminError::RuntimeSync { .. })
    ));
    let rows = records(&url);
    assert_eq!(rows.len(), 3);
    let content = &rows[2]["detail"]["content"];
    assert_eq!(rows[2]["result"], "SUCCESS");
    assert_eq!(
        content["post_commit_failure"],
        "CACHE_SYNCHRONIZATION_FAILED"
    );
    assert_eq!(
        content["changes"]["fields"][0]["change"],
        serde_json::json!({"before":true,"after":false})
    );
    assert!(rows.iter().all(|row| {
        row["detail"]["content"]["changes"]
            .get("versions")
            .is_none()
    }));
    let rendered = serde_json::to_string(&rows).unwrap();
    assert!(!rendered.contains("private-selected"));
    assert!(!rendered.contains("different private description"));
    assert!(!rendered.contains("secret_ciphertext"));
    assert_eq!(
        rows[0]["detail"]["content"]["changes"]["secrets"],
        serde_json::json!([{"field":"PROVIDER_CREDENTIAL","action":"SET"}])
    );
    let current =
        ProviderApiKeyRepository::get_summary_by_id(state.database(), provider.id, credential.id)
            .await
            .unwrap();
    assert!(!current.is_enabled);
    assert_eq!(current.revision, described.revision + 1);
    assert!(matches!(
        service
            .delete_provider_credential_audited(
                &actor,
                provider.id,
                credential.id,
                current.revision
            )
            .await,
        Err(ProviderAdminError::RuntimeSync { .. })
    ));
    let rows = records(&url);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[3]["result"], "SUCCESS");
    assert_eq!(
        rows[3]["detail"]["content"]["changes"]["lifecycle"],
        serde_json::json!(["DELETED"])
    );
    assert!(
        rows[3]["detail"]["content"]["changes"]
            .get("secrets")
            .is_none(),
        "soft deletion does not invent a secret-clear action"
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn selected_bootstrap_records_one_actual_provider_commit_and_only_the_credential_action() {
    let db = TestDatabase::new_sqlite_default("selected-bootstrap-records.sqlite").await;
    let url = db.database_url().to_owned();
    let state = create_test_app_state(db).await;
    let provider_id = state.database().id_generator().generate_id();
    let input = BootstrapProviderCommand {
        provider_id,
        provider_key: "selected-bootstrap".into(),
        name: "Selected bootstrap".into(),
        channel_type: ChannelType::Openai,
        channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
        credential_selection_mode: ProviderApiKeyMode::Queue,
        credential: "selected-bootstrap-private-secret".into(),
        credential_description: Some("selected-bootstrap-private-description".into()),
    };
    let created = state
        .admin()
        .provider
        .bootstrap_provider_persist_audited(&actor(), input)
        .await
        .unwrap();
    let rows = records(&url);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "PROVIDER_BOOTSTRAP");
    assert_eq!(rows[0]["target"], provider_id.to_string());
    let changes = &rows[0]["detail"]["content"]["changes"];
    assert_eq!(
        changes["versions"][0]["after"],
        created.provider.current_version_id.to_string()
    );
    assert_eq!(
        changes["secrets"],
        serde_json::json!([{"field":"PROVIDER_CREDENTIAL","action":"SET"}])
    );
    assert_eq!(created.created_credential.provider_id, provider_id);
    assert!(
        !serde_json::to_string(&rows)
            .unwrap()
            .contains("selected-bootstrap-private")
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn explicit_provider_reveal_records_only_verified_actor_target_and_release_outcome() {
    let db = TestDatabase::new_sqlite_default("selected-provider-reveal-records.sqlite").await;
    let url = db.database_url().to_owned();
    let state = create_test_app_state(db).await;
    let service = &state.admin().provider;
    let provider = service.create_provider(input()).await.unwrap();
    let key = service
        .create_provider_credential(
            provider.id,
            CreateProviderCredentialInput {
                api_key: "private-reveal-plaintext-never-in-record".into(),
                description: None,
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        service
            .reveal_provider_credential_audited(&actor(), provider.id, key.id)
            .await,
        Err(ProviderAdminError::PermissionDenied)
    ));
    assert!(records(&url).is_empty());
    let permitted = actor_for(UserOperation::SecretReveal);
    let released = service
        .reveal_provider_credential_audited(&permitted, provider.id, key.id)
        .await
        .unwrap();
    assert_eq!(released.api_key, "private-reveal-plaintext-never-in-record");
    let rows = records(&url);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "PROVIDER_CREDENTIAL_REVEAL");
    assert_eq!(rows[0]["target"], key.id.to_string());
    assert_eq!(
        rows[0]["detail"],
        serde_json::json!({"schema_version":1,"content":{"kind":"SECRET_RELEASED"}})
    );
    assert!(
        service
            .reveal_provider_credential_audited(&permitted, provider.id + 1, key.id)
            .await
            .is_err()
    );
    let rows = records(&url);
    assert_eq!(rows[1]["result"], "FAILED");
    // Missing Provider now carries the same typed NotFound used by detail HTTP 404.
    assert_eq!(rows[1]["detail"]["content"]["reason"], "NOT_FOUND");
    assert!(
        service
            .reveal_provider_credential_audited(&permitted, provider.id, key.id + 1)
            .await
            .is_err()
    );
    let rows = records(&url);
    assert_eq!(rows[2]["result"], "FAILED");
    assert_eq!(rows[2]["detail"]["content"]["reason"], "NOT_FOUND");
    cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap().batch_execute("CREATE TRIGGER reveal_record_fault BEFORE INSERT ON operation_audit BEGIN SELECT RAISE(ABORT,'synthetic record failure'); END;").unwrap();
    assert_eq!(
        service
            .reveal_provider_credential_audited(&permitted, provider.id, key.id)
            .await
            .unwrap()
            .api_key,
        "private-reveal-plaintext-never-in-record"
    );
    assert_eq!(records(&url).len(), 3);
    let rendered = serde_json::to_string(&rows).unwrap();
    assert!(!rendered.contains("private-reveal-plaintext"));
    assert!(!rendered.contains("body"));
    state.shutdown_persistence().await;
}
