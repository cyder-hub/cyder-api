use cyder_database::{
    StoredSecretEnvelope, TestDatabase,
    provider::{
        NewProvider, NewProviderCredential, ProviderBalanceQueryRepository,
        ProviderCredentialRepository, ProviderRepository,
    },
};
use cyder_domain::{
    channel::{ChannelConfig, ChannelCredentialForm, ChannelType, GenerationApiPolicy},
    enums::ProviderApiKeyMode,
    provider::balance::AllowanceStrategy,
};
const NOW: i64 = 1_700_000_000_000;

fn config(channel: ChannelType, proxy: bool) -> ChannelConfig {
    let mut json = serde_json::json!({"use_proxy":proxy,"generation_api_policy":GenerationApiPolicy::initial(channel)});
    if channel == ChannelType::VertexAi {
        json["project"] = "synthetic-project".into();
        json["location"] = "us-central1".into();
    } else if matches!(
        channel,
        ChannelType::OpenaiCompatible
            | ChannelType::ResponsesCompatible
            | ChannelType::AnthropicCompatible
            | ChannelType::GeminiCompatible
            | ChannelType::Cliproxyapi
            | ChannelType::NewApi
    ) {
        json["base_url"] = if matches!(channel, ChannelType::Cliproxyapi | ChannelType::NewApi) {
            "https://synthetic.invalid"
        } else {
            "https://synthetic.invalid/v1"
        }
        .into();
    } else {
        json["base_url_override"] = serde_json::Value::Null;
    }
    ChannelConfig::from_json(channel, &json.to_string()).unwrap()
}

async fn selection_and_revalidation(db: TestDatabase) {
    let runtime = db.runtime();
    let mut supported = Vec::new();
    let mut credentials = Vec::new();
    for channel in ChannelType::ALL {
        let id = runtime.id_generator().generate_id();
        let key_id = runtime.id_generator().generate_id();
        ProviderRepository::create(
            &runtime,
            &NewProvider {
                id,
                provider_key: format!("synthetic-{id}"),
                name: format!("Synthetic {id}"),
                is_enabled: true,
                created_at: NOW,
                updated_at: NOW,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: channel,
                channel_config: config(channel, false),
            },
        )
        .await
        .unwrap();
        ProviderCredentialRepository::create(
            &runtime,
            &NewProviderCredential {
                id: key_id,
                provider_id: id,
                credential_form: if channel == ChannelType::VertexAi {
                    ChannelCredentialForm::VertexServiceAccount
                } else {
                    ChannelCredentialForm::ApiKey
                },
                description: None,
                key_mask: "kept****mask".into(),
                encrypted_secret: StoredSecretEnvelope::new(
                    vec![1; 32],
                    vec![3; 24],
                    "a".repeat(64),
                ),
                secret_hmac: "b".repeat(64),
                is_enabled: true,
                created_at: NOW,
                updated_at: NOW,
            },
        )
        .await
        .unwrap();
        if AllowanceStrategy::for_channel(channel).is_some() {
            supported.push(id);
            credentials.push((id, key_id, channel));
        }
    }
    supported.sort_unstable();
    let available = ProviderBalanceQueryRepository::list_available_provider_ids(&runtime)
        .await
        .unwrap();
    let targets = ProviderBalanceQueryRepository::list_targets(&runtime)
        .await
        .unwrap();
    assert_eq!(available, supported);
    assert_eq!(
        targets.iter().map(|t| t.provider_id).collect::<Vec<_>>(),
        available
    );
    assert_eq!(targets.len(), 7);
    let (id, key, strategy) = credentials[0];
    let before = ProviderBalanceQueryRepository::load_current_credential(&runtime, id, key)
        .await
        .unwrap()
        .unwrap();
    assert!(!before.use_proxy);
    assert_eq!(before.stored.key_mask, "kept****mask");
    let replacement = config(strategy, true);
    cyder_database::provider::ProviderVersionedRepository::update_provider(
        &runtime,
        id,
        cyder_database::provider::ProviderVersionedRepository::get(&runtime, id)
            .await
            .unwrap()
            .root
            .revision,
        runtime.id_generator().generate_id(),
        NOW + 1,
        cyder_domain::provider::ProviderVersionDraft {
            name: format!("Synthetic {id}"),
            is_enabled: true,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: strategy,
            channel_config: replacement,
        },
    )
    .await
    .unwrap();
    assert!(
        ProviderBalanceQueryRepository::load_current_credential(&runtime, id, key)
            .await
            .unwrap()
            .unwrap()
            .use_proxy
    );
    db.execute_batch(format!(
        "UPDATE provider_credential SET is_enabled=FALSE, revision=revision+1 WHERE id={key}"
    ))
    .await
    .unwrap();
    assert!(
        ProviderBalanceQueryRepository::load_current_credential(&runtime, id, key)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !ProviderBalanceQueryRepository::list_available_provider_ids(&runtime)
            .await
            .unwrap()
            .contains(&id)
    );
    db.execute_batch(format!(
        "UPDATE provider_credential SET is_enabled=TRUE, revision=revision+1 WHERE id={key}"
    ))
    .await
    .unwrap();
    ProviderCredentialRepository::delete(&runtime, id, key, 3)
        .await
        .unwrap();
    assert!(
        ProviderBalanceQueryRepository::load_current_credential(&runtime, id, key)
            .await
            .unwrap()
            .is_none()
    );
    let (other, other_key, _) = credentials[1];
    assert!(
        ProviderBalanceQueryRepository::load_current_credential(&runtime, other, key)
            .await
            .unwrap()
            .is_none()
    );
    ProviderRepository::delete_with_dependents(&runtime, other)
        .await
        .unwrap();
    assert!(
        ProviderBalanceQueryRepository::load_current_credential(&runtime, other, other_key)
            .await
            .unwrap()
            .is_none()
    );
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn sqlite_seven_strategy_selection_and_credential_revalidation() {
    let mut fixture = crate::bootstrap::Fixture::new(false);
    selection_and_revalidation(fixture.repository().await).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL test resource; run serially"]
async fn postgres_seven_strategy_selection_and_credential_revalidation() {
    let mut fixture = crate::bootstrap::Fixture::new(true);
    selection_and_revalidation(fixture.repository().await).await;
}
