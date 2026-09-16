use std::sync::Arc;

use super::*;
use crate::config::SecretEncryptionConfig;
use crate::service::admin::mutation::AdminMutationRunner;
use crate::service::catalog::CatalogService;
use crate::service::secret_encryption::SecretEncryptionService;
use cyder_database::TestDatabase;
use cyder_database::provider::ProviderVersionedRepository;
use cyder_domain::cost::rate_card::CurrencyCode;
use cyder_domain::enums::{ProviderApiKeyMode, ReportedCostProfile, UpstreamProfileType};
use cyder_domain::provider::balance::{ProviderBalanceAuthType, ProviderBalanceQueryConfig};

fn service(catalog: Arc<CatalogService>) -> ProviderAdminService {
    let secret_config: SecretEncryptionConfig = serde_yaml::from_str(
        "downstream_mode: one_time\nencryption_key: '000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f'\n",
    )
    .expect("test Secret encryption config should parse");
    ProviderAdminService::new(
        Arc::new(AdminMutationRunner::new(catalog)),
        Arc::new(SecretEncryptionService::from_config(&secret_config)),
    )
}

#[test]
fn provider_secret_masks_always_hide_at_least_one_character() {
    for secret in ["a", "ab", "abc", "abcdef", "密钥甲乙丙"] {
        let (prefix, suffix) = secret_mask_parts(secret);
        assert!(
            prefix.chars().count() + suffix.chars().count() < secret.chars().count(),
            "mask fragments must not expose the complete secret"
        );
    }
}

#[test]
fn provider_credentials_remain_opaque_for_every_wire_recipe() {
    for profile in [
        UpstreamProfileType::Vertex,
        UpstreamProfileType::Openai,
        UpstreamProfileType::Gemini,
        UpstreamProfileType::OpenaiCompatible,
    ] {
        let secret = validate_provider_secret(format!("opaque-{profile:?}"))
            .expect("non-empty provider credentials should remain opaque");
        assert!(!secret.expose().is_empty());
    }
}

fn source(profile_type: UpstreamProfileType) -> UpstreamSourceCreateInput {
    let rerank_enabled =
        matches!(&profile_type, UpstreamProfileType::OpenaiCompatible).then_some(false);
    UpstreamSourceCreateInput {
        profile_type,
        reported_cost_profile: ReportedCostProfile::None,
        base_url: Some("https://provider.example.com/v1".to_string()),
        use_proxy: false,
        chat_completions_enabled: Some(true),
        chat_completions_path_override: None,
        embeddings_enabled: Some(true),
        embeddings_path_override: None,
        rerank_enabled,
        rerank_path_override: None,
        is_enabled: true,
        is_default: true,
    }
}

fn balance_config(url: &str, currency: &str) -> ProviderBalanceQueryConfig {
    ProviderBalanceQueryConfig {
        url: url.to_string(),
        auth_type: ProviderBalanceAuthType::BearerApiKey,
        currency: CurrencyCode::parse(currency).unwrap(),
        use_proxy: false,
        expression: "num(\"/balance\")".to_string(),
    }
}

