use super::*;
use crate::StoredSecretEnvelope;
use crate::provider::UpdateUpstreamSourceData;
use cyder_domain::enums::{BillingMode, ModelKind, UpstreamProfileType};
use cyder_domain::provider::UpstreamSource;
use cyder_domain::provider::balance::{ProviderBalanceAuthType, ProviderBalanceQueryConfig};
use serde_json::Value;

fn stored_secret_fixture(seed: u8) -> StoredSecretEnvelope {
    StoredSecretEnvelope::new(
        vec![seed, seed.wrapping_add(1)],
        vec![seed; 24],
        1,
        format!("{seed:02x}").repeat(32),
    )
}

fn sample_input(real_model_name: Option<&str>) -> BootstrapProviderInput {
    let provider_id = 101;
    let provider_api_key_id = 102;
    BootstrapProviderInput {
        provider_id,
        provider_key: "openai-api-example-com".to_string(),
        name: "OpenAI api.example.com".to_string(),
        source: NewUpstreamSource {
            id: 103,
            provider_id,
            profile_type: UpstreamProfileType::Openai,
            base_url: "https://api.example.com/v1".to_string(),
            use_proxy: false,
            is_enabled: true,
            is_default: true,
            created_at: 1,
            updated_at: 1,
            ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
        },
        provider_api_key_mode: ProviderApiKeyMode::Queue,
        provider_api_key_id,
        api_key_description: Some("bootstrap key".to_string()),
        key_prefix: "sk-t".to_string(),
        key_last4: "test".to_string(),
        encrypted_secret: stored_secret_fixture(1),
        secret_hmac: "b".repeat(64),
        model_name: "gpt-4o-mini".to_string(),
        real_model_name: real_model_name.map(ToString::to_string),
        model_kind: ModelKind::Chat,
        billing_mode: cyder_domain::enums::BillingMode::Metered,
    }
}

fn balance_config() -> ProviderBalanceQueryConfig {
    ProviderBalanceQueryConfig {
        url: "https://balance.example.test/v1?scope=all".to_string(),
        auth_type: ProviderBalanceAuthType::BearerApiKey,
        currency: cyder_domain::cost::rate_card::CurrencyCode::parse("USD").unwrap(),
        use_proxy: false,
        expression: "num(\"/balance\")".to_string(),
    }
}

