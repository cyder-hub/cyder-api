//! Database-free deep validation and planning for Portable Config V1.
//!
//! The planner is deliberately placed between the codec and every target-side
//! operation.  It consumes the decrypted frozen manifest, builds typed
//! reference indexes, validates the dependency graph, and produces only a
//! safe projection plus the semantic translation used by later Preview and
//! Apply work.  It does not read target state or write any state.

use std::collections::{BTreeMap, BTreeSet};

use cyder_domain::portable_config::v1::{
    V1PromotionScope, V1SemanticManifest, V1ValidationCategory, V1ValidationError,
};
use cyder_domain::portable_config::{
    CompatibilityDisposition, CompatibilityDispositionKind, CurrentVersionTranslation,
    CurrentVersionTranslator, ImportKeyPlan, SafeModuleSummary, V1Manifest, V1ManifestModules,
    V1SecretCredential, canonical_json_bytes, validate_manifest,
};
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

impl From<V1ValidationError> for PortableConfigPlannerError {
    fn from(error: V1ValidationError) -> Self {
        match error.category() {
            V1ValidationCategory::Manifest => Self::ManifestInvalid,
            V1ValidationCategory::Dependency => Self::DependencyInvalid,
            V1ValidationCategory::Domain => Self::DomainInvalid,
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

/// A target-independent result of deep parsing.  The manifest remains
/// available for the later target adapter, while `safe_projection` contains
/// only values that may be shown to a Manager.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortableConfigPlan {
    translation: CurrentVersionTranslation,
    package_digest: String,
    transport_digest: [u8; 32],
    safe_projection: PortableConfigSafeProjection,
}

impl PortableConfigPlan {
    pub fn translation(&self) -> &CurrentVersionTranslation {
        &self.translation
    }

    pub fn semantic(&self) -> &V1SemanticManifest {
        self.translation.semantic()
    }

    pub fn manifest(&self) -> &V1Manifest {
        self.semantic().as_manifest()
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

    pub fn into_manifest(self) -> V1Manifest {
        self.translation.into_parts().0.into_manifest()
    }
}

/// Safe, non-secret plan data.  This is intentionally separate from the V1
/// Manifest and cannot expose URLs, patch values, credential material, or
/// database identities.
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

/// Stable, secret-free input used by task 8 when it binds target eligibility
/// and key deduplication results to a plan fingerprint.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PortableConfigPlanFingerprintInput {
    pub modules: SafeModuleSummary,
    pub key_plan: ImportKeyPlan,
    pub dispositions: Vec<CompatibilityDisposition>,
    pub reset_warnings: Vec<String>,
}

impl PortableConfigPlanner {
    /// Decrypts with the shared bounded crypto executor and then performs all
    /// frozen V1/dependency/current-version checks before returning a plan.
    pub async fn decrypt_and_plan(
        crypto: &PortableConfigCrypto,
        passphrase: &str,
        package: &[u8],
    ) -> Result<PortableConfigPlan, PortableConfigDeepParseError> {
        let decoded = crypto.decrypt(passphrase, package).await?;
        Ok(Self::plan(decoded)?)
    }

    pub fn plan(
        decoded: PortableConfigDecoded,
    ) -> Result<PortableConfigPlan, PortableConfigPlannerError> {
        let PortableConfigDecoded {
            manifest,
            package_digest,
            transport_digest,
        } = decoded;

        validate_manifest(&manifest).map_err(PortableConfigPlannerError::from)?;
        validate_typed_dependency_graph(&manifest)?;
        let translation = CurrentVersionTranslator::translate(manifest)
            .map_err(PortableConfigPlannerError::from)?;
        if translation
            .dispositions()
            .iter()
            .any(|item| item.disposition == CompatibilityDispositionKind::Blocked)
        {
            return Err(PortableConfigPlannerError::SemanticUnsupported);
        }
        let safe_projection = safe_projection(&translation);

        Ok(PortableConfigPlan {
            translation,
            package_digest,
            transport_digest,
            safe_projection,
        })
    }
}

pub struct PortableConfigPlanner;

fn safe_projection(translation: &CurrentVersionTranslation) -> PortableConfigSafeProjection {
    let manifest = translation.semantic().as_manifest();
    let modules = &manifest.modules;
    let key_plan = ImportKeyPlan {
        will_import: modules.downstream_api_key.api_keys.len() as u64,
        skipped_existing: 0,
        skipped_expired: 0,
        plaintext_credentials: modules
            .downstream_api_key
            .api_keys
            .iter()
            .filter(|key| matches!(key.credential, V1SecretCredential::PlaintextSecret { .. }))
            .count() as u64,
        verifier_only_credentials: modules
            .downstream_api_key
            .api_keys
            .iter()
            .filter(|key| matches!(key.credential, V1SecretCredential::Sha256VerifierV1 { .. }))
            .count() as u64,
    };
    PortableConfigSafeProjection {
        modules: module_summary(modules),
        key_plan,
        dispositions: translation.dispositions().to_vec(),
        reset_warnings: PLANNER_RESET_WARNINGS
            .iter()
            .map(|warning| (*warning).to_string())
            .collect(),
    }
}

fn module_summary(modules: &V1ManifestModules) -> SafeModuleSummary {
    let provider_credentials = modules
        .provider_connectivity
        .providers
        .iter()
        .map(|provider| provider.credentials.len())
        .sum::<usize>();
    let sources = modules
        .provider_connectivity
        .providers
        .iter()
        .map(|provider| provider.sources.len())
        .sum::<usize>();
    let source_selections = modules
        .physical_model
        .physical_models
        .iter()
        .map(|model| model.source_selections.len())
        .sum::<usize>();
    let patch_rules = modules
        .request_patch
        .variants
        .iter()
        .map(|variant| variant.rules.len())
        .sum::<usize>();
    let mut price_bands = 0_usize;
    let mut price_items = 0_usize;
    let mut time_windows = 0_usize;
    let mut rate_versions = 0_usize;
    for card in &modules.cost_configuration.rate_cards {
        rate_versions += card.versions.len();
        for version in &card.versions {
            price_bands += usize::from(version.base.is_some()) + version.tiers.len();
            if let Some(base) = &version.base {
                price_items += base.items.len();
            }
            for tier in &version.tiers {
                price_items += tier.items.len();
            }
            time_windows += version.time_windows.len();
        }
    }
    SafeModuleSummary {
        providers: modules.provider_connectivity.providers.len() as u64,
        sources: sources as u64,
        provider_credentials: provider_credentials as u64,
        physical_models: modules.physical_model.physical_models.len() as u64,
        source_selections: source_selections as u64,
        logical_models: modules.logical_model.logical_models.len() as u64,
        patch_variants: modules.request_patch.variants.len() as u64,
        patch_rules: patch_rules as u64,
        rate_cards: modules.cost_configuration.rate_cards.len() as u64,
        rate_versions: rate_versions as u64,
        price_bands: price_bands as u64,
        price_items: price_items as u64,
        time_windows: time_windows as u64,
        model_bindings: modules.cost_configuration.model_bindings.len() as u64,
        promotions: modules.cost_configuration.promotions.len() as u64,
        api_keys: modules.downstream_api_key.api_keys.len() as u64,
    }
}

fn validate_typed_dependency_graph(
    manifest: &V1Manifest,
) -> Result<(), PortableConfigPlannerError> {
    let modules = &manifest.modules;
    let mut providers = BTreeSet::new();
    let mut sources = BTreeMap::new();
    let mut credentials = BTreeMap::new();
    let mut physical_models = BTreeMap::new();
    let mut logical_models = BTreeSet::new();
    let mut patch_variants = BTreeSet::new();
    let mut patch_rules = BTreeSet::new();
    let mut rate_cards = BTreeSet::new();
    let mut rate_versions = BTreeSet::new();
    let mut promotions = BTreeSet::new();
    let mut downstream_keys = BTreeSet::new();
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

    for provider in &modules.provider_connectivity.providers {
        insert_unique(&mut providers, &provider.provider_ref)?;
        ensure_node(&mut edges, &provider.provider_ref);
        for source in &provider.sources {
            insert_owner(&mut sources, &source.source_ref, &provider.provider_ref)?;
            add_edge(&mut edges, &provider.provider_ref, &source.source_ref);
            ensure_node(&mut edges, &source.source_ref);
            if let Some(credential_ref) = &source.credential_ref {
                if !provider
                    .credentials
                    .iter()
                    .any(|credential| credential.credential_ref == *credential_ref)
                {
                    return Err(PortableConfigPlannerError::DependencyInvalid);
                }
                add_edge(&mut edges, &source.source_ref, credential_ref);
            }
        }
        for credential in &provider.credentials {
            insert_owner(
                &mut credentials,
                &credential.credential_ref,
                &provider.provider_ref,
            )?;
            add_edge(
                &mut edges,
                &provider.provider_ref,
                &credential.credential_ref,
            );
            ensure_node(&mut edges, &credential.credential_ref);
        }
    }

    for model in &modules.physical_model.physical_models {
        insert_unique_map(&mut physical_models, &model.model_ref, &model.provider_ref)?;
        ensure_node(&mut edges, &model.model_ref);
        if !providers.contains(model.provider_ref.as_str()) {
            return Err(PortableConfigPlannerError::DependencyInvalid);
        }
        add_edge(&mut edges, &model.model_ref, &model.provider_ref);
        for selection in &model.source_selections {
            if sources.get(selection.source_ref.as_str()) != Some(&model.provider_ref.as_str()) {
                return Err(PortableConfigPlannerError::DependencyInvalid);
            }
            add_edge(&mut edges, &model.model_ref, &selection.source_ref);
        }
    }

    for model in &modules.logical_model.logical_models {
        insert_unique(&mut logical_models, &model.logical_model_ref)?;
        ensure_node(&mut edges, &model.logical_model_ref);
        if !physical_models.contains_key(model.target_model_ref.as_str()) {
            return Err(PortableConfigPlannerError::DependencyInvalid);
        }
        add_edge(
            &mut edges,
            &model.logical_model_ref,
            &model.target_model_ref,
        );
    }

    for variant in &modules.request_patch.variants {
        insert_unique(&mut patch_variants, &variant.variant_ref)?;
        ensure_node(&mut edges, &variant.variant_ref);
        if !sources.contains_key(variant.source_ref.as_str()) {
            return Err(PortableConfigPlannerError::DependencyInvalid);
        }
        add_edge(&mut edges, &variant.variant_ref, &variant.source_ref);
        if let Some(model_ref) = &variant.model_ref {
            let Some(provider_ref) = physical_models.get(model_ref.as_str()) else {
                return Err(PortableConfigPlannerError::DependencyInvalid);
            };
            if sources.get(variant.source_ref.as_str()) != Some(provider_ref) {
                return Err(PortableConfigPlannerError::DependencyInvalid);
            }
            add_edge(&mut edges, &variant.variant_ref, model_ref);
        }
        for rule in &variant.rules {
            insert_unique(&mut patch_rules, &rule.rule_ref)?;
            add_edge(&mut edges, &variant.variant_ref, &rule.rule_ref);
            ensure_node(&mut edges, &rule.rule_ref);
        }
    }

    for card in &modules.cost_configuration.rate_cards {
        insert_unique(&mut rate_cards, &card.rate_card_ref)?;
        ensure_node(&mut edges, &card.rate_card_ref);
        for version in &card.versions {
            insert_unique(&mut rate_versions, &version.version_ref)?;
            add_edge(&mut edges, &card.rate_card_ref, &version.version_ref);
            ensure_node(&mut edges, &version.version_ref);
        }
    }
    for binding in &modules.cost_configuration.model_bindings {
        if !physical_models.contains_key(binding.model_ref.as_str())
            || !rate_cards.contains(binding.rate_card_ref.as_str())
        {
            return Err(PortableConfigPlannerError::DependencyInvalid);
        }
    }
    for promotion in &modules.cost_configuration.promotions {
        insert_unique(&mut promotions, &promotion.promotion_ref)?;
        ensure_node(&mut edges, &promotion.promotion_ref);
        let target_exists = match promotion.scope {
            V1PromotionScope::Provider => providers.contains(promotion.target_ref.as_str()),
            V1PromotionScope::Model => physical_models.contains_key(promotion.target_ref.as_str()),
        };
        if !target_exists {
            return Err(PortableConfigPlannerError::DependencyInvalid);
        }
        add_edge(&mut edges, &promotion.promotion_ref, &promotion.target_ref);
    }
    for key in &modules.downstream_api_key.api_keys {
        insert_unique(&mut downstream_keys, &key.api_key_ref)?;
        ensure_node(&mut edges, &key.api_key_ref);
    }

    ensure_all_edge_targets_are_nodes(&edges)?;
    ensure_acyclic(&edges)
}

fn insert_unique<'a>(
    set: &mut BTreeSet<&'a str>,
    value: &'a str,
) -> Result<(), PortableConfigPlannerError> {
    set.insert(value)
        .then_some(())
        .ok_or(PortableConfigPlannerError::DependencyInvalid)
}

fn insert_owner<'a>(
    owners: &mut BTreeMap<&'a str, &'a str>,
    value: &'a str,
    owner: &'a str,
) -> Result<(), PortableConfigPlannerError> {
    owners
        .insert(value, owner)
        .is_none()
        .then_some(())
        .ok_or(PortableConfigPlannerError::DependencyInvalid)
}