#[tokio::test]
async fn provider_admin_balance_config_has_explicit_three_state_cas_without_versions() {
    let database = TestDatabase::new_sqlite_default("provider-admin-balance-config.sqlite").await;
    let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
    let service = service(catalog);
    let created = service
        .create_provider(ProviderUpsertInput {
            name: "Balance Provider".to_string(),
            key: "balance-provider".to_string(),
            is_enabled: Some(true),
            initial_source: None,
            provider_api_key_mode: Some(ProviderApiKeyMode::Queue),
        })
        .await
        .unwrap();
    assert!(created.provider.balance_query_config.is_none());
    let initial = ProviderVersionedRepository::get(&database.runtime(), created.id)
        .await
        .unwrap();

    let configured = service
        .update_provider(
            created.id,
            ProviderUpdateInput {
                expected_revision: 0,
                name: created.name.clone(),
                is_enabled: None,
                provider_api_key_mode: None,
                default_source_id: None,
                balance_query_config: Some(Some(balance_config(
                    "https://balance.example.com/account",
                    "CNY",
                ))),
            },
        )
        .await
        .unwrap();
    assert_eq!(configured.revision, 1);
    assert_eq!(
        configured
            .balance_query_config
            .as_ref()
            .unwrap()
            .currency
            .as_str(),
        "CNY"
    );
    let after_config = ProviderVersionedRepository::get(&database.runtime(), created.id)
        .await
        .unwrap();
    assert_eq!(
        after_config.root.current_version_id,
        initial.root.current_version_id
    );
    assert_eq!(after_config.current.version_no, initial.current.version_no);

    let omitted = service
        .update_provider(
            created.id,
            ProviderUpdateInput {
                expected_revision: 1,
                name: created.name.clone(),
                is_enabled: None,
                provider_api_key_mode: None,
                default_source_id: None,
                balance_query_config: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(omitted.revision, 1);
    assert_eq!(
        omitted
            .balance_query_config
            .as_ref()
            .unwrap()
            .currency
            .as_str(),
        "CNY"
    );

    let replaced = service
        .update_provider(
            created.id,
            ProviderUpdateInput {
                expected_revision: 1,
                name: created.name.clone(),
                is_enabled: None,
                provider_api_key_mode: None,
                default_source_id: None,
                balance_query_config: Some(Some(balance_config(
                    "https://balance.example.com/v2/account",
                    "USD",
                ))),
            },
        )
        .await
        .unwrap();
    assert_eq!(replaced.revision, 2);
    assert_eq!(
        replaced
            .balance_query_config
            .as_ref()
            .unwrap()
            .currency
            .as_str(),
        "USD"
    );

    let cleared = service
        .update_provider(
            created.id,
            ProviderUpdateInput {
                expected_revision: 2,
                name: created.name.clone(),
                is_enabled: None,
                provider_api_key_mode: None,
                default_source_id: None,
                balance_query_config: Some(None),
            },
        )
        .await
        .unwrap();
    assert_eq!(cleared.revision, 3);
    assert!(cleared.balance_query_config.is_none());

    let invalid = service
        .update_provider(
            created.id,
            ProviderUpdateInput {
                expected_revision: 3,
                name: created.name.clone(),
                is_enabled: None,
                provider_api_key_mode: None,
                default_source_id: None,
                balance_query_config: Some(Some(balance_config("file:///secret", "USD"))),
            },
        )
        .await;
    assert!(matches!(invalid, Err(ProviderAdminError::InvalidInput(_))));
    let unchanged = service.get_provider(created.id).await.unwrap();
    assert_eq!(unchanged.revision, 3);
    assert!(unchanged.balance_query_config.is_none());

    let stale = service
        .update_provider(
            created.id,
            ProviderUpdateInput {
                expected_revision: 2,
                name: created.name.clone(),
                is_enabled: None,
                provider_api_key_mode: None,
                default_source_id: None,
                balance_query_config: Some(Some(balance_config(
                    "https://balance.example.com/stale",
                    "USD",
                ))),
            },
        )
        .await;
    assert!(matches!(
        stale,
        Err(ProviderAdminError::RevisionConflict {
            provider_id,
            expected_revision: 2,
        }) if provider_id == created.id
    ));
}

#[tokio::test]
async fn provider_summary_balance_availability_tracks_provider_and_credential_lifecycle() {
    let database = TestDatabase::new_sqlite_default("provider-admin-balance-summary.sqlite").await;
    let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
    let service = service(catalog);
    let created = service
        .create_provider(ProviderUpsertInput {
            name: "Balance Summary".to_string(),
            key: "balance-summary".to_string(),
            is_enabled: Some(true),
            initial_source: None,
            provider_api_key_mode: Some(ProviderApiKeyMode::Queue),
        })
        .await
        .unwrap();
    let configured = service
        .update_provider(
            created.id,
            ProviderUpdateInput {
                expected_revision: 0,
                name: created.name.clone(),
                is_enabled: None,
                provider_api_key_mode: None,
                default_source_id: None,
                balance_query_config: Some(Some(balance_config(
                    "https://balance.example.com/account",
                    "USD",
                ))),
            },
        )
        .await
        .unwrap();
    let unavailable_without_key = service.list_provider_summaries().await.unwrap();
    assert!(!unavailable_without_key[0].balance_query_available);

    let key = service
        .create_provider_credential(
            created.id,
            CreateProviderCredentialInput {
                api_key: "balance-summary-secret".to_string(),
                description: Some("balance key".to_string()),
            },
        )
        .await
        .unwrap();
    assert!(service.list_provider_summaries().await.unwrap()[0].balance_query_available);

    service
        .update_provider_credential(
            created.id,
            key.id,
            UpdateProviderCredentialInput {
                description: key.description.clone(),
                is_enabled: false,
            },
        )
        .await
        .unwrap();
    assert!(!service.list_provider_summaries().await.unwrap()[0].balance_query_available);

    service
        .update_provider_credential(
            created.id,
            key.id,
            UpdateProviderCredentialInput {
                description: key.description,
                is_enabled: true,
            },
        )
        .await
        .unwrap();
    assert!(service.list_provider_summaries().await.unwrap()[0].balance_query_available);

    service
        .update_provider(
            created.id,
            ProviderUpdateInput {
                expected_revision: configured.revision,
                name: created.name.clone(),
                is_enabled: Some(false),
                provider_api_key_mode: None,
                default_source_id: None,
                balance_query_config: None,
            },
        )
        .await
        .unwrap();
    assert!(!service.list_provider_summaries().await.unwrap()[0].balance_query_available);
}

#[tokio::test]
async fn provider_admin_appends_versions_and_rejects_stale_cas() {
    let database = TestDatabase::new_sqlite_default("provider-admin-terminal-cas.sqlite").await;
    let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
    let service = service(catalog);
    let created = service
        .create_provider(ProviderUpsertInput {
            name: "Initial Provider".to_string(),
            key: "terminal-provider".to_string(),
            is_enabled: Some(true),
            initial_source: Some(source(UpstreamProfileType::Openai)),
            provider_api_key_mode: Some(ProviderApiKeyMode::Queue),
        })
        .await
        .expect("Provider Root and initial Version should persist");
    assert_eq!(created.provider.revision, 0);
    assert_eq!(created.upstream_sources.len(), 1);

    let updated = service
        .update_provider(
            created.provider.id,
            ProviderUpdateInput {
                expected_revision: 0,
                name: "Renamed Provider".to_string(),
                is_enabled: Some(true),
                provider_api_key_mode: Some(ProviderApiKeyMode::Random),
                default_source_id: None,
                balance_query_config: None,
            },
        )
        .await
        .expect("Provider update should append a Version");
    assert_eq!(updated.provider.revision, 1);
    assert_eq!(updated.provider.name, "Renamed Provider");
    assert_eq!(
        updated.provider.provider_api_key_mode,
        ProviderApiKeyMode::Random
    );

    let stale = service
        .update_provider(
            created.provider.id,
            ProviderUpdateInput {
                expected_revision: 0,
                name: "Stale".to_string(),
                is_enabled: None,
                provider_api_key_mode: None,
                default_source_id: None,
                balance_query_config: None,
            },
        )
        .await;
    assert!(matches!(
        stale,
        Err(ProviderAdminError::RevisionConflict {
            provider_id,
            expected_revision: 0,
        }) if provider_id == created.provider.id
    ));
}

#[tokio::test]
async fn source_creation_requires_explicit_provider_default_cas() {
    let database = TestDatabase::new_sqlite_default("provider-admin-terminal-source.sqlite").await;
    let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
    let service = service(catalog);
    let provider = service
        .create_provider(ProviderUpsertInput {
            name: "No Source".to_string(),
            key: "source-two-step".to_string(),
            is_enabled: Some(true),
            initial_source: None,
            provider_api_key_mode: Some(ProviderApiKeyMode::Queue),
        })
        .await
        .unwrap();

    let mut invalid = source(UpstreamProfileType::Openai);
    assert!(matches!(
        service
            .create_source(provider.provider.id, invalid.clone())
            .await,
        Err(ProviderAdminError::InvalidInput(_))
    ));
    invalid.is_default = false;
    let created = service
        .create_source(provider.provider.id, invalid)
        .await
        .expect("Source should be created without mutating Provider default identity");
    let updated = service
        .update_provider(
            provider.provider.id,
            ProviderUpdateInput {
                expected_revision: 0,
                name: provider.provider.name,
                is_enabled: None,
                provider_api_key_mode: None,
                default_source_id: Some(Some(created.id)),
                balance_query_config: None,
            },
        )
        .await
        .expect("Provider CAS should select the default Source");
    assert_eq!(updated.provider.revision, 1);
    assert!(updated.upstream_sources[0].is_default);
}

#[tokio::test]
async fn r97_provider_credential_commands_reject_a_different_provider_owner() {
    let database = TestDatabase::new_sqlite_default("r97-provider-credential-owner.sqlite").await;
    let catalog = Arc::new(CatalogService::new(database.runtime(), true).await);
    let service = service(catalog);
    let first = service
        .create_provider(ProviderUpsertInput {
            name: "R97 Credential Owner".to_string(),
            key: "r97-credential-owner".to_string(),
            is_enabled: Some(true),
            initial_source: None,
            provider_api_key_mode: Some(ProviderApiKeyMode::Queue),
        })
        .await
        .unwrap();
    let second = service
        .create_provider(ProviderUpsertInput {
            name: "R97 Credential Stranger".to_string(),
            key: "r97-credential-stranger".to_string(),
            is_enabled: Some(true),
            initial_source: None,
            provider_api_key_mode: Some(ProviderApiKeyMode::Queue),
        })
        .await
        .unwrap();
    let credential = service
        .create_provider_credential(
            first.provider.id,
            CreateProviderCredentialInput {
                api_key: "r97-provider-private-secret".to_string(),
                description: Some("owned by first provider".to_string()),
            },
        )
        .await
        .unwrap();

    assert!(matches!(
        service
            .update_provider_credential(
                second.provider.id,
                credential.id,
                UpdateProviderCredentialInput {
                    description: Some("cross-owner mutation".to_string()),
                    is_enabled: false,
                },
            )
            .await,
        Err(ProviderAdminError::NotFound(_))
            | Err(ProviderAdminError::Persistence(
                cyder_database::error::PersistenceError::NotFound(_)
            ))
    ));
    assert!(matches!(
        service
            .reveal_provider_credential(second.provider.id, credential.id)
            .await,
        Err(ProviderAdminError::NotFound(_))
            | Err(ProviderAdminError::Persistence(
                cyder_database::error::PersistenceError::NotFound(_)
            ))
    ));
    assert!(matches!(
        service
            .delete_provider_credential(second.provider.id, credential.id)
            .await,
        Err(ProviderAdminError::NotFound(_))
            | Err(ProviderAdminError::Persistence(
                cyder_database::error::PersistenceError::NotFound(_)
            ))
    ));
    let unchanged = service
        .get_provider_credential(first.provider.id, credential.id)
        .await
        .expect("the actual owner must retain its Credential");
    assert!(unchanged.is_enabled);
    assert_eq!(
        unchanged.description.as_deref(),
        Some("owned by first provider")
    );
}
