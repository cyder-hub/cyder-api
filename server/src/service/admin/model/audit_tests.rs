use super::*;
use crate::service::{
    admin::provider::ProviderUpsertInput,
    app_state::{AppState, create_test_app_state},
};
use cyder_database::{
    TestDatabase, startup::StartupDatabaseConnection, user_auth::AuthRequestContext,
};
use cyder_domain::{
    channel::{ChannelConfig, ChannelType, GenerationApiPolicy, KnownApiRootConfig},
    user::{UserOperation, UserRole, Username},
};
use diesel::{QueryableByName, sql_types::Text};
use serde_json::{Value, json};

pub(crate) fn actor(permission: UserOperation) -> VerifiedOperationActor {
    VerifiedOperationActor::from_test_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: String::new(),
            role: UserRole::Manager,
            session_id: 1,
            session_version: 1,
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        permission,
    )
    .unwrap()
}

pub(crate) async fn current_database(name: &str) -> TestDatabase {
    let database = TestDatabase::new_sqlite_default(name).await;
    drop(
        StartupDatabaseConnection::establish_with_id_generator(
            database.database_url(),
            std::time::Duration::from_secs(5),
            database.runtime().id_generator(),
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
    database
}

pub(crate) async fn fixture(name: &str) -> (Arc<AppState>, String, i64) {
    let database = current_database(name).await;
    let url = database.database_url().to_owned();
    let state = create_test_app_state(database).await;
    let provider = state
        .admin()
        .provider
        .create_provider(ProviderUpsertInput {
            key: "model-audit-owner".into(),
            name: "private-name".into(),
            is_enabled: true,
            credential_selection_mode: cyder_domain::enums::ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: GenerationApiPolicy::initial(ChannelType::Openai),
                base_url_override: None,
                use_proxy: false,
            }),
        })
        .await
        .unwrap();
    (state, url, provider.id)
}

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type = Text)]
    root_payload: String,
    #[diesel(sql_type = Text)]
    phase: String,
}

fn records(url: &str) -> Vec<(Value, Vec<String>)> {
    let mut conn = cyder_database::test_support::SqliteFixtureConnection::connect(url).unwrap();
    let rows = conn.load::<Row>("SELECT a.root_payload,s.phase FROM operation_audit a JOIN operation_audit_stage s ON s.operation_id=a.id ORDER BY a.id,s.sequence").unwrap();
    let mut result: Vec<(Value, Vec<String>)> = vec![];
    for row in rows {
        let root: Value = serde_json::from_str(&row.root_payload).unwrap();
        if result
            .last()
            .is_some_and(|(old, _)| old["id"] == root["id"])
        {
            result.last_mut().unwrap().1.push(row.phase);
        } else {
            result.push((root, vec![row.phase]));
        }
    }
    result
}