fn insert_unique_map<'a>(
    values: &mut BTreeMap<&'a str, &'a str>,
    value: &'a str,
    owner: &'a str,
) -> Result<(), PortableConfigPlannerError> {
    insert_owner(values, value, owner)
}

fn ensure_node(edges: &mut BTreeMap<String, BTreeSet<String>>, node: &str) {
    edges.entry(node.to_string()).or_default();
}

fn add_edge(edges: &mut BTreeMap<String, BTreeSet<String>>, from: &str, to: &str) {
    edges
        .entry(from.to_string())
        .or_default()
        .insert(to.to_string());
}

fn ensure_all_edge_targets_are_nodes(
    edges: &BTreeMap<String, BTreeSet<String>>,
) -> Result<(), PortableConfigPlannerError> {
    if edges
        .values()
        .flat_map(|targets| targets.iter())
        .any(|target| !edges.contains_key(target))
    {
        Err(PortableConfigPlannerError::DependencyInvalid)
    } else {
        Ok(())
    }
}

fn ensure_acyclic(
    edges: &BTreeMap<String, BTreeSet<String>>,
) -> Result<(), PortableConfigPlannerError> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum VisitState {
        Visiting,
        Visited,
    }

    fn visit(
        node: &str,
        edges: &BTreeMap<String, BTreeSet<String>>,
        states: &mut BTreeMap<String, VisitState>,
    ) -> bool {
        match states.get(node) {
            Some(VisitState::Visiting) => return false,
            Some(VisitState::Visited) => return true,
            None => {}
        }
        states.insert(node.to_string(), VisitState::Visiting);
        if edges
            .get(node)
            .into_iter()
            .flat_map(|targets| targets.iter())
            .any(|target| !visit(target, edges, states))
        {
            return false;
        }
        states.insert(node.to_string(), VisitState::Visited);
        true
    }

    let mut states = BTreeMap::new();
    if edges.keys().any(|node| !visit(node, edges, &mut states)) {
        Err(PortableConfigPlannerError::DependencyInvalid)
    } else {
        Ok(())
    }
}

