use super::{
    GroupItemSelectionStrategy, MemoryProviderKeyCursorStore, ProviderKeyCursorStore,
    ProviderKeySelectionFailure, ProviderKeySelectionOutcome, ProviderKeySelector,
    RedisProviderKeyCursorStore,
};
use crate::config::SecretEncryptionConfig;
use crate::service::catalog::CatalogService;
use crate::service::redis::RedisPool;
use crate::service::secret_encryption::{SecretDomain, SecretEncryptionService, SensitiveSecret};
use async_trait::async_trait;
use bb8::Pool;
use bb8_redis::RedisConnectionManager;
use cyder_database::TestDatabase;
use cyder_database::provider::{NewProvider, NewProviderApiKey, ProviderApiKeyRepository};
use cyder_domain::channel::{
    CHANNEL_CONFIG_STRUCTURE_VERSION, ChannelConfig, ChannelCredentialForm, ChannelType,
    KnownApiRootConfig,
};
use cyder_domain::enums::ProviderApiKeyMode;
use cyder_domain::provider::{Provider, ProviderCredentialSummary};
use std::env;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

const TEST_REDIS_STATE_TTL: Duration = Duration::from_secs(60);

async fn seed_provider(database: &cyder_database::runtime::DatabaseRuntime, id: i64) -> Provider {
    cyder_database::provider::ProviderRepository::create(
        database,
        &NewProvider {
            id,
            provider_key: format!("provider-key-cursor-{id}"),
            name: format!("Provider Key Cursor {id}"),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::Openai,
                ),
                base_url_override: Some("https://api.example.com/v1".to_string()),
                use_proxy: false,
            }),
        },
    )
    .await
    .expect("provider seed should succeed")
    .provider
}

async fn seed_provider_api_key(
    database: &cyder_database::runtime::DatabaseRuntime,
    id: i64,
    provider_id: i64,
    api_key: &str,
    created_at: i64,
) -> ProviderCredentialSummary {
    seed_provider_credential(
        database,
        id,
        provider_id,
        api_key,
        created_at,
        ChannelCredentialForm::ApiKey,
    )
    .await
}

async fn seed_provider_credential(
    database: &cyder_database::runtime::DatabaseRuntime,
    id: i64,
    provider_id: i64,
    api_key: &str,
    created_at: i64,
    credential_form: ChannelCredentialForm,
) -> ProviderCredentialSummary {
    let config: SecretEncryptionConfig = serde_yaml::from_str(
        "downstream_mode: one_time\nencryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
    )
    .expect("test secret config should parse");
    let service = SecretEncryptionService::from_config(&config);
    let secret = SensitiveSecret::new(api_key.to_string());
    let encrypted_secret = service
        .encrypt_current(SecretDomain::ProviderApiKey(id), &secret)
        .expect("provider test secret should encrypt");
    let secret_hmac = service
        .provider_secret_fingerprint(provider_id, &secret)
        .expect("provider test secret should fingerprint");
    let original =
        cyder_database::provider::ProviderVersionedRepository::get(database, provider_id)
            .await
            .unwrap();
    let temporary_channel = credential_form == ChannelCredentialForm::VertexServiceAccount;
    if temporary_channel {
        // This credential is retained from a real earlier Vertex configuration.
        // Current creation still rejects a form that does not match its owner.
        cyder_database::provider::ProviderVersionedRepository::update_provider(
            database,
            provider_id,
            original.root.revision,
            database.id_generator().generate_id(),
            original.root.updated_at + 1,
            cyder_domain::provider::ProviderVersionDraft {
                name: original.root.name.clone(),
                is_enabled: original.current.is_enabled,
                credential_selection_mode: original.current.credential_selection_mode.clone(),
                channel_type: ChannelType::VertexAi,
                config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
                channel_config: ChannelConfig::VertexAi(
                    cyder_domain::channel::VertexChannelConfig {
                        project: "synthetic-project".into(),
                        location: "us-central1".into(),
                        use_proxy: false,
                        generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                            ChannelType::VertexAi,
                        ),
                    },
                ),
            },
        )
        .await
        .unwrap();
    }
    let created = ProviderApiKeyRepository::insert(
        database,
        &NewProviderApiKey {
            id,
            provider_id,
            credential_form,
            description: Some("provider key cursor contract".to_string()),
            key_mask: cyder_domain::credential_mask::provider_credential_mask(api_key),
            encrypted_secret: encrypted_secret.to_stored_envelope(),
            secret_hmac: secret_hmac.as_str().to_string(),
            is_enabled: true,
            created_at,
            updated_at: created_at,
        },
    )
    .await
    .expect("provider api key seed should succeed");
    if temporary_channel {
        let current =
            cyder_database::provider::ProviderVersionedRepository::get(database, provider_id)
                .await
                .unwrap();
        cyder_database::provider::ProviderVersionedRepository::update_provider(
            database,
            provider_id,
            current.root.revision,
            database.id_generator().generate_id(),
            current.root.updated_at + 1,
            cyder_domain::provider::ProviderVersionDraft {
                name: original.root.name,
                is_enabled: original.current.is_enabled,
                credential_selection_mode: original.current.credential_selection_mode,
                channel_type: original.current.channel_type,
                config_structure_version: original.current.config_structure_version,
                channel_config: original.current.channel_config,
            },
        )
        .await
        .unwrap();
    }
    created
}