async fn finished(url: &str, parent: &str, child: &str) -> Vec<(Value, Vec<String>)> {
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let rows = records(url);
            if rows
                .iter()
                .any(|(root, phases)| root["kind"] == parent && phases == &["STARTED", "UNKNOWN"])
                && rows.iter().any(|(root, phases)| {
                    root["kind"] == child && phases == &["COMMITTED", "RUNTIME_SYNCHRONIZED"]
                })
            {
                break rows;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancelled caller's started child and audit owner must finish")
}

#[tokio::test]
async fn cancelled_import_keeps_one_started_child_and_an_unknown_parent_without_starting_the_next()
{
    let (state, url, provider) = fixture("import-audit-cancel.sqlite").await;
    let service = state.admin().model.clone();
    let gate = service
        .mutation_runner()
        .pause_after_models_fence_for_test();
    let caller = tokio::spawn(async move {
        service
            .import_models_audited(
                &actor(UserOperation::ProviderManagement),
                provider,
                import_models::ImportModelsRequest {
                    expected_provider_revision: 0,
                    upstream_ids: vec!["first".into(), "must-not-start".into()],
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
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    gate.resume();
    let rows = finished(&url, "MODEL_IMPORT_COMMAND", "MODEL_IMPORT").await;
    let parent = rows
        .iter()
        .find(|(root, _)| root["kind"] == "MODEL_IMPORT_COMMAND")
        .unwrap();
    let children: Vec<_> = rows
        .iter()
        .filter(|(root, _)| root["kind"] == "MODEL_IMPORT")
        .collect();
    assert_eq!(children.len(), 1);
    assert_eq!(
        children[0].0["links"]["parent_operation_id"],
        parent.0["id"]
    );
    let names = CatalogV2Repository::current_model_directory_names(state.database(), provider)
        .await
        .unwrap();
    assert_eq!(names.len(), 1);
    assert_eq!(names[0].public_name, "first");
    state.shutdown_persistence().await;
    state.database().close_and_drain().await;
}

#[tokio::test]
async fn cancelled_batch_keeps_the_real_child_commit_and_leaves_unstarted_model_unchanged() {
    let (state, url, provider) = fixture("batch-audit-cancel.sqlite").await;
    let imported = state
        .admin()
        .model
        .import_models(
            provider,
            import_models::ImportModelsRequest {
                expected_provider_revision: 0,
                upstream_ids: vec!["first".into(), "second".into()],
            },
        )
        .await
        .unwrap();
    let ids: Vec<_> = imported
        .results
        .iter()
        .map(|result| result.model_id.unwrap())
        .collect();
    let request = serde_json::from_value(json!({"kind":"MODEL_STATE","targets":[{"model_id":ids[0],"expected_revision":0},{"model_id":ids[1],"expected_revision":0}],"patch":{"is_enabled":false}})).unwrap();
    let service = state.admin().model.clone();
    let gate = service
        .mutation_runner()
        .pause_after_models_fence_for_test();
    let caller = tokio::spawn(async move {
        service
            .apply_batch_audited(&actor(UserOperation::ModelManagement), request)
            .await
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        gate.wait_until_reached(),
    )
    .await
    .unwrap();
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    gate.resume();
    let rows = finished(&url, "MODEL_BATCH_COMMAND", "MODEL_BATCH_UPDATE").await;
    let children: Vec<_> = rows
        .iter()
        .filter(|(root, _)| root["kind"] == "MODEL_BATCH_UPDATE")
        .collect();
    assert_eq!(children.len(), 1);
    assert_eq!(children[0].0["target"]["id"], ids[0]);
    let first = CatalogV2Repository::get_model(state.database(), ids[0])
        .await
        .unwrap();
    assert_eq!(first.root.revision, 1);
    assert!(!first.current.is_enabled);
    let second = CatalogV2Repository::get_model(state.database(), ids[1])
        .await
        .unwrap();
    assert_eq!(second.root.revision, 0);
    assert!(second.current.is_enabled);
    assert!(
        state
            .catalog()
            .get_model_by_id(ids[0])
            .await
            .unwrap()
            .is_some()
    );
    state.shutdown_persistence().await;
    state.database().close_and_drain().await;
}

#[tokio::test]
async fn cancelled_patch_response_retains_committed_patch_effects_and_runtime_stage() {
    let (state, url, provider) = fixture("patch-audit-cancel.sqlite").await;
    let service = state.admin().request_patch.clone();
    let gate = state
        .admin()
        .model
        .mutation_runner()
        .pause_before_effects_for_test();
    let input = serde_json::from_value(json!({"provider_id":provider,"request_contract":"CHAT_COMPLETIONS","model_id":null,"suffix":null,"enabled":true,"expose_in_models":false,"rules":[{"placement":"BODY","target":"/temperature","operation":"SET","value_json":0.5,"description":null}]})).unwrap();
    let caller = tokio::spawn(async move {
        service
            .create_variant_audited(
                &actor(UserOperation::RequestPatchManagement),
                provider,
                None,
                input,
            )
            .await
    });
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        gate.wait_until_reached(),
    )
    .await
    .unwrap();
    let before = records(&url);
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].1, ["COMMITTED"]);
    caller.abort();
    assert!(caller.await.unwrap_err().is_cancelled());
    gate.resume();
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let rows = records(&url);
            if rows[0].1 == ["COMMITTED", "RUNTIME_SYNCHRONIZED"] {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let patches = RequestPatchVariantRepository::list_by_provider(state.database(), provider)
        .await
        .unwrap();
    assert_eq!(patches.len(), 1);
    assert_eq!(patches[0].rules.len(), 1);
    state.shutdown_persistence().await;
    state.database().close_and_drain().await;
}
