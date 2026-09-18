use cyder_database::provider::{
    NewProvider, NewProviderApiKey, ProviderApiKeyRepository, ProviderBalanceQueryRepository,
    ProviderRepository, ProviderVersionedRepository, UpdateProviderApiKeyMetadata,
    VersionedWriteOutcome,
};
use cyder_database::{StoredSecretEnvelope, TestDatabase};
use cyder_domain::channel::{
    ChannelConfig, ChannelCredentialForm, ChannelType, KnownApiRootConfig,
};
use cyder_domain::cost::rate_card::CurrencyCode;
use cyder_domain::enums::ProviderApiKeyMode;
use cyder_domain::provider::ProviderVersionDraft;
use cyder_domain::provider::balance::{ProviderBalanceAuthType, ProviderBalanceQueryConfig};

fn config() -> ProviderBalanceQueryConfig {
    ProviderBalanceQueryConfig {
        url: "https://balance.example.test/v1".to_string(),
        auth_type: ProviderBalanceAuthType::BearerApiKey,
        currency: CurrencyCode::parse("USD").unwrap(),
        use_proxy: false,
        expression: "num(\"/balance\")".to_string(),
    }
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 cyder_schema_test database"]
async fn provider_balance_root_cas_and_target_filter_match_postgres() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated cyder_schema_test database");
    let (authority, selected_database) = url
        .strip_prefix("postgres://")
        .or_else(|| url.strip_prefix("postgresql://"))
        .and_then(|rest| rest.split_once('/'))
        .expect("test PostgreSQL URL must be explicit");
    let host_port = authority.rsplit('@').next().unwrap_or_default();
    let port = host_port
        .strip_prefix("127.0.0.1:")
        .or_else(|| host_port.strip_prefix("localhost:"))
        .or_else(|| host_port.strip_prefix("[::1]:"));
    assert!(
        !url.contains('?')
            && !url.contains('#')
            && selected_database == "cyder_schema_test"
            && port.is_some_and(|port| {
                !port.is_empty()
                    && port.bytes().all(|byte| byte.is_ascii_digit())
                    && port.parse::<u16>().is_ok_and(|port| port != 0)
            }),
        "destructive test reset requires a dedicated loopback URL without overrides"
    );
    TestDatabase::reset_dedicated_postgres17_schema(&url, "cyder_schema_test", "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    ProviderRepository::create(
        &database,
        &NewProvider {
            id: 1,
            provider_key: "postgres-balance".to_string(),
            name: "PostgreSQL Balance".to_string(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Openai,
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
        },
    )
    .await
    .unwrap();
    ProviderApiKeyRepository::insert(
        &database,
        &NewProviderApiKey {
            id: 2,
            provider_id: 1,
            credential_form: ChannelCredentialForm::ApiKey,
            description: Some("primary".to_string()),
            key_prefix: "sk-p".to_string(),
            key_last4: "test".to_string(),
            encrypted_secret: StoredSecretEnvelope::new(vec![1, 2], vec![3; 24], 1, "a".repeat(64)),
            secret_hmac: "b".repeat(64),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
        },
    )
    .await
    .unwrap();
    let initial = ProviderVersionedRepository::get(&database, 1)
        .await
        .unwrap();
    let version_id = initial.root.current_version_id;
    assert_eq!(
        ProviderVersionedRepository::update_provider(
            &database,
            1,
            0,
            3,
            2,
            ProviderVersionDraft {
                name: initial.current.name,
                is_enabled: initial.current.is_enabled,
                credential_selection_mode: initial.current.credential_selection_mode,
                channel_type: initial.current.channel_type,
                config_structure_version: initial.current.config_structure_version,
                channel_config: initial.current.channel_config,
            },
            Some(config()),
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Updated {
            root_id: 1,
            revision: 1,
        }
    );
    let configured = ProviderVersionedRepository::get(&database, 1)
        .await
        .unwrap();
    assert_eq!(configured.root.current_version_id, version_id);
    assert_eq!(configured.root.balance_query_config, Some(config()));
    let targets = ProviderBalanceQueryRepository::list_targets(&database)
        .await
        .unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].credentials[0].credential_id, 2);

    ProviderApiKeyRepository::update_metadata(
        &database,
        1,
        2,
        &UpdateProviderApiKeyMetadata {
            description: Some("disabled".to_string()),
            is_enabled: false,
        },
    )
    .await
    .unwrap();
    assert!(
        ProviderBalanceQueryRepository::list_targets(&database)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(database.runtime().close_and_drain().await.completed);
}
