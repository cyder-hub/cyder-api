use super::*;
use crate::StoredSecretEnvelope;
use cyder_domain::channel::{ChannelApiId, KnownApiRootConfig};
use serde_json::Value;

fn stored_secret_fixture(seed: u8) -> StoredSecretEnvelope {
    StoredSecretEnvelope::new(
        vec![seed, seed.wrapping_add(1)],
        vec![seed; 24],
        1,
        format!("{seed:02x}").repeat(32),
    )
}

fn sample_input() -> BootstrapProviderInput {
    let provider_id = 101;
    let credential_id = 102;
    BootstrapProviderInput {
        provider_id,
        provider_key: "openai-api-example-com".to_string(),
        name: "OpenAI api.example.com".to_string(),
        channel_type: ChannelType::Openai,
        config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
        channel_config: ChannelConfig::Openai(KnownApiRootConfig {
            generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                cyder_domain::channel::ChannelType::Openai,
            ),
            base_url_override: Some("https://api.example.com/v1".into()),
            use_proxy: false,
        }),
        credential_form: ChannelCredentialForm::ApiKey,
        credential_selection_mode: ProviderApiKeyMode::Queue,
        credential_id,
        credential_description: Some("bootstrap key".to_string()),
        key_mask: "sk-t****test".to_string(),
        encrypted_secret: stored_secret_fixture(1),
        secret_hmac: "b".repeat(64),
    }
}

fn current_version_draft(provider: &ProviderCatalogAggregate) -> ProviderVersionDraft {
    ProviderVersionDraft {
        name: provider.root.name.clone(),
        is_enabled: provider.current.is_enabled,
        credential_selection_mode: provider.current.credential_selection_mode.clone(),
        channel_type: provider.current.channel_type,
        config_structure_version: provider.current.config_structure_version,
        channel_config: provider.current.channel_config.clone(),
    }
}

async fn provider_version_count(database: &crate::TestDatabase, provider_id: i64) -> i64 {
    database
        .runtime()
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    diesel_async::RunQueryDsl::first::<i64>(
                        provider_version::table
                            .filter(provider_version::dsl::provider_id.eq(provider_id))
                            .select(diesel::dsl::count_star()),
                        &mut **conn,
                    )
                    .await
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
        .unwrap()
}

#[tokio::test]
async fn bootstrap_provider_creates_provider_and_key_atomically() {
    let database = crate::TestDatabase::new_sqlite_phase1_for_test(
        "provider-bootstrap-atomic.sqlite",
        1_700_000_000_000,
    )
    .await;
    let result = crate::provider::ProviderRepository::bootstrap(&database, &sample_input())
        .await
        .expect("bootstrap should succeed");

    assert_eq!(result.provider.id, 101);
    assert_eq!(result.provider.provider_key, "openai-api-example-com");
    assert_eq!(result.provider.name, "OpenAI api.example.com");
    assert_eq!(result.provider.channel_type, ChannelType::Openai);
    assert_eq!(result.provider.config_structure_version, 2);
    assert_eq!(
        result
            .provider
            .channel_type
            .definition()
            .default_generation_api()
            .unwrap()
            .id,
        ChannelApiId::Responses
    );
    assert_eq!(
        result.created_credential.credential_form,
        ChannelCredentialForm::ApiKey
    );
    assert_eq!(result.created_credential.provider_id, result.provider.id);
    assert_eq!(result.created_credential.key_mask, "sk-t****test");
    assert_eq!(result.created_credential.revision, 1);

    assert_eq!(
        crate::provider::ProviderRepository::list_all(&database)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        ProviderApiKeyRepository::list_summaries_by_provider_id(&database, result.provider.id,)
            .await
            .unwrap()
            .len(),
        1,
    );
}