async fn selected_api_key(selector: &ProviderKeySelector, provider_id: i64) -> Option<i64> {
    match selector
        .select_provider_key(
            provider_id,
            ChannelCredentialForm::ApiKey,
            GroupItemSelectionStrategy::Queue,
        )
        .await
    {
        ProviderKeySelectionOutcome::Selected { selected_key, .. } => Some(selected_key.id),
        ProviderKeySelectionOutcome::Failed { .. } => None,
    }
}

async fn redis_pool_or_skip() -> Option<RedisPool> {
    let Ok(url) = env::var("CYDER_TEST_REDIS_URL") else {
        println!("skipping redis provider key cursor tests: CYDER_TEST_REDIS_URL is not set");
        return None;
    };
    let manager = RedisConnectionManager::new(url.as_str())
        .expect("CYDER_TEST_REDIS_URL should be a valid Redis URL");
    Some(
        Pool::builder()
            .max_size(4)
            .build(manager)
            .await
            .expect("test Redis pool should connect"),
    )
}

fn redis_cursor_store(pool: RedisPool, key_prefix: &str) -> RedisProviderKeyCursorStore {
    RedisProviderKeyCursorStore::new(pool, key_prefix.to_string(), TEST_REDIS_STATE_TTL)
}

struct FailingProviderKeyCursorStore;

#[async_trait]
impl ProviderKeyCursorStore for FailingProviderKeyCursorStore {
    async fn next_queue_index(
        &self,
        _provider_id: i64,
        _key_count: usize,
    ) -> Result<usize, crate::service::app_state::AppStoreError> {
        Err(crate::service::app_state::AppStoreError::CacheError(
            "injected cursor failure".to_string(),
        ))
    }

    async fn reset_provider_cursor(
        &self,
        _provider_id: i64,
    ) -> Result<(), crate::service::app_state::AppStoreError> {
        Ok(())
    }
}

#[tokio::test]
async fn memory_cursor_advances_wraps_and_handles_key_count_changes() {
    let store = MemoryProviderKeyCursorStore::default();

    assert_eq!(store.next_queue_index(42, 3).await.unwrap(), 0);
    assert_eq!(store.next_queue_index(42, 3).await.unwrap(), 1);
    assert_eq!(store.next_queue_index(42, 3).await.unwrap(), 2);
    assert_eq!(store.next_queue_index(42, 3).await.unwrap(), 0);

    assert_eq!(store.next_queue_index(7, 4).await.unwrap(), 0);
    assert_eq!(store.next_queue_index(7, 4).await.unwrap(), 1);
    assert_eq!(store.next_queue_index(7, 2).await.unwrap(), 0);
    assert_eq!(store.next_queue_index(7, 2).await.unwrap(), 1);
}

#[tokio::test]
async fn memory_cursor_reset_restarts_provider_from_zero() {
    let store = MemoryProviderKeyCursorStore::default();

    assert_eq!(store.next_queue_index(9, 3).await.unwrap(), 0);
    assert_eq!(store.next_queue_index(9, 3).await.unwrap(), 1);

    store.reset_provider_cursor(9).await.unwrap();

    assert_eq!(store.next_queue_index(9, 3).await.unwrap(), 0);
}