/// Hashes only canonical, secret-free planner input.  Task 8 adds target
/// eligibility and key deduplication facts before hashing its final plan.
pub fn hash_safe_projection(
    projection: &PortableConfigSafeProjection,
) -> Result<String, PortableConfigPlannerError> {
    let bytes = canonical_json_bytes(&projection.plan_fingerprint_input())
        .map_err(|_| PortableConfigPlannerError::ManifestInvalid)?;
    let digest = Sha256::digest(bytes);
    Ok(digest.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::portable_config::V1Manifest;

    fn fixture_manifest() -> V1Manifest {
        serde_json::from_str(include_str!(
            "../../../../../crates/domain/src/portable_config/v1/fixtures/r9_4_v1_manifest.json"
        ))
        .expect("fixture manifest should parse")
    }

    fn decoded(manifest: V1Manifest) -> PortableConfigDecoded {
        PortableConfigDecoded {
            manifest,
            package_digest: "a".repeat(64),
            transport_digest: [7_u8; 32],
        }
    }

    #[test]
    fn planner_builds_typed_graph_and_secret_free_projection() {
        let plan = PortableConfigPlanner::plan(decoded(fixture_manifest()))
            .expect("fixture should produce a plan");
        assert_eq!(plan.safe_projection().modules.providers, 1);
        assert_eq!(plan.safe_projection().modules.api_keys, 2);
        assert_eq!(plan.safe_projection().key_plan.plaintext_credentials, 1);
        assert_eq!(plan.safe_projection().key_plan.verifier_only_credentials, 1);
        let serialized = serde_json::to_string(plan.safe_projection()).unwrap();
        assert!(!serialized.contains("provider-secret"));
        assert!(!serialized.contains("cyder-plain-fixture"));
        assert!(!serialized.contains("example.test"));
        assert!(hash_safe_projection(plan.safe_projection()).unwrap().len() == 64);
    }

    #[test]
    fn planner_rejects_duplicate_cross_provider_credential_refs() {
        let mut manifest = fixture_manifest();
        let mut second = manifest.modules.provider_connectivity.providers[0].clone();
        second.provider_ref = "provider:00000002".to_string();
        second.provider_key = "second-provider".to_string();
        second.sources.clear();
        manifest
            .modules
            .provider_connectivity
            .providers
            .push(second);
        manifest.modules.provider_connectivity.providers[1].credentials[0].credential_ref =
            "provider_credential:00000001".to_string();
        assert_eq!(
            PortableConfigPlanner::plan(decoded(manifest)),
            Err(PortableConfigPlannerError::DependencyInvalid)
        );
    }

    #[test]
    fn planner_rejects_ambiguous_source_credential_pinning_as_semantic_unsupported() {
        let mut manifest = fixture_manifest();
        manifest.modules.provider_connectivity.providers[0]
            .credentials
            .push(
                cyder_domain::portable_config::v1::V1SecretCredentialResource {
                    credential_ref: "provider_credential:00000002".to_string(),
                    description: Some("second credential".to_string()),
                    key_prefix: "sk-second".to_string(),
                    key_last4: "2222".to_string(),
                    secret: cyder_domain::portable_config::V1Secret::new("second-provider-secret"),
                    is_enabled: true,
                },
            );
        assert_eq!(
            PortableConfigPlanner::plan(decoded(manifest)),
            Err(PortableConfigPlannerError::SemanticUnsupported)
        );
    }

    #[test]
    fn planner_rejects_cycle_in_explicit_graph_inputs_before_target_work() {
        let mut manifest = fixture_manifest();
        manifest.modules.physical_model.physical_models[0].provider_ref =
            "physical_model:00000001".to_string();
        assert_eq!(
            PortableConfigPlanner::plan(decoded(manifest)),
            Err(PortableConfigPlannerError::DependencyInvalid)
        );
    }

    #[tokio::test]
    async fn deep_parser_reuses_outer_codec_and_builds_plan_after_decryption() {
        let package = include_str!("fixtures/r9_4_v1_package.hex")
            .trim()
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect::<Vec<_>>();
        let plan = PortableConfigPlanner::decrypt_and_plan(
            &PortableConfigCrypto::new(),
            "correct horse battery staple",
            &package,
        )
        .await
        .expect("golden package should deep-parse");
        assert_eq!(plan.manifest().manifest_id, fixture_manifest().manifest_id);
        assert_eq!(plan.package_digest().len(), 64);
    }
}