fn current_version_draft(provider: &ProviderCatalogAggregate) -> ProviderVersionDraft {
    ProviderVersionDraft {
        name: provider.current.name.clone(),
        is_enabled: provider.current.is_enabled,
        credential_selection_mode: provider.current.credential_selection_mode.clone(),
        default_source_id: provider.current.default_source_id,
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
async fn bootstrap_provider_creates_provider_key_and_model_atomically() {
    let database =
        crate::TestDatabase::new_sqlite_default("provider-bootstrap-atomic.sqlite").await;
    let result =
        crate::provider::ProviderRepository::bootstrap(&database, &sample_input(Some("gpt-4o")))
            .await
            .expect("bootstrap should succeed");

    assert_eq!(result.provider.id, 101);
    assert_eq!(result.provider.provider_key, "openai-api-example-com");
    assert_eq!(result.provider.name, "OpenAI api.example.com");
    assert_eq!(result.provider.upstream_sources.len(), 1);
    assert_eq!(result.provider.upstream_sources[0].id, 103);
    assert!(result.provider.upstream_sources[0].is_enabled);
    assert!(result.provider.upstream_sources[0].is_default);
    assert_eq!(result.created_key.provider_id, result.provider.id);
    assert_eq!(result.created_key.key_prefix, "sk-t");
    assert_eq!(result.created_key.key_last4, "test");
    assert_eq!(result.created_model.provider_id, result.provider.id);
    assert_eq!(result.created_model.model_name, "gpt-4o-mini");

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
    assert_eq!(
        crate::model::ModelRepository::list_by_provider_id(&database, result.provider.id,)
            .await
            .unwrap()
            .len(),
        1,
    );
}

#[tokio::test]
async fn bootstrap_provider_rolls_back_on_model_validation_failure() {
    let database =
        crate::TestDatabase::new_sqlite_default("provider-bootstrap-rollback.sqlite").await;
    let result = crate::provider::ProviderRepository::bootstrap(&database, &sample_input(Some("")))
        .await
        .expect_err("bootstrap should fail");

    let message = match result {
        PersistenceError::DatabaseFatal(msg) => msg.unwrap_or_default(),
        other => format!("{other:?}"),
    };

    assert!(message.to_ascii_lowercase().contains("model"));

    let provider_after = crate::provider::ProviderRepository::get_by_id(&database, 101).await;
    assert!(
        matches!(provider_after, Err(PersistenceError::ParamInvalid(_))),
        "provider bootstrap rollback result: {provider_after:?}"
    );
    assert!(
        ProviderApiKeyRepository::list_summaries_by_provider_id(&database, 101)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        crate::model::ModelRepository::list_by_provider_id(&database, 101)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn provider_summary_list_returns_lightweight_rows() {
    let database = crate::TestDatabase::new_sqlite_default("provider-summary-list.sqlite").await;
    crate::provider::ProviderRepository::bootstrap(&database, &sample_input(Some("gpt-4o")))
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
    assert_eq!(row.source_count, 1);
    assert_eq!(row.enabled_source_count, 1);
    assert_eq!(row.default_source_id, Some(103));
    assert_eq!(
        row.default_source_profile_type,
        Some(UpstreamProfileType::Openai)
    );
}

#[test]
fn provider_detail_contract_uses_variant_fields() {
    let detail = ProviderDetail {
        provider: ProviderAggregate {
            provider: Provider {
                id: 1,
                revision: 0,
                provider_key: "openai".to_string(),
                name: "OpenAI".to_string(),
                balance_query_config: None,
                is_enabled: true,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            upstream_sources: vec![UpstreamSource {
                id: 2,
                provider_id: 1,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://api.example.com/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
                ..UpstreamSource::test_defaults(UpstreamProfileType::Openai)
            }],
        },
        api_keys: vec![],
        request_patch_variants: vec![],
    };

    let value = serde_json::to_value(detail).expect("provider detail should serialize");
    let object = value
        .as_object()
        .expect("detail should serialize as object");
    assert!(matches!(object.get("api_keys"), Some(Value::Array(_))));
    assert!(matches!(
        object.get("request_patch_variants"),
        Some(Value::Array(_))
    ));
    assert!(object.get("request_patches").is_none());
    assert!(object.get("custom_fields").is_none());
    assert_eq!(
        object["provider"]["upstream_sources"][0]["profile_type"],
        "OPENAI"
    );
    assert!(object["provider"].get("endpoint").is_none());
    assert!(object["provider"].get("provider_type").is_none());
    assert!(object["provider"].get("use_proxy").is_none());
}

#[tokio::test]
async fn provider_aggregate_update_and_delete_keep_source_state_atomic() {
    let database = crate::TestDatabase::new_sqlite_default("provider-aggregate-crud.sqlite").await;
    (async {
        crate::provider::ProviderRepository::create(
            &database,
            &NewProvider {
                id: 401,
                provider_key: "aggregate-provider".to_string(),
                name: "Aggregate Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &NewUpstreamSource {
                id: 402,
                provider_id: 401,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://old.example.com/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .expect("aggregate should create");
        let model = crate::model::ModelRepository::create(
            &database,
            401,
            "provider-owned-model",
            None,
            ModelKind::Chat,
            BillingMode::Free,
            true,
        )
        .await
        .expect("provider-owned Model should create");
        assert!(model.is_direct_access_enabled);

        let updated = crate::provider::ProviderRepository::update(
            &database,
            401,
            &UpdateProviderData {
                provider_key: Some("must-not-change".to_string()),
                name: Some("Updated Provider".to_string()),
                is_enabled: None,
                provider_api_key_mode: None,
            },
        )
        .await
        .expect("provider should update");
        assert_eq!(updated.name, "Updated Provider");
        assert_eq!(updated.provider_key, "aggregate-provider");

        let updated_source = crate::provider::UpstreamSourceRepository::update(
            &database,
            402,
            401,
            &UpdateUpstreamSourceData {
                base_url: Some("https://new.example.com/v1".to_string()),
                use_proxy: Some(true),
                is_enabled: None,
                is_default: None,
                updated_at: 2,
                ..UpdateUpstreamSourceData::test_defaults()
            },
        )
        .await
        .expect("source should update");
        assert_eq!(updated_source.profile_type, UpstreamProfileType::Openai);
        assert_eq!(updated_source.base_url, "https://new.example.com/v1");
        assert!(updated_source.use_proxy);

        assert_eq!(
            crate::provider::ProviderRepository::delete_with_dependents(&database, 401)
                .await
                .expect("delete")
                .updated,
            1
        );
        assert!(
            crate::provider::ProviderRepository::get_by_id(&database, 401)
                .await
                .is_err()
        );

        let deleted_at =
            crate::provider::UpstreamSourceRepository::deleted_at_for_test(&database, 402)
                .await
                .expect("source should remain soft deleted");
        assert!(deleted_at.is_some());
        let model_id = model.id;
        let model_deleted_at = database
            .runtime()
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        diesel_async::RunQueryDsl::first::<Option<i64>>(
                            model::table
                                .filter(model::dsl::id.eq(model_id))
                                .select(model::dsl::deleted_at),
                            &mut **conn,
                        )
                        .await
                        .map_err(PersistenceError::from)
                    })
                })
            })
            .await
            .expect("provider-owned Model should remain queryable as a row");
        assert!(model_deleted_at.is_some());
    })
    .await;
}

#[tokio::test]
async fn provider_aggregate_allows_zero_or_more_sources_and_preserves_family_identity() {
    let database =
        crate::TestDatabase::new_sqlite_default("provider-source-cardinality.sqlite").await;
    (async {
        let provider = crate::provider::ProviderRepository::create_optional(
            &database,
            &NewProvider {
                id: 411,
                provider_key: "source-free-provider".to_string(),
                name: "Source Free Provider".to_string(),
                is_enabled: true,
                created_at: 1,
                updated_at: 1,
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            None,
        )
        .await
        .expect("provider without a source should be valid");
        assert!(provider.upstream_sources.is_empty());

        let source = crate::provider::UpstreamSourceRepository::create(
            &database,
            &NewUpstreamSource {
                id: 412,
                provider_id: 411,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://first.example.com/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .expect("first source should create");
        assert!(source.is_default);

        let second = crate::provider::UpstreamSourceRepository::create(
            &database,
            &NewUpstreamSource {
                id: 413,
                provider_id: 411,
                profile_type: UpstreamProfileType::Gemini,
                base_url: "https://second.example.com/v1".to_string(),
                use_proxy: true,
                is_enabled: true,
                is_default: false,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Gemini)
            },
        )
        .await
        .expect("different source family should coexist");
        assert!(!second.is_default);

        let loaded = crate::provider::ProviderRepository::get_by_id(&database, 411)
            .await
            .expect("provider should load");
        assert_eq!(
            loaded
                .upstream_sources
                .iter()
                .map(|source| source.id)
                .collect::<Vec<_>>(),
            vec![412, 413]
        );
    })
    .await;
}

#[tokio::test]
async fn provider_key_repository_enforces_safe_projection_membership_and_hmac_lifecycle() {
    let database = crate::TestDatabase::new_sqlite_default("provider-key-repository.sqlite").await;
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
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &NewUpstreamSource {
                id: 503,
                provider_id: 501,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://api.example.com/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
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
                provider_api_key_mode: ProviderApiKeyMode::Queue,
            },
            &NewUpstreamSource {
                id: 504,
                provider_id: 502,
                profile_type: UpstreamProfileType::Openai,
                base_url: "https://other.example.com/v1".to_string(),
                use_proxy: false,
                is_enabled: true,
                is_default: true,
                created_at: 1,
                updated_at: 1,
                ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
            },
        )
        .await
        .expect("other provider should seed");

        let new_key = |id| NewProviderApiKey {
            id,
            provider_id: 501,
            description: Some("primary".to_string()),
            key_prefix: "sk-r".to_string(),
            key_last4: "cret".to_string(),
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
                description: Some("disabled".to_string()),
                is_enabled: false,
            },
        )
        .await
        .expect("metadata update should succeed");
        assert!(
            ProviderApiKeyRepository::insert(&database, &new_key(602))
                .await
                .is_err()
        );

        let stored = ProviderApiKeyRepository::get_stored_by_id(&database, 501, 601)
            .await
            .expect("stored provider key should load");
        let debug = format!("{stored:?}");
        assert!(debug.contains("<redacted>"));
        assert!(!debug.contains("sk-repository-secret"));
        assert!(!debug.contains(stored.secret_hmac.as_deref().unwrap_or_default()));

        ProviderApiKeyRepository::soft_delete(&database, 501, 601)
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

#[tokio::test]
async fn balance_config_uses_root_cas_without_creating_provider_history() {
    let database =
        crate::TestDatabase::new_sqlite_default("provider-balance-root-cas.sqlite").await;
    ProviderRepository::bootstrap(&database, &sample_input(Some("gpt-4o")))
        .await
        .unwrap();
    let initial = ProviderVersionedRepository::get(&database, 101)
        .await
        .unwrap();
    assert_eq!(initial.root.balance_query_config, None);
    assert_eq!(provider_version_count(&database, 101).await, 1);
    let initial_version_id = initial.root.current_version_id;
    let now = initial.root.updated_at + 1;
    let config = balance_config();

    assert_eq!(
        ProviderVersionedRepository::update_provider(
            &database,
            101,
            0,
            201,
            now,
            current_version_draft(&initial),
            Some(config.clone()),
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Updated {
            root_id: 101,
            revision: 1,
        }
    );
    let configured = ProviderVersionedRepository::get(&database, 101)
        .await
        .unwrap();
    assert_eq!(configured.root.current_version_id, initial_version_id);
    assert_eq!(configured.root.revision, 1);
    assert_eq!(configured.root.balance_query_config, Some(config.clone()));
    assert_eq!(provider_version_count(&database, 101).await, 1);

    assert_eq!(
        ProviderVersionedRepository::update_provider(
            &database,
            101,
            1,
            202,
            now + 1,
            current_version_draft(&configured),
            Some(config.clone()),
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Noop
    );
    assert!(matches!(
        ProviderVersionedRepository::update_provider(
            &database,
            101,
            0,
            203,
            now + 1,
            current_version_draft(&configured),
            None,
        )
        .await,
        Err(ProviderVersionedRepositoryError::Contract(
            cyder_domain::provider::ProviderContractError::RevisionConflict
        ))
    ));

    assert_eq!(
        ProviderVersionedRepository::update_provider(
            &database,
            101,
            1,
            204,
            now + 2,
            current_version_draft(&configured),
            None,
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Updated {
            root_id: 101,
            revision: 2,
        }
    );
    let cleared = ProviderVersionedRepository::get(&database, 101)
        .await
        .unwrap();
    assert_eq!(cleared.root.balance_query_config, None);
    assert_eq!(cleared.root.current_version_id, initial_version_id);
    assert_eq!(provider_version_count(&database, 101).await, 1);
    ProviderVersionedRepository::update_provider(
        &database,
        101,
        2,
        205,
        now + 3,
        current_version_draft(&cleared),
        Some(config),
    )
    .await
    .unwrap();
    let restored = ProviderVersionedRepository::get(&database, 101)
        .await
        .unwrap();

    let mut renamed = current_version_draft(&restored);
    renamed.name = "Renamed Provider".to_string();
    assert_eq!(
        ProviderVersionedRepository::update_provider(
            &database,
            101,
            3,
            206,
            now + 4,
            renamed,
            None,
        )
        .await
        .unwrap(),
        VersionedWriteOutcome::Appended {
            root_id: 101,
            version_id: 206,
            revision: 4,
        }
    );
    let combined = ProviderVersionedRepository::get(&database, 101)
        .await
        .unwrap();
    assert_eq!(combined.current.name, "Renamed Provider");
    assert_eq!(combined.root.balance_query_config, None);
    assert_eq!(combined.root.revision, 4);
    assert_eq!(provider_version_count(&database, 101).await, 2);
}

#[tokio::test]
async fn source_default_changes_preserve_current_root_balance_config() {
    let database = crate::TestDatabase::new_sqlite_default("provider-balance-source.sqlite").await;
    ProviderRepository::bootstrap(&database, &sample_input(Some("gpt-4o")))
        .await
        .unwrap();
    let initial = ProviderVersionedRepository::get(&database, 101)
        .await
        .unwrap();
    let now = initial.root.updated_at + 1;
    ProviderVersionedRepository::update_provider(
        &database,
        101,
        initial.root.revision,
        211,
        now,
        current_version_draft(&initial),
        Some(balance_config()),
    )
    .await
    .unwrap();

    UpstreamSourceRepository::create(
        &database,
        &NewUpstreamSource {
            id: 212,
            provider_id: 101,
            profile_type: UpstreamProfileType::Gemini,
            base_url: "https://gemini.example.test/v1".to_string(),
            use_proxy: false,
            is_enabled: true,
            is_default: true,
            created_at: now + 1,
            updated_at: now + 1,
            ..NewUpstreamSource::test_defaults(UpstreamProfileType::Gemini)
        },
    )
    .await
    .unwrap();
    let updated = ProviderVersionedRepository::get(&database, 101)
        .await
        .unwrap();
    assert_eq!(updated.root.balance_query_config, Some(balance_config()));
    assert_eq!(updated.current.default_source_id, Some(212));
}

#[tokio::test]
async fn balance_target_snapshot_filters_lifecycle_and_revalidates_credentials() {
    let database = crate::TestDatabase::new_sqlite_default("provider-balance-targets.sqlite").await;
    ProviderRepository::bootstrap(&database, &sample_input(Some("gpt-4o")))
        .await
        .unwrap();
    let initial = ProviderVersionedRepository::get(&database, 101)
        .await
        .unwrap();
    let now = initial.root.updated_at + 1;
    ProviderVersionedRepository::update_provider(
        &database,
        101,
        0,
        221,
        now,
        current_version_draft(&initial),
        Some(balance_config()),
    )
    .await
    .unwrap();

    let targets = ProviderBalanceQueryRepository::list_targets(&database)
        .await
        .unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].provider_id, 101);
    assert_eq!(targets[0].provider_revision, 1);
    assert_eq!(targets[0].credentials.len(), 1);
    assert_eq!(targets[0].credentials[0].credential_id, 102);
    assert!(
        ProviderBalanceQueryRepository::load_available_credential(&database, 101, 102)
            .await
            .unwrap()
            .is_some()
    );

    ProviderApiKeyRepository::update_metadata(
        &database,
        101,
        102,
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
    assert!(
        ProviderBalanceQueryRepository::load_available_credential(&database, 101, 102)
            .await
            .unwrap()
            .is_none()
    );

    ProviderApiKeyRepository::update_metadata(
        &database,
        101,
        102,
        &UpdateProviderApiKeyMetadata {
            description: Some("enabled".to_string()),
            is_enabled: true,
        },
    )
    .await
    .unwrap();
    let configured = ProviderVersionedRepository::get(&database, 101)
        .await
        .unwrap();
    let mut disabled_provider = current_version_draft(&configured);
    disabled_provider.is_enabled = false;
    ProviderVersionedRepository::update_provider(
        &database,
        101,
        configured.root.revision,
        222,
        configured.root.updated_at + 1,
        disabled_provider,
        configured.root.balance_query_config,
    )
    .await
    .unwrap();
    assert!(
        ProviderBalanceQueryRepository::list_targets(&database)
            .await
            .unwrap()
            .is_empty()
    );

    let disabled = ProviderVersionedRepository::get(&database, 101)
        .await
        .unwrap();
    let mut enabled_provider = current_version_draft(&disabled);
    enabled_provider.is_enabled = true;
    ProviderVersionedRepository::update_provider(
        &database,
        101,
        disabled.root.revision,
        223,
        disabled.root.updated_at + 1,
        enabled_provider,
        disabled.root.balance_query_config,
    )
    .await
    .unwrap();
    assert_eq!(
        ProviderBalanceQueryRepository::list_targets(&database)
            .await
            .unwrap()
            .len(),
        1
    );
    ProviderApiKeyRepository::soft_delete(&database, 101, 102)
        .await
        .unwrap();
    assert!(
        ProviderBalanceQueryRepository::list_targets(&database)
            .await
            .unwrap()
            .is_empty()
    );
    ProviderApiKeyRepository::insert(
        &database,
        &NewProviderApiKey {
            id: 224,
            provider_id: 101,
            description: Some("replacement".to_string()),
            key_prefix: "sk-r".to_string(),
            key_last4: "lace".to_string(),
            encrypted_secret: stored_secret_fixture(9),
            secret_hmac: "d".repeat(64),
            is_enabled: true,
            created_at: 1,
            updated_at: 1,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        ProviderBalanceQueryRepository::list_targets(&database)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(ProviderRepository::delete(&database, 101).await.unwrap(), 1);
    assert!(
        ProviderBalanceQueryRepository::list_targets(&database)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn corrupted_persisted_balance_config_is_an_explicit_read_error() {
    let database = crate::TestDatabase::new_sqlite_default("provider-balance-corrupt.sqlite").await;
    ProviderRepository::bootstrap(&database, &sample_input(Some("gpt-4o")))
        .await
        .unwrap();
    database
        .runtime()
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    diesel_async::RunQueryDsl::execute(
                        diesel::update(provider::table.filter(provider::dsl::id.eq(101)))
                            .set(provider::dsl::balance_query_config_json.eq(Some("{}"))),
                        &mut **conn,
                    )
                    .await
                    .map(|_| ())
                    .map_err(PersistenceError::from)
                })
            })
        })
        .await
        .unwrap();

    let error = ProviderRepository::get_by_id(&database, 101)
        .await
        .expect_err("corrupted config must not be treated as unconfigured");
    match error {
        PersistenceError::DatabaseFatal(Some(message)) => assert!(
            message
                .to_ascii_lowercase()
                .contains("balance query config is invalid")
        ),
        other => panic!("unexpected error: {other:?}"),
    }
    assert!(
        ProviderBalanceQueryRepository::list_targets(&database)
            .await
            .is_err()
    );
}
