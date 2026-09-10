use std::{collections::BTreeSet, sync::Arc, time::Duration};

use chrono::Utc;
use cyder_database::{
    StoredProviderSecretEnvelopeState, StoredSecretEnvelopeState, TestDatabase,
    api_key::ApiKeyRepository,
    portable_config::{PortableConfigSnapshot, SnapshotExportCounts},
    provider::{NewProvider, NewUpstreamSource, ProviderRepository},
};
use cyder_domain::{
    enums::{Action, ProviderApiKeyMode, UpstreamProfileType},
    portable_config::{ActivationState, ApplyOutcome, PreviewResponse, SafeLastImport, V2Manifest},
};

use crate::service::{
    app_state::{AppState, create_test_app_state_with_secret_encryption_key},
    secret_encryption::{EncryptedSecret, SecretDomain},
};

use super::{PortableConfigApplyExpected, PortableConfigApplyServiceError, PortableConfigCrypto};

const PASSPHRASE: &str = "correct horse battery staple";
const SOURCE_ENCRYPTION_KEY: &str =
    "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
const TARGET_ENCRYPTION_KEY: &str =
    "101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f";

#[derive(Clone, Copy)]
enum FixtureKind {
    V1,
    V2,
}

struct RecoveryResult {
    state: Arc<AppState>,
    preview: PreviewResponse,
    receipt: SafeLastImport,
    snapshot: PortableConfigSnapshot,
}

fn decode_hex_fixture(encoded: &str) -> Vec<u8> {
    let encoded = encoded.trim();
    assert_eq!(encoded.len() % 2, 0);
    encoded
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16)
                .expect("Portable fixture must contain lowercase hex")
        })
        .collect()
}

fn fixed_v1_package() -> Vec<u8> {
    decode_hex_fixture(include_str!("fixtures/r9_4_v1_package.hex"))
}

fn fixed_v2_package() -> Vec<u8> {
    decode_hex_fixture(include_str!("fixtures/r9_9_v2_package.hex"))
}

fn expected_from_preview(preview: &PreviewResponse) -> PortableConfigApplyExpected {
    PortableConfigApplyExpected {
        preview_contract_version: preview.preview_contract_version,
        manifest_id: preview.manifest_id.clone(),
        package_digest: preview.package_digest.clone(),
        plan_fingerprint: preview.plan_fingerprint.clone(),
    }
}