#[tokio::test]
async fn selector_reports_zero_single_and_random_outcomes_from_the_same_snapshot() {
    let test_db_context = TestDatabase::new_sqlite_phase1_for_test(
        "provider-key-selection-outcomes.sqlite",
        1_700_000_000_000,
    )
    .await;
    let database = test_db_context.runtime();

    let empty_provider = seed_provider(&database, 90_001).await;
    let single_provider = seed_provider(&database, 90_002).await;
    seed_provider_api_key(&database, 90_102, single_provider.id, "sk-single", 1).await;
    let random_provider = seed_provider(&database, 90_003).await;
    let random_key_ids = [90_103, 90_104, 90_105];
    for (created_at, key_id) in random_key_ids.into_iter().enumerate() {
        seed_provider_api_key(
            &database,
            key_id,
            random_provider.id,
            &format!("sk-random-{key_id}"),
            created_at as i64 + 1,
        )
        .await;
    }

    let catalog = Arc::new(CatalogService::new(database, true).await);
    let selector = ProviderKeySelector::new_memory(catalog).await;

    assert!(matches!(
        selector
            .select_provider_key(
                empty_provider.id,
                ChannelCredentialForm::ApiKey,
                GroupItemSelectionStrategy::Queue,
            )
            .await,
        ProviderKeySelectionOutcome::Failed {
            strategy: GroupItemSelectionStrategy::Queue,
            eligible_count: 0,
            failure: ProviderKeySelectionFailure::NoEnabledKey,
        }
    ));

    match selector
        .select_provider_key(
            single_provider.id,
            ChannelCredentialForm::ApiKey,
            GroupItemSelectionStrategy::Random,
        )
        .await
    {
        ProviderKeySelectionOutcome::Selected {
            strategy,
            eligible_count,
            selected_key,
        } => {
            assert_eq!(strategy, GroupItemSelectionStrategy::Random);
            assert_eq!(eligible_count, 1);
            assert_eq!(selected_key.id, 90_102);
        }
        ProviderKeySelectionOutcome::Failed { .. } => panic!("single key selection should succeed"),
    }

    for _ in 0..16 {
        match selector
            .select_provider_key(
                random_provider.id,
                ChannelCredentialForm::ApiKey,
                GroupItemSelectionStrategy::Random,
            )
            .await
        {
            ProviderKeySelectionOutcome::Selected {
                strategy,
                eligible_count,
                selected_key,
            } => {
                assert_eq!(strategy, GroupItemSelectionStrategy::Random);
                assert_eq!(eligible_count, 3);
                assert!(random_key_ids.contains(&selected_key.id));
            }
            ProviderKeySelectionOutcome::Failed { .. } => {
                panic!("random selection from three keys should succeed")
            }
        }
    }
}

#[tokio::test]
async fn selector_filters_mixed_credentials_before_queue_and_random_selection() {
    let test_db_context = TestDatabase::new_sqlite_phase1_for_test(
        "provider-key-selection-mixed-forms.sqlite",
        1_700_000_000_000,
    )
    .await;
    let database = test_db_context.runtime();
    let provider = seed_provider(&database, 90_004).await;
    let api_key_ids = [90_106, 90_108];
    seed_provider_api_key(&database, api_key_ids[0], provider.id, "sk-api-one", 1).await;
    seed_provider_credential(
        &database,
        90_107,
        provider.id,
        "vertex-service-account",
        2,
        ChannelCredentialForm::VertexServiceAccount,
    )
    .await;
    seed_provider_api_key(&database, api_key_ids[1], provider.id, "sk-api-two", 3).await;

    let catalog = Arc::new(CatalogService::new(database, true).await);
    let selector = ProviderKeySelector::new_memory(catalog).await;

    for expected_id in [
        api_key_ids[0],
        api_key_ids[1],
        api_key_ids[0],
        api_key_ids[1],
    ] {
        match selector
            .select_provider_key(
                provider.id,
                ChannelCredentialForm::ApiKey,
                GroupItemSelectionStrategy::Queue,
            )
            .await
        {
            ProviderKeySelectionOutcome::Selected {
                eligible_count,
                selected_key,
                ..
            } => {
                assert_eq!(eligible_count, 2);
                assert_eq!(selected_key.id, expected_id);
                assert_eq!(selected_key.credential_form, ChannelCredentialForm::ApiKey);
            }
            ProviderKeySelectionOutcome::Failed { .. } => {
                panic!("queue selection should use a compatible API-key credential")
            }
        }
    }

    for _ in 0..16 {
        match selector
            .select_provider_key(
                provider.id,
                ChannelCredentialForm::ApiKey,
                GroupItemSelectionStrategy::Random,
            )
            .await
        {
            ProviderKeySelectionOutcome::Selected {
                eligible_count,
                selected_key,
                ..
            } => {
                assert_eq!(eligible_count, 2);
                assert!(api_key_ids.contains(&selected_key.id));
                assert_eq!(selected_key.credential_form, ChannelCredentialForm::ApiKey);
            }
            ProviderKeySelectionOutcome::Failed { .. } => {
                panic!("random selection should use a compatible API-key credential")
            }
        }
    }

    match selector
        .select_provider_key(
            provider.id,
            ChannelCredentialForm::VertexServiceAccount,
            GroupItemSelectionStrategy::Random,
        )
        .await
    {
        ProviderKeySelectionOutcome::Selected {
            eligible_count,
            selected_key,
            ..
        } => {
            assert_eq!(eligible_count, 1);
            assert_eq!(selected_key.id, 90_107);
            assert_eq!(
                selected_key.credential_form,
                ChannelCredentialForm::VertexServiceAccount
            );
        }
        ProviderKeySelectionOutcome::Failed { .. } => {
            panic!("Vertex selection should use the compatible service-account credential")
        }
    }
}

