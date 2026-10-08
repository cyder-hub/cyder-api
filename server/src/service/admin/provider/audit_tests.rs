use super::*;
use crate::service::app_state::create_test_app_state;
use cyder_database::{
    TestDatabase, operation_audit::OperationAuditRepository, startup::StartupDatabaseConnection,
    user_auth::AuthRequestContext,
};
use cyder_domain::{
    channel::{GenerationApiPolicy, KnownApiRootConfig},
    operation_audit::{OperationActor, OperationId, OperationPhase, OperationReadScope},
    user::{UserIdentity, UserOperation, UserRole, Username},
};
use diesel::{QueryableByName, sql_types::BigInt};

#[derive(QueryableByName)]
struct AuditId {
    #[diesel(sql_type = BigInt)]
    id: i64,
}

#[tokio::test]
async fn cancelled_provider_response_preserves_commit_cache_and_runtime_audit_stage() {
    let database = TestDatabase::new_sqlite_default("provider-audit-cancellation.sqlite").await;
    let url = database.database_url().to_owned();
    drop(
        StartupDatabaseConnection::establish_with_id_generator(
            &url,
            std::time::Duration::from_secs(5),
            database.runtime().id_generator(),
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
    let state = create_test_app_state(database).await;
    let actor = VerifiedOperationActor::from_authorized_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: String::new(),
            role: UserRole::Manager,
            session_id: 1,
            session_version: 1,
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        UserOperation::ProviderManagement,
    )
    .unwrap();
    let service = Arc::clone(&state.admin().provider);
    let gate = service.mutation_runner().pause_before_effects_for_test();
    let response = tokio::spawn(async move {
        service
            .create_provider_audited(
                &actor,
                ProviderUpsertInput {
                    name: "cancelled provider response".into(),
                    key: "audit-cancellation".into(),
                    is_enabled: true,
                    credential_selection_mode: cyder_domain::enums::ProviderApiKeyMode::Queue,
                    channel_type: ChannelType::Openai,
                    channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                        generation_api_policy: GenerationApiPolicy::initial(ChannelType::Openai),
                        base_url_override: None,
                        use_proxy: false,
                    }),
                },
            )
            .await
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        gate.wait_until_reached(),
    )
    .await
    .unwrap();
    let provider = ProviderRepository::get_by_key(state.database(), "audit-cancellation")
        .await
        .unwrap()
        .unwrap();
    response.abort();
    assert!(response.await.unwrap_err().is_cancelled());
    gate.resume();
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        gate.wait_until_completed(),
    )
    .await
    .unwrap();
    let mut conn = cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap();
    let id = conn
        .get_result::<AuditId>(
            "SELECT id FROM operation_audit WHERE operation_kind='PROVIDER_CREATE'",
        )
        .unwrap()
        .id;
    let scope = OperationReadScope::from_verified_actor(
        OperationActor::from_verified_identity(
            UserIdentity::try_new(7, "operator").unwrap(),
            UserRole::Manager,
        )
        .unwrap(),
    );
    let record = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let record = OperationAuditRepository::get(
                state.database(),
                OperationId::new(id).unwrap(),
                scope.clone(),
            )
            .await
            .unwrap()
            .unwrap();
            if record.stages.len() == 2 {
                break record;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        record.operation.target(),
        &OperationTarget::Provider { id: provider.id }
    );
    assert_eq!(
        record.stages[1].phase(),
        OperationPhase::RuntimeSynchronized
    );
    assert_eq!(
        state
            .catalog()
            .get_provider_by_id(provider.id)
            .await
            .unwrap()
            .unwrap()
            .id,
        provider.id
    );
    state.shutdown_persistence().await;
}

#[tokio::test]
async fn credential_sync_failure_retains_the_saved_key_and_closed_committed_receipt() {
    let database = TestDatabase::new_sqlite_default("provider-credential-audit-sync.sqlite").await;
    let url = database.database_url().to_owned();
    drop(
        StartupDatabaseConnection::establish_with_id_generator(
            &url,
            std::time::Duration::from_secs(5),
            database.runtime().id_generator(),
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
    let state = create_test_app_state(database).await;
    let actor = VerifiedOperationActor::from_authorized_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: String::new(),
            role: UserRole::Manager,
            session_id: 1,
            session_version: 1,
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        UserOperation::ProviderManagement,
    )
    .unwrap();
    let provider = state
        .admin()
        .provider
        .create_provider_audited(
            &actor,
            ProviderUpsertInput {
                name: "Credential sync fixture".into(),
                key: "credential-sync-fixture".into(),
                is_enabled: true,
                credential_selection_mode: cyder_domain::enums::ProviderApiKeyMode::Queue,
                channel_type: ChannelType::Openai,
                channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                    generation_api_policy: GenerationApiPolicy::initial(ChannelType::Openai),
                    base_url_override: None,
                    use_proxy: false,
                }),
            },
        )
        .await
        .unwrap();
    state
        .catalog()
        .set_provider_api_keys_invalidation_hook(Arc::new(|_| {
            Box::pin(async {
                Err(crate::service::app_state::AppStoreError::CacheError(
                    "controlled key snapshot sync failure".into(),
                ))
            })
        }))
        .await;
    let error = state
        .admin()
        .provider
        .create_provider_credential_audited(
            &actor,
            provider.id,
            CreateProviderCredentialInput {
                api_key: "sk-credential-sync-fixture-private".into(),
                description: Some("private description".into()),
            },
        )
        .await
        .unwrap_err();
    let receipt = match error {
        ProviderAdminError::RuntimeSync { receipt } => receipt,
        other => panic!("{other}"),
    };
    assert_eq!(receipt.resource_kind, "provider_credential");
    assert_eq!(receipt.revision, None);
    assert!(
        ProviderApiKeyRepository::get_summary_by_id(
            state.database(),
            provider.id,
            receipt.resource_id
        )
        .await
        .is_ok()
    );
    assert!(
        state
            .catalog()
            .get_provider_api_keys(provider.id)
            .await
            .is_err(),
        "failed snapshot stays closed"
    );
    let mut conn = cyder_database::test_support::SqliteFixtureConnection::connect(&url).unwrap();
    let id = conn
        .get_result::<AuditId>(
            "SELECT id FROM operation_audit WHERE operation_kind='PROVIDER_CREDENTIAL_CREATE'",
        )
        .unwrap()
        .id;
    let record = OperationAuditRepository::get(
        state.database(),
        OperationId::new(id).unwrap(),
        OperationReadScope::from_verified_actor(actor.actor().clone()),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(
        record.stages[1].phase(),
        OperationPhase::CommittedSyncFailed
    );
    let payload = serde_json::to_string(&record.operation).unwrap();
    assert!(!payload.contains("sk-credential"));
    assert!(!payload.contains("private description"));
    assert!(!payload.contains("controlled key snapshot"));
    state.shutdown_persistence().await;
}