async fn wait_until_after(timestamp: i64) {
    tokio::time::timeout(Duration::from_secs(1), async {
        while Utc::now().timestamp_millis() <= timestamp {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("test process clock must advance before restart");
}

async fn recover_and_restart(
    database: TestDatabase,
    encryption_key: &str,
    package: &[u8],
) -> RecoveryResult {
    let initial =
        create_test_app_state_with_secret_encryption_key(database.clone(), encryption_key).await;
    let preview = initial
        .admin()
        .portable_config_preview
        .preview(PASSPHRASE, package)
        .await
        .expect("fixed Portable package should preview on a clean target");
    let expected = expected_from_preview(&preview);
    let applied = initial
        .admin()
        .portable_config_apply
        .apply(
            initial.portable_config_runtime(),
            PASSPHRASE,
            package,
            &expected,
        )
        .await
        .expect("fixed Portable package should apply on a clean target");
    assert_eq!(applied.outcome, ApplyOutcome::AppliedRestartRequired);
    assert_eq!(
        initial
            .admin()
            .portable_config_apply
            .status(initial.portable_config_runtime())
            .await
            .expect("post-Apply status should load")
            .activation_state,
        ActivationState::RestartRequired
    );

    wait_until_after(applied.last_import.applied_at).await;
    drop(initial);
    let restarted =
        create_test_app_state_with_secret_encryption_key(database, encryption_key).await;
    let restarted_status = restarted
        .admin()
        .portable_config_apply
        .status(restarted.portable_config_runtime())
        .await
        .expect("fresh AppState should read the committed receipt");
    assert_eq!(restarted_status.activation_state, ActivationState::Active);
    assert_eq!(
        restarted_status.last_import.as_ref(),
        Some(&applied.last_import)
    );

    let replay = restarted
        .admin()
        .portable_config_apply
        .apply(
            restarted.portable_config_runtime(),
            PASSPHRASE,
            package,
            &expected,
        )
        .await
        .expect("an exact package retry should return its committed receipt");
    assert_eq!(replay.outcome, ApplyOutcome::AlreadyApplied);
    assert_eq!(replay.last_import, applied.last_import);

    let snapshot =
        PortableConfigSnapshot::load(restarted.database().as_ref(), Utc::now().timestamp_millis())
            .await
            .expect("restarted process should load the imported terminal graph");
    RecoveryResult {
        state: restarted,
        preview,
        receipt: applied.last_import,
        snapshot,
    }
}

async fn assert_common_recovery(result: &RecoveryResult, kind: FixtureKind) {
    let snapshot = &result.snapshot;
    let counts = snapshot.counts();
    assert_eq!(counts.providers, 1);
    assert_eq!(counts.sources, 1);
    assert_eq!(counts.provider_credentials, 1);
    assert_eq!(counts.physical_models, 1);
    assert_eq!(counts.source_bindings, 1);
    assert_eq!(counts.logical_models, 1);
    assert_eq!(counts.patch_variants, 1);
    assert_eq!(counts.patch_rules, 1);
    assert_eq!(counts.api_keys, 1);

    let provider = &snapshot.providers[0];
    let source = &snapshot.sources[0];
    let credential = &snapshot.provider_credentials[0];
    let model = &snapshot.physical_models[0];
    let binding = &snapshot.source_bindings[0];
    let logical = &snapshot.logical_models[0];
    let patch = &snapshot.patch_variants[0];
    assert_eq!(provider.default_source_id, Some(source.id));
    assert_eq!(source.provider_id, provider.id);
    assert_eq!(credential.provider_id, provider.id);
    assert_eq!(model.provider_id, provider.id);
    assert_eq!(binding.model_id, model.id);
    assert_eq!(binding.model_version_id, model.current_version_id);
    assert_eq!(binding.source_id, source.id);
    assert!(binding.is_default);
    assert_eq!(logical.target_model_id, model.id);
    assert_eq!(patch.source_id, source.id);
    assert_eq!(patch.model_id, Some(model.id));

    let stored_provider_secret = match &credential.secret {
        StoredProviderSecretEnvelopeState::Complete(secret) => secret,
        other => panic!("provider credential must have a complete secret, got {other:?}"),
    };
    let encrypted = EncryptedSecret::from_stored_envelope(stored_provider_secret.secret().clone())
        .expect("provider credential envelope should decode");
    let plaintext = result
        .state
        .secret_encryption()
        .decrypt_current(SecretDomain::ProviderApiKey(credential.id), &encrypted)
        .expect("provider credential must decrypt with its fresh target identity");
    let expected_plaintext = match kind {
        FixtureKind::V1 => "provider-secret",
        FixtureKind::V2 => "fixture-provider-secret",
    };
    assert_eq!(plaintext.expose(), expected_plaintext);
    assert!(
        result
            .state
            .secret_encryption()
            .decrypt_current(
                SecretDomain::ProviderApiKey(credential.id.saturating_add(1)),
                &encrypted,
            )
            .is_err(),
        "provider Secret AAD must bind the fresh credential id"
    );
    assert_eq!(
        result
            .state
            .secret_encryption()
            .provider_secret_fingerprint(provider.id, &plaintext)
            .expect("provider HMAC should compute")
            .as_str(),
        stored_provider_secret.hmac()
    );

    let provider_from_catalog = result
        .state
        .catalog()
        .get_provider_by_key("fixture")
        .await
        .expect("Provider catalog lookup should succeed")
        .expect("Provider must activate after restart");
    assert_eq!(provider_from_catalog.id, provider.id);
    assert_eq!(provider_from_catalog.upstream_sources.len(), 1);
    assert_eq!(provider_from_catalog.upstream_sources[0].id, source.id);
    assert_eq!(
        result
            .state
            .catalog()
            .get_provider_api_keys(provider.id)
            .await
            .expect("Provider credential catalog should load")
            .len(),
        1
    );

    let (model_name, logical_name) = match kind {
        FixtureKind::V1 => ("gpt-fixture", "fixture-model"),
        FixtureKind::V2 => ("fixture-physical", "fixture-logical"),
    };
    let model_from_catalog = result
        .state
        .catalog()
        .get_model_by_name("fixture", model_name)
        .await
        .expect("Model catalog lookup should succeed")
        .expect("Physical Model must activate after restart");
    assert_eq!(model_from_catalog.id, model.id);
    assert_eq!(model_from_catalog.source_bindings.len(), 1);
    assert_eq!(model_from_catalog.source_bindings[0].source_id, source.id);
    let logical_from_catalog = result
        .state
        .catalog()
        .get_logical_model_by_name(logical_name)
        .await
        .expect("Logical Model catalog lookup should succeed")
        .expect("Logical Model must activate after restart");
    assert_eq!(logical_from_catalog.target_model_id, model.id);

    let summaries = ApiKeyRepository::list_summary(result.state.database().as_ref())
        .await
        .expect("imported API Key summary should load");
    assert_eq!(summaries.len(), 1);
    let key = &summaries[0];
    let key_detail = ApiKeyRepository::get_detail(result.state.database().as_ref(), key.id)
        .await
        .expect("imported API Key detail should load");
    assert!(key.is_enabled);
    assert_eq!(key.default_action, Action::Allow);
    assert!(key_detail.acl_rules.is_empty());
    assert_eq!(key.rate_limit_rpm, None);
    assert_eq!(key.max_concurrent_requests, None);
    assert_eq!(key.quota_daily_requests, None);
    assert_eq!(key.quota_daily_tokens, None);
    assert_eq!(key.quota_monthly_tokens, None);
    assert_eq!(key.credit_account.available_amount_micros, 0);
    assert_eq!(key.credit_account.consumed_amount_micros, 0);
    assert_eq!(key.credit_account.unknown_exposure_count, 0);
    assert_eq!(key.credit_account.in_flight_count, 0);

    match kind {
        FixtureKind::V1 => {
            assert!(
                result
                    .state
                    .catalog()
                    .get_api_key("cyder-plain-fixture")
                    .await
                    .expect("plaintext API Key lookup should succeed")
                    .is_some(),
                "the original plaintext API Key must authenticate after restart"
            );
            assert!(matches!(
                snapshot.downstream_api_keys[0].secret,
                StoredSecretEnvelopeState::Complete(_)
            ));
        }
        FixtureKind::V2 => {
            let verifier = "a".repeat(64);
            assert!(
                result
                    .state
                    .catalog()
                    .get_api_key_by_hash(&verifier)
                    .await
                    .expect("verifier-only API Key lookup should succeed")
                    .is_some(),
                "the original verifier must authenticate after restart"
            );
            assert!(matches!(
                snapshot.downstream_api_keys[0].secret,
                StoredSecretEnvelopeState::Absent
            ));
            assert!(!key.can_reveal);
        }
    }
}

fn ids(snapshot: &PortableConfigSnapshot) -> BTreeSet<i64> {
    snapshot
        .providers
        .iter()
        .map(|row| row.id)
        .chain(snapshot.sources.iter().map(|row| row.id))
        .chain(snapshot.provider_credentials.iter().map(|row| row.id))
        .chain(snapshot.physical_models.iter().map(|row| row.id))
        .chain(snapshot.logical_models.iter().map(|row| row.id))
        .chain(snapshot.patch_variants.iter().map(|row| row.id))
        .chain(snapshot.rate_cards.iter().map(|row| row.id))
        .chain(snapshot.rate_versions.iter().map(|row| row.id))
        .chain(snapshot.pricing_adjustments.iter().map(|row| row.id))
        .chain(snapshot.downstream_api_keys.iter().map(|row| row.id))
        .collect()
}

fn assert_fresh_ids(source: &PortableConfigSnapshot, target: &PortableConfigSnapshot) {
    assert!(
        ids(source).is_disjoint(&ids(target)),
        "V2 re-import must allocate fresh target identities"
    );
}

fn assert_v1_dispositions(result: &RecoveryResult) {
    assert_eq!(result.receipt.resource_schema_version, 1);
    assert_eq!(result.snapshot.counts().rate_cards, 0);
    assert_eq!(result.snapshot.counts().model_rate_card_bindings, 0);
    assert_eq!(result.snapshot.counts().pricing_adjustments, 0);
    let cost = result
        .preview
        .dispositions
        .iter()
        .find(|item| item.field_category == "v1.cost_configuration")
        .expect("V1 Preview must report the retired cost disposition");
    assert!(cost.message.contains("1 rate cards"));
    assert!(cost.message.contains("1 model bindings"));
    assert!(cost.message.contains("1 promotions"));
    assert_eq!(result.receipt.inserted.skipped_expired, 1);
}

async fn assert_v2_pricing(result: &RecoveryResult) {
    assert_eq!(result.receipt.resource_schema_version, 2);
    let SnapshotExportCounts {
        rate_cards,
        rate_versions,
        model_rate_card_bindings,
        pricing_adjustments,
        ..
    } = result.snapshot.counts();
    assert_eq!(rate_cards, 1);
    assert_eq!(rate_versions, 2);
    assert_eq!(model_rate_card_bindings, 1);
    assert_eq!(pricing_adjustments, 1);
    let card = &result.snapshot.rate_cards[0];
    let model = &result.snapshot.physical_models[0];
    assert_eq!(model.current_rate_card_id, Some(card.id));
    let current = result
        .state
        .catalog()
        .resolve_published_rate_card_version(card.id, 1_750_000_000_000)
        .await
        .expect("the imported current Rate Version should resolve");
    let future = result
        .state
        .catalog()
        .resolve_published_rate_card_version(card.id, 1_810_000_000_000)
        .await
        .expect("the imported scheduled Rate Version should resolve");
    assert_ne!(current.version_id, future.version_id);
    let adjustment = result
        .state
        .catalog()
        .resolve_effective_pricing_adjustment(model.id, 1_750_000_000_000)
        .await
        .expect("Pricing Adjustment lookup should succeed")
        .winner
        .expect("the imported active Pricing Adjustment should resolve");
    assert_eq!(adjustment.factor_ppm(), 900_000);
}

async fn export_and_recover(source: &RecoveryResult, target: TestDatabase) -> RecoveryResult {
    let exported = source
        .state
        .admin()
        .portable_config
        .export(PASSPHRASE)
        .await
        .expect("the restarted source should export a V2 package");
    assert_eq!(exported.counts, source.snapshot.counts());
    recover_and_restart(target, TARGET_ENCRYPTION_KEY, &exported.into_package()).await
}

#[tokio::test]
async fn r99_portable_recovery_sqlite_v1_v2_export_restart_and_authentication() {
    let v1 = recover_and_restart(
        TestDatabase::new_sqlite_default("r99-portable-recovery-v1.sqlite").await,
        TARGET_ENCRYPTION_KEY,
        &fixed_v1_package(),
    )
    .await;
    assert_common_recovery(&v1, FixtureKind::V1).await;
    assert_v1_dispositions(&v1);

    let v2 = recover_and_restart(
        TestDatabase::new_sqlite_default("r99-portable-recovery-v2.sqlite").await,
        SOURCE_ENCRYPTION_KEY,
        &fixed_v2_package(),
    )
    .await;
    assert_common_recovery(&v2, FixtureKind::V2).await;
    assert_v2_pricing(&v2).await;

    let replayed = export_and_recover(
        &v2,
        TestDatabase::new_sqlite_default("r99-portable-recovery-v2-reexport.sqlite").await,
    )
    .await;
    assert_common_recovery(&replayed, FixtureKind::V2).await;
    assert_v2_pricing(&replayed).await;
    assert_fresh_ids(&v2.snapshot, &replayed.snapshot);
}

#[tokio::test]
async fn r99_portable_recovery_archived_binding_natural_expiry_and_target_change() {
    let now = Utc::now().timestamp_millis();
    let mut manifest: V2Manifest = serde_json::from_str(include_str!(
        "../../../../../crates/domain/src/portable_config/v2/fixtures/r9_9_v2_manifest.json"
    ))
    .expect("V2 fixture manifest should parse");
    manifest.manifest_id = "123e4567-e89b-42d3-a456-426614174030".to_string();
    manifest.modules.cost_configuration.rate_cards[0].archived = true;
    let adjustment = &mut manifest.modules.cost_configuration.pricing_adjustments[0];
    adjustment.starts_at = now.saturating_sub(2_000);
    adjustment.ends_at = now.saturating_sub(1_000);
    adjustment.stopped_at = None;
    manifest.modules.downstream_api_key.api_keys[0].expires_at = None;
    let package = PortableConfigCrypto::new()
        .encrypt(PASSPHRASE, manifest)
        .await
        .expect("archived/ended V2 package should encrypt");
    let archived = recover_and_restart(
        TestDatabase::new_sqlite_default("r99-portable-recovery-archived.sqlite").await,
        TARGET_ENCRYPTION_KEY,
        &package,
    )
    .await;
    assert_common_recovery(&archived, FixtureKind::V2).await;
    assert!(archived.snapshot.rate_cards[0].archived_at.is_some());
    assert_eq!(
        archived.snapshot.physical_models[0].current_rate_card_id,
        Some(archived.snapshot.rate_cards[0].id)
    );
    assert!(
        archived.snapshot.pricing_adjustments.is_empty(),
        "a naturally ended Adjustment must be omitted without moving its interval"
    );

    let target =
        TestDatabase::new_sqlite_default("r99-portable-recovery-target-change.sqlite").await;
    let state =
        create_test_app_state_with_secret_encryption_key(target.clone(), TARGET_ENCRYPTION_KEY)
            .await;
    let fixed = fixed_v2_package();
    let preview = state
        .admin()
        .portable_config_preview
        .preview(PASSPHRASE, &fixed)
        .await
        .expect("clean target should preview");
    let source = NewUpstreamSource {
        id: 9_930_002,
        provider_id: 9_930_001,
        is_default: true,
        ..NewUpstreamSource::test_defaults(UpstreamProfileType::Openai)
    };
    ProviderRepository::create(
        target.runtime().as_ref(),
        &NewProvider {
            id: 9_930_001,
            provider_key: "r99-target-change".to_string(),
            name: "R99 target change".to_string(),
            is_enabled: true,
            created_at: now,
            updated_at: now,
            provider_api_key_mode: ProviderApiKeyMode::Queue,
        },
        &source,
    )
    .await
    .expect("target mutation should commit after Preview");
    let error = state
        .admin()
        .portable_config_apply
        .apply(
            state.portable_config_runtime(),
            PASSPHRASE,
            &fixed,
            &expected_from_preview(&preview),
        )
        .await
        .expect_err("Apply must reject a target changed after Preview");
    assert!(matches!(
        error,
        PortableConfigApplyServiceError::TargetChanged
    ));
}

#[tokio::test]
#[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn r99_portable_recovery_postgres17_v1_v2_export_restart_and_authentication() {
    let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
        .expect("CYDER_TEST_POSTGRES_URL must target the dedicated PG17 database");

    TestDatabase::reset_dedicated_postgres17_schema(&database_url, "cyder_schema_test", "postgres");
    let v1 = recover_and_restart(
        TestDatabase::new_postgres(&database_url).await,
        TARGET_ENCRYPTION_KEY,
        &fixed_v1_package(),
    )
    .await;
    assert_common_recovery(&v1, FixtureKind::V1).await;
    assert_v1_dispositions(&v1);
    drop(v1);

    TestDatabase::reset_dedicated_postgres17_schema(&database_url, "cyder_schema_test", "postgres");
    let v2 = recover_and_restart(
        TestDatabase::new_postgres(&database_url).await,
        SOURCE_ENCRYPTION_KEY,
        &fixed_v2_package(),
    )
    .await;
    assert_common_recovery(&v2, FixtureKind::V2).await;
    assert_v2_pricing(&v2).await;
    let exported = v2
        .state
        .admin()
        .portable_config
        .export(PASSPHRASE)
        .await
        .expect("PostgreSQL restored graph should export as V2")
        .into_package();
    let source_ids = ids(&v2.snapshot);
    drop(v2);

    TestDatabase::reset_dedicated_postgres17_schema(&database_url, "cyder_schema_test", "postgres");
    let replayed = recover_and_restart(
        TestDatabase::new_postgres(&database_url).await,
        TARGET_ENCRYPTION_KEY,
        &exported,
    )
    .await;
    assert_common_recovery(&replayed, FixtureKind::V2).await;
    assert_v2_pricing(&replayed).await;
    assert!(source_ids.is_disjoint(&ids(&replayed.snapshot)));
}