#[tokio::test]
async fn cursor_failure_reports_runtime_state_with_snapshot_eligible_count() {
    let test_db_context = TestDatabase::new_sqlite_phase1_for_test(
        "provider-key-selection-cursor-failure.sqlite",
        1_700_000_000_000,
    )
    .await;
    let database = test_db_context.runtime();
    let provider = seed_provider(&database, 90_011).await;
    seed_provider_api_key(&database, 90_111, provider.id, "sk-one", 1).await;
    seed_provider_api_key(&database, 90_112, provider.id, "sk-two", 2).await;

    let catalog = Arc::new(CatalogService::new(database, true).await);
    let selector = ProviderKeySelector::new(
        catalog,
        Arc::new(FailingProviderKeyCursorStore) as Arc<dyn ProviderKeyCursorStore>,
    )
    .await;

    assert!(matches!(
        selector
            .select_provider_key(
                provider.id,
                ChannelCredentialForm::ApiKey,
                GroupItemSelectionStrategy::Queue,
            )
            .await,
        ProviderKeySelectionOutcome::Failed {
            strategy: GroupItemSelectionStrategy::Queue,
            eligible_count: 2,
            failure: ProviderKeySelectionFailure::RuntimeStateUnavailable,
        }
    ));
}

#[tokio::test]
async fn selectors_sharing_memory_cursor_rotate_provider_keys_globally() {
    let test_db_context = TestDatabase::new_sqlite_phase1_for_test(
        "provider-key-cursor-shared-selector.sqlite",
        1_700_000_000_000,
    )
    .await;
    let database = test_db_context.runtime();

    (async {
        let provider = seed_provider(&database, 91_001).await;
        seed_provider_api_key(&database, 91_101, provider.id, "sk-one", 1).await;
        seed_provider_api_key(&database, 91_102, provider.id, "sk-two", 2).await;
        seed_provider_api_key(&database, 91_103, provider.id, "sk-three", 3).await;

        let catalog = Arc::new(CatalogService::new(database, true).await);
        let cursor_store: Arc<dyn ProviderKeyCursorStore> =
            Arc::new(MemoryProviderKeyCursorStore::default());
        let selector_a =
            ProviderKeySelector::new(Arc::clone(&catalog), Arc::clone(&cursor_store)).await;
        let selector_b =
            ProviderKeySelector::new(Arc::clone(&catalog), Arc::clone(&cursor_store)).await;

        let provider_keys = catalog
            .get_provider_api_keys(provider.id)
            .await
            .expect("provider keys should load");
        let expected = provider_keys.iter().map(|key| key.id).collect::<Vec<_>>();

        assert_eq!(
            vec![
                selected_api_key(&selector_a, provider.id).await.unwrap(),
                selected_api_key(&selector_b, provider.id).await.unwrap(),
                selected_api_key(&selector_a, provider.id).await.unwrap(),
                selected_api_key(&selector_b, provider.id).await.unwrap(),
            ],
            vec![
                expected[0].clone(),
                expected[1].clone(),
                expected[2].clone(),
                expected[0].clone(),
            ]
        );
    })
    .await;
}

