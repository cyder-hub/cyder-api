//! Version-dispatched Portable Config planning.

use cyder_domain::portable_config::{
    CompatibilityDisposition, CurrentImportPlan, CurrentImportPlanDisposition,
    CurrentImportPlanError, ImportKeyPlan, SafeModuleSummary, V2Manifest, V2SecretCredentialKind,
    ValidatedV2Manifest,
};
use cyder_tools::log::warn;
use serde::Serialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::{CryptoError, PortableConfigCrypto, PortableConfigDecoded};

const PLANNER_RESET_WARNINGS: [&str; 5] = [
    "new downstream API keys are enabled with default action ALLOW",
    "downstream API key limits and ACL rules are reset to unlimited and empty",
    "new downstream API key credit accounts start at zero balance",
    "verifier-only downstream API keys cannot be revealed",
    "existing target downstream API keys are not modified",
];

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum PortableConfigPlannerError {
    #[error("portable config manifest is invalid")]
    ManifestInvalid,
    #[error("portable config dependency graph is invalid")]
    DependencyInvalid,
    #[error("portable config domain values are invalid")]
    DomainInvalid,
    #[error("portable config semantic mapping is unsupported")]
    SemanticUnsupported,
}

impl From<CurrentImportPlanError> for PortableConfigPlannerError {
    fn from(error: CurrentImportPlanError) -> Self {
        match error {
            CurrentImportPlanError::InvalidEvaluationTimestamp => Self::DomainInvalid,
        }
    }
}

