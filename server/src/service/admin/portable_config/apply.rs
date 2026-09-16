//! Stateless Portable Config Apply orchestration.
//!
//! This service owns the boundary between the HTTP replay and the database
//! Apply repository.  It replays the package, recomputes the expected plan,
//! builds a target-identity graph, and marks the process-local restart latch
//! only after the repository reports a committed receipt.

use std::sync::Arc;

use chrono::Utc;
use cyder_database::portable_config::{
    ConfigurationEligibilitySnapshot, PortableConfigApplyError, PortableConfigApplyOutcome,
    PortableConfigApplyResult, PortableConfigImportReceipt, PortableConfigReceiptLookup,
    PortableConfigRepository,
};
use cyder_domain::id::IdGenerator;
use cyder_domain::portable_config::{
    ActivationState, ApplyOutcome, PortableConfigStatus, SafeLastImport,
};
use subtle::ConstantTimeEq;
use thiserror::Error;

use crate::service::portable_config_runtime::PortableConfigRuntimeState;
use crate::service::secret_encryption::SecretEncryptionService;

use super::apply_plan::{PortableConfigApplyPlanError, build_apply_graph};
use super::preview::{PREVIEW_CONTRACT_VERSION, plan_fingerprint};
use super::{
    PortableConfigCrypto, PortableConfigDeepParseError, PortableConfigPlan, PortableConfigPlanner,
    PortableConfigPreviewError, inspect_outer,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigApplyExpected {
    pub preview_contract_version: u16,
    pub manifest_id: String,
    pub package_digest: String,
    pub plan_fingerprint: String,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct PortableConfigApplyResponse {
    pub outcome: ApplyOutcome,
    pub last_import: SafeLastImport,
}

#[derive(Debug, Error)]
pub enum PortableConfigApplyServiceError {
    #[error("portable config apply request is invalid")]
    InvalidRequest,
    #[error("portable config preview no longer matches the submitted package")]
    PreviewMismatch,
    #[error(transparent)]
    DeepParse(#[from] PortableConfigDeepParseError),
    #[error("portable config target changed since Preview")]
    TargetChanged,
    #[error("portable config Apply encountered a conflict")]
    ApplyConflict,
    #[error("portable config Apply operation is unavailable")]
    OperationUnavailable,
    #[error("portable config requires a process restart before this package can be applied")]
    RestartRequired,
}

#[derive(Clone)]
pub struct PortableConfigApplyService {
    database: Arc<cyder_database::runtime::DatabaseRuntime>,
    secret_encryption: Arc<SecretEncryptionService>,
    crypto: Arc<PortableConfigCrypto>,
    id_generator: Arc<IdGenerator>,
}

impl PortableConfigApplyService {
    pub(crate) fn new(
        database: Arc<cyder_database::runtime::DatabaseRuntime>,
        secret_encryption: Arc<SecretEncryptionService>,
        crypto: Arc<PortableConfigCrypto>,
        id_generator: Arc<IdGenerator>,
    ) -> Self {
        Self {
            database,
            secret_encryption,
            crypto,
            id_generator,
        }
    }

    pub(crate) async fn status(
        &self,
        runtime: &PortableConfigRuntimeState,
    ) -> Result<PortableConfigStatus, PortableConfigApplyServiceError> {
        let eligibility = PortableConfigRepository::configuration_eligibility(&self.database)
            .await
            .map_err(|_| PortableConfigApplyServiceError::OperationUnavailable)?;
        let receipt = PortableConfigRepository::last_receipt(&self.database)
            .await
            .map_err(|_| PortableConfigApplyServiceError::OperationUnavailable)?;
        let activation =
            runtime.activation_state(receipt.as_ref().map(|receipt| receipt.applied_at));
        Ok(PortableConfigRepository::status_projection(
            &eligibility,
            receipt.as_ref(),
            activation,
        ))
    }

    pub(crate) async fn apply(
        &self,
        runtime: &PortableConfigRuntimeState,
        passphrase: &str,
        package: &[u8],
        expected: &PortableConfigApplyExpected,
    ) -> Result<PortableConfigApplyResponse, PortableConfigApplyServiceError> {
        if expected.preview_contract_version != PREVIEW_CONTRACT_VERSION
            || !is_lower_hex_digest(&expected.package_digest)
            || !is_lower_hex_digest(&expected.plan_fingerprint)
        {
            return Err(PortableConfigApplyServiceError::PreviewMismatch);
        }

        // This is the only pre-KDF operation in the restart-required replay
        // path.  It lets a stale package fail closed without parsing or
        // decrypting the submitted resource.
        let outer = inspect_outer(package).map_err(|error| {
            PortableConfigApplyServiceError::DeepParse(PortableConfigDeepParseError::Crypto(
                super::CryptoError::from(error),
            ))
        })?;
        if runtime.restart_required() {
            let receipt = PortableConfigRepository::last_receipt(&self.database)
                .await
                .map_err(|_| PortableConfigApplyServiceError::OperationUnavailable)?;
            if receipt
                .as_ref()
                .is_none_or(|receipt| receipt.package_digest_hex() != outer.package_digest)
            {
                return Err(PortableConfigApplyServiceError::RestartRequired);
            }
        }

        let plan = PortableConfigPlanner::decrypt_and_plan(&self.crypto, passphrase, package)
            .await
            .map_err(PortableConfigApplyServiceError::DeepParse)?;
        self.apply_plan(runtime, plan, expected).await
    }

    async fn apply_plan(
        &self,
        runtime: &PortableConfigRuntimeState,
        plan: PortableConfigPlan,
        expected: &PortableConfigApplyExpected,
    ) -> Result<PortableConfigApplyResponse, PortableConfigApplyServiceError> {
        if expected.preview_contract_version != PREVIEW_CONTRACT_VERSION
            || !constant_time_text_eq(&plan.manifest().manifest_id, &expected.manifest_id)
            || !constant_time_text_eq(plan.package_digest(), &expected.package_digest)
        {
            return Err(PortableConfigApplyServiceError::PreviewMismatch);
        }

        match PortableConfigRepository::receipt_lookup(
            &self.database,
            plan.manifest().manifest_id.as_str(),
            plan.package_digest(),
        )
        .await
        .map_err(|_| PortableConfigApplyServiceError::OperationUnavailable)?
        {
            PortableConfigReceiptLookup::Exact(receipt) => {
                return self.idempotent_response(runtime, receipt);
            }
            PortableConfigReceiptLookup::ManifestConflict
            | PortableConfigReceiptLookup::DigestConflict => {
                return Err(PortableConfigApplyServiceError::ApplyConflict);
            }
            PortableConfigReceiptLookup::None => {}
        }

        let mutation_permit = runtime
            .close_manager_mutation_admission()
            .await
            .ok_or(PortableConfigApplyServiceError::RestartRequired)?;
        let eligibility = PortableConfigRepository::configuration_eligibility(&self.database)
            .await
            .map_err(|_| PortableConfigApplyServiceError::OperationUnavailable)?;
        let fingerprint = plan_fingerprint_for_apply(&plan, &eligibility)?;
        if !constant_time_text_eq(&fingerprint, &expected.plan_fingerprint) {
            return Err(PortableConfigApplyServiceError::PreviewMismatch);
        }

        let apply_now = runtime.apply_now(Utc::now().timestamp_millis());
        let graph = build_apply_graph(
            plan,
            &eligibility,
            &self.secret_encryption,
            &self.id_generator,
            apply_now,
        )
        .map_err(map_apply_plan_error)?;
        let commit_hook = runtime.commit_restart_isolation_hook(mutation_permit);
        let result = cyder_database::portable_config::apply_with_commit_hook(
            &self.database,
            graph,
            commit_hook,
        )
        .await
        .map_err(map_apply_error)?;
        self.response_from_result(runtime, result)
    }

    fn response_from_result(
        &self,
        runtime: &PortableConfigRuntimeState,
        result: PortableConfigApplyResult,
    ) -> Result<PortableConfigApplyResponse, PortableConfigApplyServiceError> {
        let outcome = match result.outcome {
            PortableConfigApplyOutcome::Applied => {
                // The database commit owner has already set this latch before
                // releasing Manager mutation isolation. Keep this idempotent
                // store as a defensive response-shaping invariant.
                runtime.mark_restart_required();
                ApplyOutcome::AppliedRestartRequired
            }
            PortableConfigApplyOutcome::AlreadyApplied => {
                if runtime.activation_state(Some(result.receipt.applied_at))
                    == ActivationState::RestartRequired
                {
                    runtime.mark_restart_required();
                    ApplyOutcome::AlreadyAppliedRestartRequired
                } else {
                    ApplyOutcome::AlreadyApplied
                }
            }
        };
        apply_response(outcome, result.receipt)
    }

    fn idempotent_response(
        &self,
        runtime: &PortableConfigRuntimeState,
        receipt: PortableConfigImportReceipt,
    ) -> Result<PortableConfigApplyResponse, PortableConfigApplyServiceError> {
        let outcome = if runtime.activation_state(Some(receipt.applied_at))
            == ActivationState::RestartRequired
        {
            runtime.mark_restart_required();
            ApplyOutcome::AlreadyAppliedRestartRequired
        } else {
            ApplyOutcome::AlreadyApplied
        };
        apply_response(outcome, receipt)
    }
}

fn apply_response(
    outcome: ApplyOutcome,
    receipt: PortableConfigImportReceipt,
) -> Result<PortableConfigApplyResponse, PortableConfigApplyServiceError> {
    let last_import = receipt
        .safe_last_import()
        .ok_or(PortableConfigApplyServiceError::OperationUnavailable)?;
    Ok(PortableConfigApplyResponse {
        outcome,
        last_import,
    })
}

fn plan_fingerprint_for_apply(
    plan: &PortableConfigPlan,
    eligibility: &ConfigurationEligibilitySnapshot,
) -> Result<String, PortableConfigApplyServiceError> {
    plan_fingerprint_for_apply_inner(plan, eligibility)
        .map_err(|_| PortableConfigApplyServiceError::OperationUnavailable)
}

fn plan_fingerprint_for_apply_inner(
    plan: &PortableConfigPlan,
    eligibility: &ConfigurationEligibilitySnapshot,
) -> Result<String, PortableConfigPreviewError> {
    // The stable key plan intentionally excludes the apply/preview clock.  It
    // is reconstructed by the shared Preview helper so Apply can only add a
    // time-based expired skip after all expected fields have matched.
    let (_, stable_key_plan) = super::preview::classify_keys(plan, eligibility);
    plan_fingerprint(plan, eligibility, stable_key_plan)
}

fn map_apply_plan_error(error: PortableConfigApplyPlanError) -> PortableConfigApplyServiceError {
    match error {
        PortableConfigApplyPlanError::TargetChanged => {
            PortableConfigApplyServiceError::TargetChanged
        }
        PortableConfigApplyPlanError::InvalidApplyTime
        | PortableConfigApplyPlanError::IdAllocation
        | PortableConfigApplyPlanError::SecretUnavailable
        | PortableConfigApplyPlanError::GraphInvalid
        | PortableConfigApplyPlanError::JsonInvalid => {
            PortableConfigApplyServiceError::OperationUnavailable
        }
    }
}

fn map_apply_error(error: PortableConfigApplyError) -> PortableConfigApplyServiceError {
    match error {
        PortableConfigApplyError::TargetChanged => PortableConfigApplyServiceError::TargetChanged,
        PortableConfigApplyError::ManifestConflict
        | PortableConfigApplyError::DigestConflict
        | PortableConfigApplyError::ConcurrentConflict => {
            PortableConfigApplyServiceError::ApplyConflict
        }
        PortableConfigApplyError::GraphInvalid
        | PortableConfigApplyError::InjectedFailure(_)
        | PortableConfigApplyError::Serialization
        | PortableConfigApplyError::Persistence(_) => {
            PortableConfigApplyServiceError::OperationUnavailable
        }
    }
}

fn is_lower_hex_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn constant_time_text_eq(left: &str, right: &str) -> bool {
    bool::from(left.as_bytes().ct_eq(right.as_bytes()))
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use cyder_database::{
        TestDatabase, api_key::ApiKeyRepository, portable_config::PortableConfigSnapshot,
    };
    use cyder_domain::{
        cost::rate_card::CurrencyCode,
        enums::Action,
        portable_config::ApplyOutcome,
        provider::balance::{ProviderBalanceAuthType, ProviderBalanceQueryConfig},
    };

    use crate::service::{
        admin::{portable_config::PortableConfigApplyExpected, provider::ProviderUpdateInput},
        app_state::{create_test_app_state, create_test_app_state_with_secret_encryption_key},
        portable_config_runtime::PortableConfigRuntimeState,
    };

    const PASSPHRASE: &str = "correct horse battery staple";
    const SOURCE_ENCRYPTION_KEY: &str =
        "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    const TARGET_ENCRYPTION_KEY: &str =
        "101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f";
    const FIXTURE_PREVIEW_NOW: i64 = 1_700_000_000_000;
    const LIVE_EXPORT_NOW: i64 = 1_750_000_000_000;

    fn fixture_package() -> Vec<u8> {
        include_str!("fixtures/r9_9_v2_package.hex")
            .trim()
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    }

    fn expected_from_preview(
        preview: &cyder_domain::portable_config::PreviewResponse,
    ) -> PortableConfigApplyExpected {
        PortableConfigApplyExpected {
            preview_contract_version: preview.preview_contract_version,
            manifest_id: preview.manifest_id.clone(),
            package_digest: preview.package_digest.clone(),
            plan_fingerprint: preview.plan_fingerprint.clone(),
        }
    }

    async fn seed_source_and_export_live_package(
        database: TestDatabase,
        encryption_key: &str,
    ) -> (Vec<u8>, String) {
        let app_state =
            create_test_app_state_with_secret_encryption_key(database, encryption_key).await;
        let fixture = fixture_package();
        let preview = app_state
            .admin()
            .portable_config_preview
            .preview_at(PASSPHRASE, &fixture, FIXTURE_PREVIEW_NOW)
            .await
            .expect("fixed V2 fixture should preview on the source backend");
        let expected = expected_from_preview(&preview);
        app_state
            .admin()
            .portable_config_apply
            .apply(
                app_state.portable_config_runtime(),
                PASSPHRASE,
                &fixture,
                &expected,
            )
            .await
            .expect("fixed V2 fixture should seed the source backend");

        let provider = app_state
            .admin()
            .provider
            .list_providers()
            .await
            .expect("seeded Provider should list")
            .into_iter()
            .next()
            .expect("fixture should contain one Provider");
        app_state
            .admin()
            .provider
            .update_provider(
                provider.id,
                ProviderUpdateInput {
                    expected_revision: provider.revision,
                    name: provider.name.clone(),
                    is_enabled: None,
                    provider_api_key_mode: None,
                    default_source_id: None,
                    balance_query_config: Some(Some(ProviderBalanceQueryConfig {
                        url: "https://portable-balance.example.test/account?scope=current"
                            .to_string(),
                        auth_type: ProviderBalanceAuthType::AnthropicApiKey,
                        currency: CurrencyCode::parse("AUD").unwrap(),
                        use_proxy: false,
                        expression: "num(\"/credit/available\") - num(\"/credit/held\")"
                            .to_string(),
                    })),
                },
            )
            .await
            .expect("source Provider balance config should persist before export");

        let source_key_fingerprint = app_state
            .secret_encryption()
            .current_fingerprint()
            .expect("source secret encryption key should be configured")
            .as_str()
            .to_string();
        let exported = app_state
            .admin()
            .portable_config
            .export_at(PASSPHRASE, LIVE_EXPORT_NOW)
            .await
            .expect("current exporter should produce a live package");
        assert_eq!(exported.exported_at, LIVE_EXPORT_NOW);
        assert_eq!(exported.counts.providers, 1);
        assert_eq!(exported.counts.sources, 1);
        assert_eq!(exported.counts.provider_credentials, 1);
        assert_eq!(exported.counts.api_keys, 1);
        assert_eq!(exported.downstream_key_selection.included, 1);
        (exported.into_package(), source_key_fingerprint)
    }

    async fn apply_live_package_to_target(
        database: TestDatabase,
        encryption_key: &str,
        package: &[u8],
    ) -> std::sync::Arc<crate::service::app_state::AppState> {
        let app_state =
            create_test_app_state_with_secret_encryption_key(database, encryption_key).await;
        let preview = app_state
            .admin()
            .portable_config_preview
            .preview_at(PASSPHRASE, package, LIVE_EXPORT_NOW)
            .await
            .expect("live package should preview on the target backend");
        let expected = expected_from_preview(&preview);
        let applied = app_state
            .admin()
            .portable_config_apply
            .apply(
                app_state.portable_config_runtime(),
                PASSPHRASE,
                package,
                &expected,
            )
            .await
            .expect("live package should apply on the target backend");
        assert_eq!(applied.outcome, ApplyOutcome::AppliedRestartRequired);
        app_state
    }

    async fn assert_live_target(
        app_state: &std::sync::Arc<crate::service::app_state::AppState>,
        source_key_fingerprint: &str,
    ) {
        let target_key_fingerprint = app_state
            .secret_encryption()
            .current_fingerprint()
            .expect("target secret encryption key should be configured")
            .as_str()
            .to_string();
        assert_ne!(source_key_fingerprint, target_key_fingerprint);

        let snapshot = PortableConfigSnapshot::load(app_state.database().as_ref(), LIVE_EXPORT_NOW)
            .await
            .expect("target snapshot should reload the live package graph");
        let balance_config = snapshot.providers[0]
            .balance_query_config
            .as_ref()
            .expect("Provider balance config should survive cross-backend Apply");
        assert_eq!(balance_config.currency.as_str(), "AUD");
        assert_eq!(
            balance_config.auth_type,
            ProviderBalanceAuthType::AnthropicApiKey
        );
        assert_eq!(
            balance_config.url,
            "https://portable-balance.example.test/account?scope=current"
        );
        assert_eq!(
            balance_config.expression,
            "num(\"/credit/available\") - num(\"/credit/held\")"
        );
        let counts = snapshot.counts();
        assert_eq!(counts.providers, 1);
        assert_eq!(counts.sources, 1);
        assert_eq!(counts.provider_credentials, 1);
        assert_eq!(counts.physical_models, 1);
        assert_eq!(counts.source_bindings, 1);
        assert_eq!(counts.logical_models, 1);
        assert_eq!(counts.patch_variants, 1);
        assert_eq!(counts.patch_rules, 1);
        assert_eq!(counts.rate_cards, 1);
        assert_eq!(counts.rate_versions, 2);
        assert_eq!(counts.price_items, 9);
        assert_eq!(counts.time_windows, 2);
        assert_eq!(counts.model_rate_card_bindings, 1);
        assert_eq!(counts.pricing_adjustments, 1);
        assert_eq!(counts.api_keys, 1);

        let imported =
            ApiKeyRepository::get_active_by_hash(app_state.database().as_ref(), &"a".repeat(64))
                .await
                .expect("the source key lookup should succeed")
                .expect("the source key should authenticate after live cross-backend Apply");
        assert!(imported.is_enabled);
        assert_eq!(imported.default_action, Action::Allow);
        assert_eq!(imported.rate_limit_rpm, None);
        assert_eq!(imported.max_concurrent_requests, None);
        assert_eq!(imported.quota_daily_requests, None);
        assert_eq!(imported.quota_daily_tokens, None);
        assert_eq!(imported.quota_monthly_tokens, None);

        let secret_tuple =
            ApiKeyRepository::secret_tuple_for_test(app_state.database().as_ref(), imported.id)
                .await
                .expect("target API key envelope should load");
        assert!(secret_tuple.0.is_none());
        assert!(secret_tuple.1.is_none());
        assert!(secret_tuple.3.is_none());

        let provider = app_state
            .admin()
            .provider
            .list_providers()
            .await
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        let cleared = app_state
            .admin()
            .provider
            .update_provider(
                provider.id,
                ProviderUpdateInput {
                    expected_revision: provider.revision,
                    name: provider.name.clone(),
                    is_enabled: None,
                    provider_api_key_mode: None,
                    default_source_id: None,
                    balance_query_config: Some(None),
                },
            )
            .await
            .expect("imported balance config should clear through the root CAS");
        assert!(cleared.balance_query_config.is_none());
        let cleared_snapshot =
            PortableConfigSnapshot::load(app_state.database().as_ref(), LIVE_EXPORT_NOW + 1)
                .await
                .expect("cleared balance config should remain exportable");
        assert!(cleared_snapshot.providers[0].balance_query_config.is_none());
        app_state
            .admin()
            .portable_config
            .export_at(PASSPHRASE, LIVE_EXPORT_NOW + 1)
            .await
            .expect("cleared balance config should produce another valid V2 package");
    }

    #[tokio::test]
    async fn apply_commits_once_sets_latch_and_replays_as_idempotent_restart_required() {
        let database =
            TestDatabase::new_sqlite_default("portable-config-apply-service.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let package = fixture_package();
        let preview = app_state
            .admin()
            .portable_config_preview
            .preview_at(PASSPHRASE, &package, 1_700_000_000_000)
            .await
            .expect("fixture should preview");
        let expected = PortableConfigApplyExpected {
            preview_contract_version: preview.preview_contract_version,
            manifest_id: preview.manifest_id.clone(),
            package_digest: preview.package_digest.clone(),
            plan_fingerprint: preview.plan_fingerprint.clone(),
        };

        let first = app_state
            .admin()
            .portable_config_apply
            .apply(
                app_state.portable_config_runtime(),
                PASSPHRASE,
                &package,
                &expected,
            )
            .await
            .expect("fixture should apply");
        assert_eq!(first.outcome, ApplyOutcome::AppliedRestartRequired);
        assert!(app_state.portable_config_runtime().restart_required());

        let second = app_state
            .admin()
            .portable_config_apply
            .apply(
                app_state.portable_config_runtime(),
                PASSPHRASE,
                &package,
                &expected,
            )
            .await
            .expect("same package should replay idempotently");
        assert_eq!(second.outcome, ApplyOutcome::AlreadyAppliedRestartRequired);
        assert_eq!(first.last_import, second.last_import);
    }

    #[tokio::test]
    async fn status_from_new_runtime_marks_old_receipt_active() {
        let database =
            TestDatabase::new_sqlite_default("portable-config-apply-status.sqlite").await;
        let app_state = create_test_app_state(database).await;
        let package = fixture_package();
        let preview = app_state
            .admin()
            .portable_config_preview
            .preview_at(PASSPHRASE, &package, 1_700_000_000_000)
            .await
            .expect("fixture should preview");
        let expected = PortableConfigApplyExpected {
            preview_contract_version: preview.preview_contract_version,
            manifest_id: preview.manifest_id,
            package_digest: preview.package_digest,
            plan_fingerprint: preview.plan_fingerprint,
        };
        let first = app_state
            .admin()
            .portable_config_apply
            .apply(
                app_state.portable_config_runtime(),
                PASSPHRASE,
                &package,
                &expected,
            )
            .await
            .expect("fixture should apply");
        assert_eq!(first.outcome, ApplyOutcome::AppliedRestartRequired);

        let fresh_runtime =
            PortableConfigRuntimeState::new_at(Utc::now().timestamp_millis().saturating_add(1_000));
        let status = app_state
            .admin()
            .portable_config_apply
            .status(&fresh_runtime)
            .await
            .expect("status should read receipt");
        assert_eq!(
            status.activation_state,
            cyder_domain::portable_config::ActivationState::Active
        );
        assert!(status.last_import.is_some());

        let replay = app_state
            .admin()
            .portable_config_apply
            .apply(&fresh_runtime, PASSPHRASE, &package, &expected)
            .await
            .expect("same package should be active after restart");
        assert_eq!(replay.outcome, ApplyOutcome::AlreadyApplied);
        assert_eq!(replay.last_import, first.last_import);
    }

    #[tokio::test]
    #[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
    async fn postgres17_live_export_import_round_trip_is_bidirectional_across_sqlite_and_postgres()
    {
        let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
            .expect("CYDER_TEST_POSTGRES_URL must target the dedicated PG17 database");

        let sqlite_source = TestDatabase::new_sqlite_default(
            "portable-config-live-roundtrip-sqlite-to-postgres-source.sqlite",
        )
        .await;
        let (sqlite_package, sqlite_source_fingerprint) =
            seed_source_and_export_live_package(sqlite_source, SOURCE_ENCRYPTION_KEY).await;

        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            "cyder_schema_test",
            "postgres",
        );
        let postgres_target = TestDatabase::new_postgres(&database_url).await;
        let postgres_target_state =
            apply_live_package_to_target(postgres_target, TARGET_ENCRYPTION_KEY, &sqlite_package)
                .await;
        assert_live_target(&postgres_target_state, &sqlite_source_fingerprint).await;
        drop(postgres_target_state);

        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            "cyder_schema_test",
            "postgres",
        );
        let postgres_source = TestDatabase::new_postgres(&database_url).await;
        let (postgres_package, postgres_source_fingerprint) =
            seed_source_and_export_live_package(postgres_source, SOURCE_ENCRYPTION_KEY).await;

        let sqlite_target = TestDatabase::new_sqlite_default(
            "portable-config-live-roundtrip-postgres-to-sqlite-target.sqlite",
        )
        .await;
        let sqlite_target_state =
            apply_live_package_to_target(sqlite_target, TARGET_ENCRYPTION_KEY, &postgres_package)
                .await;
        assert_live_target(&sqlite_target_state, &postgres_source_fingerprint).await;
    }

    #[tokio::test]
    #[ignore = "requires the dedicated PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
    async fn postgres17_v2_fixture_apply_reloads_full_graph_and_preserves_key_authentication() {
        let database_url = std::env::var("CYDER_TEST_POSTGRES_URL")
            .expect("CYDER_TEST_POSTGRES_URL must target the dedicated PG17 database");
        TestDatabase::reset_dedicated_postgres17_schema(
            &database_url,
            "cyder_schema_test",
            "postgres",
        );
        let database = TestDatabase::new_postgres(&database_url).await;
        let app_state = create_test_app_state(database.clone()).await;
        let package = fixture_package();
        let preview = app_state
            .admin()
            .portable_config_preview
            .preview_at(PASSPHRASE, &package, 1_700_000_000_000)
            .await
            .expect("fixed V2 fixture should preview on PostgreSQL");
        let expected = PortableConfigApplyExpected {
            preview_contract_version: preview.preview_contract_version,
            manifest_id: preview.manifest_id,
            package_digest: preview.package_digest,
            plan_fingerprint: preview.plan_fingerprint,
        };

        let applied = app_state
            .admin()
            .portable_config_apply
            .apply(
                app_state.portable_config_runtime(),
                PASSPHRASE,
                &package,
                &expected,
            )
            .await
            .expect("fixed V2 fixture should apply on PostgreSQL");
        assert_eq!(applied.outcome, ApplyOutcome::AppliedRestartRequired);
        assert!(app_state.portable_config_runtime().restart_required());

        let snapshot = PortableConfigSnapshot::load(&database.runtime(), LIVE_EXPORT_NOW)
            .await
            .expect("applied PostgreSQL graph should reload through the snapshot adapter");
        let counts = snapshot.counts();
        assert_eq!(counts.providers, 1);
        assert_eq!(counts.sources, 1);
        assert_eq!(counts.provider_credentials, 1);
        assert_eq!(counts.physical_models, 1);
        assert_eq!(counts.source_bindings, 1);
        assert_eq!(counts.logical_models, 1);
        assert_eq!(counts.patch_variants, 1);
        assert_eq!(counts.patch_rules, 1);
        assert_eq!(counts.rate_cards, 1);
        assert_eq!(counts.rate_versions, 2);
        assert_eq!(counts.price_items, 9);
        assert_eq!(counts.time_windows, 2);
        assert_eq!(counts.model_rate_card_bindings, 1);
        assert_eq!(counts.pricing_adjustments, 1);
        assert_eq!(counts.api_keys, 1);
        assert_eq!(applied.last_import.inserted.api_keys, 1);
        assert_eq!(applied.last_import.inserted.skipped_expired, 0);

        let verifier = ApiKeyRepository::get_active_by_hash(&database.runtime(), &"a".repeat(64))
            .await
            .expect("verifier fixture key lookup should succeed")
            .expect("verifier fixture key should authenticate by its imported digest");
        assert_eq!(verifier.default_action, Action::Allow);
        assert!(verifier.is_enabled);
        assert_eq!(verifier.rate_limit_rpm, None);
        assert_eq!(verifier.max_concurrent_requests, None);
        assert_eq!(verifier.quota_daily_requests, None);
        assert_eq!(verifier.quota_daily_tokens, None);
        assert_eq!(verifier.quota_monthly_tokens, None);
        let verifier_secret =
            ApiKeyRepository::secret_tuple_for_test(&database.runtime(), verifier.id)
                .await
                .expect("verifier fixture key secret tuple should load");
        assert!(verifier_secret.0.is_none());
        assert!(verifier_secret.1.is_none());
    }
}