#[tokio::test]
async fn provider_api_key_invalidation_resets_memory_cursor() {
    let test_db_context = TestDatabase::new_sqlite_phase1_for_test(
        "provider-key-cursor-invalidation-reset.sqlite",
        1_700_000_000_000,
    )
    .await;
    let database = test_db_context.runtime();

    (async {
        let provider = seed_provider(&database, 92_001).await;
        seed_provider_api_key(&database, 92_101, provider.id, "sk-one", 1).await;
        seed_provider_api_key(&database, 92_102, provider.id, "sk-two", 2).await;
        seed_provider_api_key(&database, 92_103, provider.id, "sk-three", 3).await;

        let catalog = Arc::new(CatalogService::new(database, true).await);
        let selector = ProviderKeySelector::new_memory(Arc::clone(&catalog)).await;
        let provider_keys = catalog
            .get_provider_api_keys(provider.id)
            .await
            .expect("provider keys should load");
        let first_key = provider_keys
            .first()
            .expect("provider key list should not be empty")
            .id;

        assert_eq!(
            selected_api_key(&selector, provider.id).await,
            Some(first_key)
        );
        assert_ne!(
            selected_api_key(&selector, provider.id).await,
            Some(first_key)
        );

        catalog
            .invalidate_provider_api_keys(provider.id)
            .await
            .expect("provider key invalidation should succeed");

        assert_eq!(
            selected_api_key(&selector, provider.id).await,
            Some(first_key)
        );
    })
    .await;
}

#[tokio::test]
async fn redis_cursor_advances_wraps_and_handles_key_count_changes() {
    let Some(pool) = redis_pool_or_skip().await else {
        return;
    };
    let prefix = format!("runtime:test:{}:", Uuid::new_v4());
    let store = redis_cursor_store(pool, &prefix);

    assert_eq!(store.next_queue_index(93_001, 3).await.unwrap(), 0);
    assert_eq!(store.next_queue_index(93_001, 3).await.unwrap(), 1);
    assert_eq!(store.next_queue_index(93_001, 3).await.unwrap(), 2);
    assert_eq!(store.next_queue_index(93_001, 3).await.unwrap(), 0);

    assert_eq!(store.next_queue_index(93_002, 4).await.unwrap(), 0);
    assert_eq!(store.next_queue_index(93_002, 4).await.unwrap(), 1);
    assert_eq!(store.next_queue_index(93_002, 2).await.unwrap(), 0);
    assert_eq!(store.next_queue_index(93_002, 2).await.unwrap(), 1);
}

#[tokio::test]
async fn redis_cursor_reset_restarts_provider_from_zero() {
    let Some(pool) = redis_pool_or_skip().await else {
        return;
    };
    let prefix = format!("runtime:test:{}:", Uuid::new_v4());
    let store = redis_cursor_store(pool, &prefix);

    assert_eq!(store.next_queue_index(94_001, 3).await.unwrap(), 0);
    assert_eq!(store.next_queue_index(94_001, 3).await.unwrap(), 1);

    store.reset_provider_cursor(94_001).await.unwrap();

    assert_eq!(store.next_queue_index(94_001, 3).await.unwrap(), 0);
}