#[derive(Debug, Error)]
pub enum PortableConfigDeepParseError {
    #[error(transparent)]
    Crypto(#[from] CryptoError),
    #[error(transparent)]
    Planner(#[from] PortableConfigPlannerError),
}

#[derive(Clone, PartialEq, Eq)]
pub struct PortableConfigPlan {
    current: CurrentImportPlan,
    stable: CurrentImportPlan,
    package_digest: String,
    transport_digest: [u8; 32],
    safe_projection: PortableConfigSafeProjection,
    stable_safe_projection: PortableConfigSafeProjection,
}

impl PortableConfigPlan {
    pub fn manifest(&self) -> &V2Manifest {
        self.current.manifest()
    }

    pub fn package_digest(&self) -> &str {
        &self.package_digest
    }

    pub fn transport_digest(&self) -> &[u8; 32] {
        &self.transport_digest
    }

    pub fn safe_projection(&self) -> &PortableConfigSafeProjection {
        &self.safe_projection
    }

    pub(crate) fn stable_manifest(&self) -> &V2Manifest {
        self.stable.manifest()
    }

    pub(crate) fn stable_safe_projection(&self) -> &PortableConfigSafeProjection {
        &self.stable_safe_projection
    }

    pub fn into_manifest(self) -> V2Manifest {
        self.current.into_parts().0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PortableConfigSafeProjection {
    pub modules: SafeModuleSummary,
    pub key_plan: ImportKeyPlan,
    pub dispositions: Vec<CompatibilityDisposition>,
    pub reset_warnings: Vec<String>,
}

impl PortableConfigSafeProjection {
    pub fn plan_fingerprint_input(&self) -> PortableConfigPlanFingerprintInput {
        PortableConfigPlanFingerprintInput {
            modules: self.modules.clone(),
            key_plan: self.key_plan.clone(),
            dispositions: self.dispositions.clone(),
            reset_warnings: self.reset_warnings.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PortableConfigPlanFingerprintInput {
    pub modules: SafeModuleSummary,
    pub key_plan: ImportKeyPlan,
    pub dispositions: Vec<CompatibilityDisposition>,
    pub reset_warnings: Vec<String>,
}

pub struct PortableConfigPlanner;

impl PortableConfigPlanner {
    pub async fn decrypt_and_plan(
        crypto: &PortableConfigCrypto,
        passphrase: &str,
        package: &[u8],
    ) -> Result<PortableConfigPlan, PortableConfigDeepParseError> {
        let decoded = crypto.decrypt(passphrase, package).await?;
        let evaluated_at = chrono::Utc::now().timestamp_millis().max(0);
        Ok(Self::plan_at(decoded, evaluated_at)?)
    }

    pub async fn decrypt_and_plan_at(
        crypto: &PortableConfigCrypto,
        passphrase: &str,
        package: &[u8],
        evaluated_at: i64,
    ) -> Result<PortableConfigPlan, PortableConfigDeepParseError> {
        let decoded = crypto.decrypt(passphrase, package).await?;
        Ok(Self::plan_at(decoded, evaluated_at)?)
    }

    pub fn plan_at(
        decoded: PortableConfigDecoded,
        evaluated_at: i64,
    ) -> Result<PortableConfigPlan, PortableConfigPlannerError> {
        let PortableConfigDecoded {
            manifest,
            package_digest,
            transport_digest,
        } = decoded;
        let validated = ValidatedV2Manifest::try_new(manifest).map_err(|error| {
            warn!(
                "portable_config.v2_plan_rejected stage=input_validation reason={}",
                error
            );
            PortableConfigPlannerError::ManifestInvalid
        })?;
        let current = plan_v2(validated.clone(), evaluated_at, "evaluated")?;
        let stable = plan_v2(validated, 0, "stable")?;
        let stable_safe_projection = safe_projection(&stable);
        let mut current_safe_projection = safe_projection(&current);
        // The key module count describes the submitted resource while expiry
        // remains an evaluation-time disposition. Other module counts describe
        // the evaluated graph because ended adjustments are also removed.
        current_safe_projection.modules.api_keys = stable_safe_projection.modules.api_keys;
        Ok(PortableConfigPlan {
            current,
            stable,
            package_digest,
            transport_digest,
            safe_projection: current_safe_projection,
            stable_safe_projection,
        })
    }
}

fn plan_v2(
    manifest: ValidatedV2Manifest,
    evaluated_at: i64,
    phase: &'static str,
) -> Result<CurrentImportPlan, PortableConfigPlannerError> {
    CurrentImportPlan::from_v2(manifest, evaluated_at).map_err(|error| {
        warn!(
            "portable_config.v2_plan_rejected phase={} reason={}",
            phase, error
        );
        error.into()
    })
}

fn safe_projection(plan: &CurrentImportPlan) -> PortableConfigSafeProjection {
    let manifest = plan.manifest();
    let expired_keys = disposition_count(plan, |item| match item {
        CurrentImportPlanDisposition::ExpiredApiKeyDiscarded { count } => Some(*count),
        _ => None,
    });
    let key_plan = ImportKeyPlan {
        will_import: manifest.modules.downstream_api_key.api_keys.len() as u64,
        skipped_existing: 0,
        skipped_expired: expired_keys as u64,
        plaintext_credentials: manifest
            .modules
            .downstream_api_key
            .api_keys
            .iter()
            .filter(|key| key.credential.kind() == V2SecretCredentialKind::PlaintextSecret)
            .count() as u64,
        verifier_only_credentials: manifest
            .modules
            .downstream_api_key
            .api_keys
            .iter()
            .filter(|key| key.credential.kind() == V2SecretCredentialKind::Sha256VerifierV1)
            .count() as u64,
    };
    PortableConfigSafeProjection {
        modules: module_summary(manifest),
        key_plan,
        dispositions: safe_dispositions(),
        reset_warnings: PLANNER_RESET_WARNINGS
            .iter()
            .map(|warning| (*warning).to_string())
            .collect(),
    }
}

fn disposition_count(
    plan: &CurrentImportPlan,
    extract: impl Fn(&CurrentImportPlanDisposition) -> Option<usize>,
) -> usize {
    plan.dispositions().iter().filter_map(extract).sum()
}

fn safe_dispositions() -> Vec<CompatibilityDisposition> {
    let mut values = vec![
        CompatibilityDisposition::preserved(
            "core_configuration",
            "provider, source, model, logical model, patch, and credential relationships are preserved",
        ),
        CompatibilityDisposition::mapped(
            "database_identity",
            "package references are mapped to fresh target identities and initial local versions",
        ),
        CompatibilityDisposition::reset(
            "downstream_api_key.governance",
            "new keys use enabled ALLOW policy with empty ACL and unlimited request/token limits",
        ),
    ];
    values.push(CompatibilityDisposition::preserved(
        "v2.cost_configuration",
        "rate-card timelines, model bindings, and pricing-adjustment intervals are preserved",
    ));
    values
}

fn module_summary(manifest: &V2Manifest) -> SafeModuleSummary {
    let providers = &manifest.modules.provider_connectivity.providers;
    let models = &manifest.modules.physical_model.physical_models;
    let variants = &manifest.modules.request_patch.variants;
    let cards = &manifest.modules.cost_configuration.rate_cards;
    let mut rate_versions = 0_u64;
    let mut price_bands = 0_u64;
    let mut price_items = 0_u64;
    let mut time_windows = 0_u64;
    for card in cards {
        rate_versions += card.versions.len() as u64;
        for version in &card.versions {
            for profile in
                version
                    .pricing
                    .standard
                    .iter()
                    .chain(version.pricing.scheduled.iter().flat_map(|scheduled| {
                        [&scheduled.default_profile, &scheduled.alternate_profile]
                    }))
            {
                price_bands += 1 + profile.tiers.len() as u64;
                price_items += profile.base.items.len() as u64;
                price_items += profile
                    .tiers
                    .iter()
                    .map(|band| band.items.len() as u64)
                    .sum::<u64>();
            }
            time_windows += version
                .pricing
                .scheduled
                .as_ref()
                .map_or(0, |scheduled| scheduled.windows.len() as u64);
        }
    }
    SafeModuleSummary {
        providers: providers.len() as u64,
        sources: providers.iter().map(|row| row.sources.len() as u64).sum(),
        provider_credentials: providers
            .iter()
            .map(|row| row.credentials.len() as u64)
            .sum(),
        physical_models: models.len() as u64,
        source_bindings: models
            .iter()
            .map(|row| row.source_bindings.len() as u64)
            .sum(),
        logical_models: manifest.modules.logical_model.logical_models.len() as u64,
        patch_variants: variants.len() as u64,
        patch_rules: variants.iter().map(|row| row.rules.len() as u64).sum(),
        rate_cards: cards.len() as u64,
        rate_versions,
        price_bands,
        price_items,
        time_windows,
        model_rate_card_bindings: models
            .iter()
            .filter(|model| model.current_rate_card_ref.is_some())
            .count() as u64,
        pricing_adjustments: manifest
            .modules
            .cost_configuration
            .pricing_adjustments
            .len() as u64,
        api_keys: manifest.modules.downstream_api_key.api_keys.len() as u64,
    }
}

pub fn plan_fingerprint(projection: &PortableConfigSafeProjection) -> String {
    let bytes = serde_json::to_vec(&projection.plan_fingerprint_input())
        .expect("safe Portable Config projection must serialize");
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::portable_config::V2Manifest;

    fn decoded(manifest: V2Manifest) -> PortableConfigDecoded {
        PortableConfigDecoded {
            manifest,
            package_digest: "a".repeat(64),
            transport_digest: [0xa; 32],
        }
    }

    #[test]
    fn v2_resource_builds_the_current_plan_without_a_compatibility_reader() {
        let v2: V2Manifest = serde_json::from_str(include_str!(
            "../../../../../crates/domain/src/portable_config/v2/fixtures/r9_9_v2_manifest.json"
        ))
        .unwrap();
        let v2 = PortableConfigPlanner::plan_at(decoded(v2), 1_700_000_000_001).unwrap();
        assert_eq!(v2.manifest().resource_schema_version, 2);
        assert_eq!(v2.safe_projection().modules.pricing_adjustments, 1);
        assert!(
            v2.safe_projection()
                .dispositions
                .iter()
                .any(|item| item.field_category == "v2.cost_configuration")
        );
    }

    #[test]
    fn fingerprint_contains_only_safe_projection_and_is_stable() {
        let manifest: V2Manifest = serde_json::from_str(include_str!(
            "../../../../../crates/domain/src/portable_config/v2/fixtures/r9_9_v2_manifest.json"
        ))
        .unwrap();
        let plan = PortableConfigPlanner::plan_at(decoded(manifest), 1_700_000_000_001).unwrap();
        assert_eq!(plan_fingerprint(plan.safe_projection()).len(), 64);
        assert_eq!(
            plan_fingerprint(plan.safe_projection()),
            plan_fingerprint(plan.safe_projection())
        );
    }
}