#[tokio::test]
async fn bootstrap_database_failure_rolls_back_provider_version_and_credential() {
    let database = crate::TestDatabase::new_sqlite_phase1_for_test(
        "provider-bootstrap-sql-failure.sqlite",
        1_700_000_000_000,
    )
    .await;
    let mut input = sample_input();
    // Rejected by the credential CHECK only after Provider root/version inserts.
    input.encrypted_secret =
        StoredSecretEnvelope::new(vec![1, 2], vec![1; 24], 0, "fixture".into());
    assert!(
        ProviderRepository::bootstrap(&database, &input)
            .await
            .is_err()
    );
    assert!(
        ProviderRepository::get_by_id(&database, input.provider_id)
            .await
            .is_err()
    );
    assert_eq!(
        provider_version_count(&database, input.provider_id).await,
        0
    );
    assert!(
        ProviderApiKeyRepository::list_summaries_by_provider_id(&database, input.provider_id)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn bootstrap_rejects_incompatible_credential_form_before_writes() {
    let database = crate::TestDatabase::new_sqlite_phase1_for_test(
        "provider-bootstrap-form.sqlite",
        1_700_000_000_000,
    )
    .await;
    let mut input = sample_input();
    input.channel_type = ChannelType::VertexAi;
    input.channel_config = ChannelConfig::VertexAi(cyder_domain::channel::VertexChannelConfig {
        generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
            cyder_domain::channel::ChannelType::VertexAi,
        ),
        project: "fixture-project".into(),
        location: "global".into(),
        use_proxy: false,
    });
    assert!(matches!(
        ProviderRepository::bootstrap(&database, &input).await,
        Err(PersistenceError::ParamInvalid(_))
    ));
    assert!(
        ProviderRepository::list_all(&database)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        provider_version_count(&database, input.provider_id).await,
        0
    );
}

#[test]
fn bootstrap_debug_redacts_secret_hmac_and_unvalidated_config() {
    let mut input = sample_input();
    input.secret_hmac = "sentinel-private-hmac".into();
    input.channel_config = ChannelConfig::Openai(KnownApiRootConfig {
        generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
            cyder_domain::channel::ChannelType::Openai,
        ),
        base_url_override: Some("https://user:sentinel-private-url@example.com/v1".into()),
        use_proxy: false,
    });
    let debug = format!("{input:?}");
    assert!(debug.contains("<redacted>"));
    assert!(!debug.contains("sentinel-private"));
    assert!(!debug.contains(input.encrypted_secret.key_fingerprint()));
}

#[test]
fn provider_mutation_dtos_reject_retired_source_and_ignored_key_updates() {
    let current = serde_json::json!({
        "id": 1, "provider_key": "provider", "name": "Provider", "is_enabled": true,
        "created_at": 0, "updated_at": 0, "credential_selection_mode": "QUEUE",
        "channel_type": "OPENAI", "config_structure_version": 2,
        "channel_config": {"channel_type": "OPENAI", "config": {"base_url_override": null, "use_proxy": false, "generation_api_policy": {"default_api":"responses","disabled_apis":[]}}}
    });
    assert!(serde_json::from_value::<NewProvider>(current.clone()).is_ok());
    for retired in ["source", "default_source_id", "provider_api_key_mode"] {
        let mut value = current.clone();
        value[retired] = Value::Null;
        assert!(serde_json::from_value::<NewProvider>(value).is_err());
    }
    assert!(
        serde_json::from_value::<UpdateProviderData>(serde_json::json!({"name": "updated"}))
            .is_ok()
    );
    assert!(
        serde_json::from_value::<UpdateProviderData>(
            serde_json::json!({"provider_key": "ignored"})
        )
        .is_err()
    );
}

#[tokio::test]
async fn provider_summary_list_returns_lightweight_rows() {
    let database = crate::TestDatabase::new_sqlite_phase1_for_test(
        "provider-summary-list.sqlite",
        1_700_000_000_000,
    )
    .await;
    crate::provider::ProviderRepository::bootstrap(&database, &sample_input())
        .await
        .expect("bootstrap should succeed");

    let rows = crate::provider::ProviderRepository::list_summary(&database)
        .await
        .expect("provider summaries should list");
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.id, 101);
    assert_eq!(row.provider_key, "openai-api-example-com");
    assert_eq!(row.name, "OpenAI api.example.com");
    assert!(row.is_enabled);
    assert_eq!(row.channel_type, ChannelType::Openai);
}

#[test]
fn provider_detail_contract_uses_variant_fields() {
    let detail = ProviderDetail {
        provider: ProviderAggregate {
            provider: Provider {
                id: 1,
                current_version_id: 1,
                revision: 0,
                provider_key: "openai".into(),
                name: "OpenAI".into(),
                is_enabled: true,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
                credential_selection_mode: ProviderApiKeyMode::Queue,
                channel_type: ChannelType::Openai,
                config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
                channel_config: ChannelConfig::Openai(KnownApiRootConfig::default()),
            },
        },
        credentials: vec![],
        request_patch_variants: vec![],
    };

    let value = serde_json::to_value(detail).expect("provider detail should serialize");
    let object = value
        .as_object()
        .expect("detail should serialize as object");
    assert!(matches!(object.get("credentials"), Some(Value::Array(_))));
    assert!(matches!(
        object.get("request_patch_variants"),
        Some(Value::Array(_))
    ));
    assert!(object.get("request_patches").is_none());
    assert!(object.get("custom_fields").is_none());
    assert_eq!(object["provider"]["channel_type"], "OPENAI");
    assert!(object.get("api_keys").is_none());
    assert!(object["provider"].get("upstream_sources").is_none());
    assert!(object["provider"].get("endpoint").is_none());
    assert!(object["provider"].get("provider_type").is_none());
    assert!(object["provider"].get("use_proxy").is_none());
}