#[tokio::test]
async fn selectors_sharing_redis_cursor_rotate_provider_keys_globally() {
    let Some(pool) = redis_pool_or_skip().await else {
        return;
    };
    let prefix = format!("runtime:test:{}:", Uuid::new_v4());
    let test_db_context = TestDatabase::new_sqlite_phase1_for_test(
        "provider-key-redis-cursor-shared.sqlite",
        1_700_000_000_000,
    )
    .await;
    let database = test_db_context.runtime();

    (async {
        let provider = seed_provider(&database, 95_001).await;
        seed_provider_api_key(&database, 95_101, provider.id, "sk-one", 1).await;
        seed_provider_api_key(&database, 95_102, provider.id, "sk-two", 2).await;
        seed_provider_api_key(&database, 95_103, provider.id, "sk-three", 3).await;

        let catalog = Arc::new(CatalogService::new(database, true).await);
        let cursor_store: Arc<dyn ProviderKeyCursorStore> =
            Arc::new(redis_cursor_store(pool.clone(), &prefix));
        let selector_a =
            ProviderKeySelector::new(Arc::clone(&catalog), Arc::clone(&cursor_store)).await;
        let selector_b =
            ProviderKeySelector::new(Arc::clone(&catalog), Arc::clone(&cursor_store)).await;

        let provider_keys = catalog
            .get_provider_api_keys(provider.id)
            .await
            .expect("provider keys should load");
        let expected = provider_keys.iter().map(|key| key.id).collect::<Vec<_>>();

        assert_eq!(
            vec![
                selected_api_key(&selector_a, provider.id).await.unwrap(),
                selected_api_key(&selector_b, provider.id).await.unwrap(),
                selected_api_key(&selector_a, provider.id).await.unwrap(),
                selected_api_key(&selector_b, provider.id).await.unwrap(),
            ],
            vec![
                expected[0].clone(),
                expected[1].clone(),
                expected[2].clone(),
                expected[0].clone(),
            ]
        );
    })
    .await;
}

#[tokio::test]
async fn provider_api_key_invalidation_resets_redis_cursor_for_all_selectors() {
    let Some(pool) = redis_pool_or_skip().await else {
        return;
    };
    let prefix = format!("runtime:test:{}:", Uuid::new_v4());
    let test_db_context = TestDatabase::new_sqlite_phase1_for_test(
        "provider-key-redis-cursor-invalidation.sqlite",
        1_700_000_000_000,
    )
    .await;
    let database = test_db_context.runtime();

    (async {
        let provider = seed_provider(&database, 96_001).await;
        seed_provider_api_key(&database, 96_101, provider.id, "sk-one", 1).await;
        seed_provider_api_key(&database, 96_102, provider.id, "sk-two", 2).await;
        seed_provider_api_key(&database, 96_103, provider.id, "sk-three", 3).await;

        let catalog = Arc::new(CatalogService::new(database, true).await);
        let cursor_store: Arc<dyn ProviderKeyCursorStore> =
            Arc::new(redis_cursor_store(pool.clone(), &prefix));
        let selector_a =
            ProviderKeySelector::new(Arc::clone(&catalog), Arc::clone(&cursor_store)).await;
        let selector_b =
            ProviderKeySelector::new(Arc::clone(&catalog), Arc::clone(&cursor_store)).await;
        let provider_keys = catalog
            .get_provider_api_keys(provider.id)
            .await
            .expect("provider keys should load");
        let first_key = provider_keys
            .first()
            .expect("provider key list should not be empty")
            .id;

        assert_eq!(
            selected_api_key(&selector_a, provider.id).await,
            Some(first_key)
        );
        assert_ne!(
            selected_api_key(&selector_b, provider.id).await,
            Some(first_key)
        );

        catalog
            .invalidate_provider_api_keys(provider.id)
            .await
            .expect("provider key invalidation should succeed");

        assert_eq!(
            selected_api_key(&selector_a, provider.id).await,
            Some(first_key)
        );
    })
    .await;
}

#[tokio::test]
async fn redis_cursor_new_selector_extends_previous_queue_position() {
    let Some(pool) = redis_pool_or_skip().await else {
        return;
    };
    let prefix = format!("runtime:test:{}:", Uuid::new_v4());
    let test_db_context = TestDatabase::new_sqlite_phase1_for_test(
        "provider-key-redis-cursor-restart.sqlite",
        1_700_000_000_000,
    )
    .await;
    let database = test_db_context.runtime();

    (async {
        let provider = seed_provider(&database, 97_001).await;
        seed_provider_api_key(&database, 97_101, provider.id, "sk-one", 1).await;
        seed_provider_api_key(&database, 97_102, provider.id, "sk-two", 2).await;
        seed_provider_api_key(&database, 97_103, provider.id, "sk-three", 3).await;

        let catalog = Arc::new(CatalogService::new(database, true).await);
        let selector_a = ProviderKeySelector::new(
            Arc::clone(&catalog),
            Arc::new(redis_cursor_store(pool.clone(), &prefix)) as Arc<dyn ProviderKeyCursorStore>,
        )
        .await;
        let first = selected_api_key(&selector_a, provider.id)
            .await
            .expect("first selection should return a key");
        let second = selected_api_key(&selector_a, provider.id)
            .await
            .expect("second selection should return a key");
        assert_ne!(first, second);

        let restarted_selector = ProviderKeySelector::new(
            Arc::clone(&catalog),
            Arc::new(redis_cursor_store(pool, &prefix)) as Arc<dyn ProviderKeyCursorStore>,
        )
        .await;
        let third = selected_api_key(&restarted_selector, provider.id)
            .await
            .expect("third selection should return a key");

        let provider_keys = catalog
            .get_provider_api_keys(provider.id)
            .await
            .expect("provider keys should load");
        assert_eq!(third, provider_keys[2].id);
    })
    .await;
}

