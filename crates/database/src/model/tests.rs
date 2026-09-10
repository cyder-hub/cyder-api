use super::*;
use crate::TestDatabase;
use crate::provider::{NewProvider, NewUpstreamSource};
use crate::runtime::{DatabaseWorkload, db_execute as async_db_execute};
use cyder_domain::enums::{BillingMode, ModelKind, ProviderApiKeyMode, UpstreamProfileType};
use diesel::{QueryableByName, sql_types::BigInt};

#[derive(QueryableByName)]
struct CountRow {
    #[diesel(sql_type = BigInt)]
    count: i64,
}

async fn count_sql(database: &DatabaseRuntime, sql: String) -> i64 {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, no_models, {
                    diesel_async::RunQueryDsl::get_result::<CountRow>(
                        diesel::sql_query(sql),
                        &mut **conn,
                    )
                    .await
                    .map(|row| row.count)
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
        .expect("count query should succeed")
}

async fn seed_provider(database: &DatabaseRuntime, provider_id: i64, source_id: i64) {
    crate::provider::ProviderRepository::create(
        database,
        &NewProvider {
            id: provider_id,
            provider_key: format!("provider-{provider_id}"),
            name: format!("Provider {provider_id}"),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &NewUpstreamSource {
            id: source_id,
            provider_id,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://example.com/v1".to_string(),
            use_proxy: false,
            is_enabled: true,
            is_default: true,
            created_at: 1,
            updated_at: 1,
            ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
        },
    )
    .await
    .expect("provider fixture should persist");
}

#[tokio::test]
async fn terminal_model_list_preserves_provider_context_and_current_version() {
    let database = TestDatabase::new_sqlite_default("model-terminal-list.sqlite").await;
    seed_provider(&database, 11, 12).await;
    let created = ModelRepository::create(
        &database,
        11,
        "public-model",
        Some("upstream-model"),
        ModelKind::Chat,
        BillingMode::Free,
        true,
    )
    .await
    .expect("model should persist");
    assert_eq!(
        count_sql(&database, "SELECT COUNT(*) AS count FROM model".to_string()).await,
        1
    );
    assert_eq!(
        count_sql(
            &database,
            "SELECT COUNT(*) AS count FROM model_version".to_string(),
        )
        .await,
        1
    );

    let aggregates = ModelVersionedRepository::list(&database)
        .await
        .expect("terminal model list should load");
    assert_eq!(aggregates.len(), 1);
    let aggregate = &aggregates[0];
    assert_eq!(aggregate.root.id, created.id);
    assert_eq!(aggregate.root.current_version_id, aggregate.current.id);
    assert_eq!(aggregate.current.public_name, "public-model");
    assert_eq!(aggregate.current.upstream_model_name, "upstream-model");
    assert_eq!(aggregate.current.source_selection_mode, "INHERIT_ALL");
    assert!(aggregate.bindings.is_empty());

    let summaries = ModelRepository::list_summary(&database)
        .await
        .expect("manager summary should load from current versions");
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0].provider_name, "Provider 11");
    assert_eq!(summaries[0].model_name, "public-model");
}

#[tokio::test]
async fn execution_update_appends_version_and_preserves_previous_snapshot() {
    let database = TestDatabase::new_sqlite_default("model-terminal-version.sqlite").await;
    seed_provider(&database, 21, 22).await;
    let created = ModelRepository::create(
        &database,
        21,
        "before",
        None,
        ModelKind::Chat,
        BillingMode::Free,
        true,
    )
    .await
    .expect("model should persist");
    let before = ModelVersionedRepository::get(&database, created.id)
        .await
        .expect("first version should load");

    let updated = ModelRepository::update(
        &database,
        created.id,
        &UpdateModelData {
            model_name: Some("after".to_string()),
            real_model_name: Some(Some("upstream-after".to_string())),
            billing_mode: None,
            is_enabled: Some(false),
            is_direct_access_enabled: Some(false),
        },
    )
    .await
    .expect("execution update should append a version");
    let after = ModelVersionedRepository::get(&database, created.id)
        .await
        .expect("updated version should load");

    assert_ne!(before.current.id, after.current.id);
    assert_eq!(after.root.revision, before.root.revision + 1);
    assert_eq!(after.current.version_no, before.current.version_no + 1);
    assert_eq!(after.current.public_name, "after");
    assert_eq!(after.current.upstream_model_name, "upstream-after");
    assert!(!updated.is_enabled);
    assert!(!updated.is_direct_access_enabled);
}

#[tokio::test]
async fn model_soft_delete_hides_root_without_deleting_version_history() {
    let database = TestDatabase::new_sqlite_default("model-terminal-delete.sqlite").await;
    seed_provider(&database, 31, 32).await;
    let created = ModelRepository::create(
        &database,
        31,
        "delete-me",
        None,
        ModelKind::Chat,
        BillingMode::Free,
        true,
    )
    .await
    .expect("model should persist");
    let version_id = ModelVersionedRepository::get(&database, created.id)
        .await
        .expect("current version should load")
        .current
        .id;

    assert_eq!(
        ModelRepository::delete_with_dependents(&database, created.id)
            .await
            .expect("model should soft delete")
            .updated,
        1
    );
    assert!(
        ModelVersionedRepository::get(&database, created.id)
            .await
            .is_err()
    );

    let history_count = count_sql(
        &database,
        format!("SELECT COUNT(*) AS count FROM model_version WHERE id = {version_id}"),
    )
    .await;
    assert_eq!(history_count, 1);
}