#[tokio::test]
async fn provider_aggregate_update_and_delete_are_atomic() {
    let database = crate::TestDatabase::new_sqlite_phase1_for_test(
        "provider-aggregate-crud.sqlite",
        1_700_000_000_000,
    )
    .await;
    ProviderRepository::create(
        &database,
        &NewProvider {
            id: 401,
            provider_key: "aggregate-provider".into(),
            name: "Aggregate Provider".into(),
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
    let updated = ProviderRepository::update(
        &database,
        401,
        &UpdateProviderData {
            name: Some("Updated Provider".into()),
            is_enabled: None,
            credential_selection_mode: None,
            channel_config: Some(ChannelConfig::Openai(KnownApiRootConfig {
                generation_api_policy: cyder_domain::channel::GenerationApiPolicy::initial(
                    cyder_domain::channel::ChannelType::Openai,
                ),
                base_url_override: Some("https://new.example.com/v1".into()),
                use_proxy: true,
            })),
        },
    )
    .await
    .unwrap();
    assert_eq!(updated.name, "Updated Provider");
    assert_eq!(updated.provider_key, "aggregate-provider");
    assert_eq!(
        updated.channel_config.explicit_base_url(),
        Some("https://new.example.com/v1")
    );
    assert!(updated.channel_config.use_proxy());
    assert_eq!(
        ProviderRepository::delete_with_dependents(&database, 401)
            .await
            .unwrap()
            .updated,
        1
    );
    assert!(ProviderRepository::get_by_id(&database, 401).await.is_err());
}

#[tokio::test]
async fn channel_instance_has_one_typed_configuration_and_code_owned_generation_default() {
    let database = crate::TestDatabase::new_sqlite_phase1_for_test(
        "provider-channel-config.sqlite",
        1_700_000_000_000,
    )
    .await;
    let created = ProviderRepository::create(
        &database,
        &NewProvider {
            id: 411,
            provider_key: "channel-provider".into(),
            name: "Channel Provider".into(),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Gemini,
            config_structure_version: cyder_domain::channel::CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Gemini(KnownApiRootConfig::for_channel(
                cyder_domain::channel::ChannelType::Gemini,
            )),
        },
    )
    .await
    .unwrap();
    assert_eq!(created.channel_type, ChannelType::Gemini);
    assert_eq!(
        created
            .channel_type
            .definition()
            .default_generation_api()
            .unwrap()
            .id,
        ChannelApiId::GenerateContent
    );
    let loaded = ProviderRepository::get_by_key(&database, "channel-provider")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(loaded.channel_config, created.channel_config);
    assert_eq!(loaded.current_version_id, created.current_version_id);
    assert_eq!(
        ProviderVersionedRepository::list(&database)
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn provider_key_repository_enforces_safe_projection_membership_and_hmac_lifecycle() {
    let database = crate::TestDatabase::new_sqlite_phase1_for_test(
        "provider-key-repository.sqlite",
        1_700_000_000_000,
    )
    .await;
    (async {
        crate::provider::ProviderRepository::create(
            &database,
            &NewProvider {
                id: 501,
                provider_key: "repository-provider".to_string(),
                name: "Repository Provider".to_string(),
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
        .expect("provider should seed");
        crate::provider::ProviderRepository::create(
            &database,
            &NewProvider {
                id: 502,
                provider_key: "other-provider".to_string(),
                name: "Other Provider".to_string(),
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
        .expect("other provider should seed");

        let new_key = |id| NewProviderApiKey {
            id,
            provider_id: 501,
            credential_form: ChannelCredentialForm::ApiKey,
            description: Some("primary".to_string()),
            key_mask: "sk-r****cret".to_string(),
            encrypted_secret: stored_secret_fixture((id & 0xff) as u8),
            secret_hmac: "c".repeat(64),
            is_enabled: true,
            created_at: id,
            updated_at: id,
        };

        let summary = ProviderApiKeyRepository::insert(&database, &new_key(601))
            .await
            .expect("provider key should insert");
        let json = serde_json::to_value(&summary).expect("summary should serialize");
        let object = json.as_object().expect("summary should be an object");
        for forbidden in [
            "api_key",
            "secret_ciphertext",
            "secret_nonce",
            "secret_format_version",
            "secret_key_fingerprint",
            "secret_hmac",
        ] {
            assert!(!object.contains_key(forbidden));
        }
        ProviderApiKeyRepository::insert(&database, &new_key(602))
            .await
            .expect("separate Provider Credential roots may share a secret fingerprint");
        assert!(
            ProviderApiKeyRepository::update_metadata(
                &database,
                502,
                601,
                &UpdateProviderApiKeyMetadata {
                    expected_revision: 1,
                    description: None,
                    is_enabled: false,
                },
            )
            .await
            .is_err()
        );

        ProviderApiKeyRepository::update_metadata(
            &database,
            501,
            601,
            &UpdateProviderApiKeyMetadata {
                expected_revision: 1,
                description: Some("disabled".to_string()),
                is_enabled: false,
            },
        )
        .await
        .expect("metadata update should succeed");
        assert!(
            ProviderApiKeyRepository::insert(&database, &new_key(602))
                .await
                .is_err(),
            "the same credential root ID cannot be recreated"
        );

        let stored = ProviderApiKeyRepository::get_stored_by_id(&database, 501, 601)
            .await
            .expect("stored provider key should load");
        let debug = format!("{stored:?}");
        assert!(debug.contains("<redacted>"));
        assert!(!debug.contains("sk-repository-secret"));
        assert!(!debug.contains(stored.secret_hmac.as_deref().unwrap_or_default()));

        ProviderApiKeyRepository::soft_delete(&database, 501, 601, 2)
            .await
            .expect("provider key soft delete should succeed");
        assert!(
            ProviderApiKeyRepository::get_stored_by_id(&database, 501, 601)
                .await
                .is_err()
        );
        ProviderApiKeyRepository::insert(&database, &new_key(603))
            .await
            .expect("a new Provider Credential root may reuse the same secret fingerprint");
    })
    .await;
}

async fn fixed_balance_fixture() -> crate::TestDatabase {
    let database = crate::TestDatabase::new_sqlite_phase1_for_test(
        "provider-fixed-balance.sqlite",
        1_700_000_000_000,
    )
    .await;
    let runtime = database.runtime();
    ProviderRepository::create(
        &runtime,
        &NewProvider {
            id: 101,
            provider_key: "fixed-balance".into(),
            name: "Fixed balance".into(),
            is_enabled: true,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
            credential_selection_mode: ProviderApiKeyMode::Queue,
            channel_type: ChannelType::Deepseek,
            config_structure_version: CHANNEL_CONFIG_STRUCTURE_VERSION,
            channel_config: ChannelConfig::Deepseek(KnownApiRootConfig::for_channel(
                ChannelType::Deepseek,
            )),
        },
    )
    .await
    .unwrap();
    ProviderCredentialRepository::create(
        &runtime,
        &NewProviderCredential {
            id: 102,
            provider_id: 101,
            credential_form: ChannelCredentialForm::ApiKey,
            description: None,
            key_mask: "kept****mask".into(),
            encrypted_secret: stored_secret_fixture(1),
            secret_hmac: "synthetic-fixed-hmac".into(),
            is_enabled: true,
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
        },
    )
    .await
    .unwrap();
    database
}

#[tokio::test]
async fn balance_fixed_strategy_survives_root_cas_without_creating_provider_history() {
    let database = fixed_balance_fixture().await;
    let runtime = database.runtime();
    let initial = ProviderVersionedRepository::get(&runtime, 101)
        .await
        .unwrap();
    let mut draft = current_version_draft(&initial);
    draft.name = "Renamed balance provider".into();
    ProviderVersionedRepository::update_provider(
        &runtime,
        101,
        initial.root.revision,
        103,
        initial.root.updated_at + 1,
        draft.clone(),
    )
    .await
    .unwrap();
    assert!(
        ProviderVersionedRepository::update_provider(
            &runtime,
            101,
            initial.root.revision,
            104,
            initial.root.updated_at + 2,
            draft
        )
        .await
        .is_err()
    );
    let updated = ProviderVersionedRepository::get(&runtime, 101)
        .await
        .unwrap();
    assert_eq!(
        updated.root.current_version_id,
        initial.root.current_version_id
    );
    assert_eq!(
        ProviderBalanceQueryRepository::list_targets(&runtime)
            .await
            .unwrap()[0]
            .channel_config
            .channel_type(),
        ChannelType::Deepseek
    );
    assert_eq!(provider_version_count(&database, 101).await, 1);
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn channel_type_changes_switch_current_fixed_balance_eligibility() {
    let database = fixed_balance_fixture().await;
    let runtime = database.runtime();
    let initial = ProviderVersionedRepository::get(&runtime, 101)
        .await
        .unwrap();
    let mut draft = current_version_draft(&initial);
    draft.channel_type = ChannelType::Openai;
    draft.channel_config = ChannelConfig::Openai(KnownApiRootConfig::default());
    ProviderVersionedRepository::update_provider(
        &runtime,
        101,
        initial.root.revision,
        103,
        initial.root.updated_at + 1,
        draft,
    )
    .await
    .unwrap();
    assert!(
        ProviderBalanceQueryRepository::list_targets(&runtime)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        ProviderBalanceQueryRepository::list_available_provider_ids(&runtime)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        ProviderBalanceQueryRepository::load_current_credential(&runtime, 101, 102)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        ProviderVersionedRepository::list_versions(&runtime, 101)
            .await
            .unwrap()
            .len(),
        2
    );
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn balance_target_snapshot_filters_lifecycle_and_revalidates_credentials() {
    let database = fixed_balance_fixture().await;
    let runtime = database.runtime();
    let targets = ProviderBalanceQueryRepository::list_targets(&runtime)
        .await
        .unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].credentials[0].key_mask, "kept****mask");
    assert_eq!(
        ProviderBalanceQueryRepository::list_available_provider_ids(&runtime)
            .await
            .unwrap(),
        vec![101]
    );
    ProviderCredentialRepository::update(
        &runtime,
        101,
        102,
        &UpdateProviderCredentialMetadata {
            expected_revision: 1,
            description: None,
            is_enabled: false,
        },
    )
    .await
    .unwrap();
    assert!(
        ProviderBalanceQueryRepository::list_targets(&runtime)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        ProviderBalanceQueryRepository::load_current_credential(&runtime, 101, 102)
            .await
            .unwrap()
            .is_none()
    );
    ProviderCredentialRepository::delete(&runtime, 101, 102, 2)
        .await
        .unwrap();
    assert!(
        ProviderBalanceQueryRepository::load_current_credential(&runtime, 101, 102)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        ProviderCredentialRepository::get_historical(&runtime, 101, 102)
            .await
            .unwrap()
            .key_mask,
        "kept****mask"
    );
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn retired_balance_config_cannot_enter_current_provider_storage() {
    let database = fixed_balance_fixture().await;
    let runtime = database.runtime();
    let provider = ProviderRepository::get_by_id(&runtime, 101).await.unwrap();
    assert!(
        serde_json::to_value(&provider)
            .unwrap()
            .get("balance_query_config")
            .is_none()
    );
    let mut dto = serde_json::json!({"id":provider.id,"provider_key":provider.provider_key,"name":provider.name,"is_enabled":provider.is_enabled,"created_at":provider.created_at,"updated_at":provider.updated_at,"credential_selection_mode":provider.credential_selection_mode,"channel_type":provider.channel_type,"config_structure_version":provider.config_structure_version,"channel_config":provider.channel_config});
    assert!(serde_json::from_value::<NewProvider>(dto.clone()).is_ok());
    dto["balance_query_config"] =
        serde_json::json!({"url":"https://arbitrary.invalid/", "expression":"0"});
    assert!(serde_json::from_value::<NewProvider>(dto).is_err());
    assert!(
        database
            .execute_batch("SELECT balance_query_config_json FROM provider")
            .await
            .is_err()
    );
    assert_eq!(
        ProviderBalanceQueryRepository::list_targets(&runtime)
            .await
            .unwrap()
            .len(),
        1
    );
    runtime.close_and_drain().await;
}

#[tokio::test]
async fn missing_and_deleted_provider_reads_keep_typed_not_found() {
    let database = fixed_balance_fixture().await;
    let runtime = database.runtime();
    assert!(matches!(
        ProviderRepository::get_detail_by_id(&runtime, 999).await,
        Err(PersistenceError::NotFound(_))
    ));
    ProviderRepository::delete_with_dependents(&runtime, 101)
        .await
        .unwrap();
    assert!(matches!(
        ProviderRepository::get_detail_by_id(&runtime, 101).await,
        Err(PersistenceError::NotFound(_))
    ));
    runtime.close_and_drain().await;
}
