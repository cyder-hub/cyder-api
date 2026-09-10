use super::*;
use crate::StoredSecretEnvelope;
use crate::provider::UpdateUpstreamSourceData;
use cyder_domain::enums::{BillingMode, ModelKind, UpstreamProfileType};
use cyder_domain::provider::UpstreamSource;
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