#[tokio::test]
async fn database_reload_failure_leaves_provider_selection_fail_closed() {
    let test_db_context = TestDatabase::new_sqlite_phase1_for_test(
        "provider-key-fail-closed.sqlite",
        1_700_000_000_000,
    )
    .await;
    let database = test_db_context.runtime();
    (async {
        let provider = seed_provider(&database, 98_001).await;
        seed_provider_api_key(&database, 98_101, provider.id, "sk-before-failure", 1).await;
        let catalog = Arc::new(CatalogService::new(database, true).await);
        let selector = ProviderKeySelector::new_memory(Arc::clone(&catalog)).await;
        assert_eq!(selected_api_key(&selector, provider.id).await, Some(98_101));

        test_db_context
            .execute_sqlite_batch("DROP TABLE provider_credential;")
            .await
            .expect("provider key table should drop for failure injection");

        assert!(
            catalog
                .invalidate_provider_api_keys(provider.id)
                .await
                .is_err()
        );
        assert!(matches!(
            selector
                .select_provider_key(
                    provider.id,
                    ChannelCredentialForm::ApiKey,
                    GroupItemSelectionStrategy::Queue,
                )
                .await,
            ProviderKeySelectionOutcome::Failed {
                strategy: GroupItemSelectionStrategy::Queue,
                eligible_count: 0,
                failure: ProviderKeySelectionFailure::RuntimeStateUnavailable,
            }
        ));
    })
    .await;
}

#[tokio::test]
async fn redis_provider_key_snapshot_round_trips_encrypted_material_and_masked_identity() {
    use crate::service::cache::redis::RedisCacheBackend;
    use crate::service::cache::repository::CacheRepository;
    use crate::service::cache::types::CacheProviderKey;

    let Some(pool) = redis_pool_or_skip().await else {
        return;
    };
    let prefix = format!("catalog:test:{}:", Uuid::new_v4());
    let repository = CacheRepository::new(
        RedisCacheBackend::new(pool, prefix),
        Some(TEST_REDIS_STATE_TTL),
    );
    let snapshot = vec![CacheProviderKey {
        id: 99_101,
        provider_id: 99_001,
        credential_form: cyder_domain::channel::ChannelCredentialForm::ApiKey,
        key_mask: "cyde****last".to_string(),
        revision: 1,
        description: None,
        is_enabled: true,
        created_at: 1,
        updated_at: 1,
        secret_ciphertext: vec![1, 2, 3, 4],
        secret_nonce: vec![0; 24],
        secret_format_version: 1,
        secret_key_fingerprint: "a".repeat(64),
    }];
    repository
        .set_positive("provider-keys", &snapshot)
        .await
        .expect("encrypted provider snapshot should write to Redis");
    let loaded = repository
        .get("provider-keys")
        .await
        .expect("encrypted provider snapshot should read from Redis")
        .expect("encrypted provider snapshot should exist");
    assert_eq!(loaded[0].id, snapshot[0].id);
    assert_eq!(loaded[0].key_mask, snapshot[0].key_mask);
    assert_eq!(loaded[0].revision, snapshot[0].revision);
    assert_eq!(loaded[0].secret_ciphertext, snapshot[0].secret_ciphertext);
    let serialized = serde_json::to_value(loaded.as_ref()).expect("snapshot should serialize");
    let text = serialized.to_string();
    assert!(!text.contains("api_key"));
    assert!(!text.contains("secret_hmac"));
    assert!(!format!("{:?}", loaded[0]).contains(&snapshot[0].secret_key_fingerprint));
    repository
        .delete("provider-keys")
        .await
        .expect("encrypted provider snapshot should delete from Redis");
}
