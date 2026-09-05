use serde::{Deserialize, Serialize};

use super::v1::{
    V1Manifest, V1PromotionScope, V1RateCardState, V1RateVersionState, V1SemanticManifest,
    V1SourceSelectionMode, V1ValidationError,
};
use crate::{
    cost::rate_card::{CardState, CurrencyCode, VersionState},
    enums::{
        AccountCurrency, BillingMode, ModelKind, ProviderApiKeyMode, ReportedCostProfile,
        RequestPatchOperation, RequestPatchPlacement, UpstreamProfileType,
    },
    usage::UsageMeter,
};

/// Explicit compatibility result for one stable V1 semantic field/category.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CompatibilityDispositionKind {
    Preserved,
    Mapped,
    ResetWithWarning,
    Blocked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompatibilityDisposition {
    pub field_category: String,
    pub disposition: CompatibilityDispositionKind,
    pub message: String,
}

impl CompatibilityDisposition {
    pub fn preserved(field_category: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field_category: field_category.into(),
            disposition: CompatibilityDispositionKind::Preserved,
            message: message.into(),
        }
    }

    pub fn reset(field_category: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field_category: field_category.into(),
            disposition: CompatibilityDispositionKind::ResetWithWarning,
            message: message.into(),
        }
    }

    pub fn mapped(field_category: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field_category: field_category.into(),
            disposition: CompatibilityDispositionKind::Mapped,
            message: message.into(),
        }
    }

    pub fn blocked(field_category: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field_category: field_category.into(),
            disposition: CompatibilityDispositionKind::Blocked,
            message: message.into(),
        }
    }
}

/// The explicit V1-to-current semantic boundary.
///
/// This adapter deliberately returns the frozen semantic manifest rather than
/// current database rows or CRUD inputs.  Persistence adapters can later use
/// the package references to build their target ID map without changing the
/// wire contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrentVersionTranslation {
    semantic: V1SemanticManifest,
    dispositions: Vec<CompatibilityDisposition>,
}

impl CurrentVersionTranslation {
    pub fn semantic(&self) -> &V1SemanticManifest {
        &self.semantic
    }

    pub fn dispositions(&self) -> &[CompatibilityDisposition] {
        &self.dispositions
    }

    pub fn into_parts(self) -> (V1SemanticManifest, Vec<CompatibilityDisposition>) {
        (self.semantic, self.dispositions)
    }
}

pub struct CurrentVersionTranslator;

impl CurrentVersionTranslator {
    pub fn translate(manifest: V1Manifest) -> Result<CurrentVersionTranslation, V1ValidationError> {
        super::v1::validate_manifest(&manifest)?;
        map_current_semantics(&manifest)?;
        let mut dispositions = vec![
            CompatibilityDisposition::preserved(
                "provider_connectivity",
                "provider, source, and provider credential execution semantics are preserved",
            ),
            CompatibilityDisposition::preserved(
                "physical_model",
                "single-target physical model execution semantics are preserved",
            ),
            CompatibilityDisposition::preserved(
                "logical_model",
                "logical model public identity and target semantics are preserved",
            ),
            CompatibilityDisposition::preserved(
                "request_patch",
                "source/model patch variant semantics are preserved",
            ),
            CompatibilityDisposition::preserved(
                "cost_configuration",
                "rate card and promotion business intervals are preserved",
            ),
            CompatibilityDisposition::preserved(
                "downstream_api_key.credential",
                "the presented credential remains authentication-equivalent",
            ),
            CompatibilityDisposition::reset(
                "downstream_api_key.governance",
                "default action, enabled state, limits, ACL, and credit facts are rebuilt by policy",
            ),
            CompatibilityDisposition::mapped(
                "database_identity",
                "package references are mapped to fresh target identities",
            ),
        ];
        append_source_credential_disposition(&manifest, &mut dispositions);
        dispositions.shrink_to_fit();
        Ok(CurrentVersionTranslation {
            semantic: V1SemanticManifest::new(manifest),
            dispositions,
        })
    }
}

/// The current persistence/runtime contract selects credentials from the
/// Provider pool using `provider_api_key_mode`; it has no Source-level
/// credential foreign key.  A V1 source reference is therefore safe to map
/// only when the referenced credential is the Provider's sole enabled
/// credential.  Ambiguous source pinning is a core execution difference and
/// must fail as a typed semantic BLOCKED result instead of being discarded.
fn append_source_credential_disposition(
    manifest: &V1Manifest,
    dispositions: &mut Vec<CompatibilityDisposition>,
) {
    let mut has_safe_mapping = false;
    let mut has_blocked_mapping = false;

    for provider in &manifest.modules.provider_connectivity.providers {
        let enabled_credentials = provider
            .credentials
            .iter()
            .filter(|credential| credential.is_enabled)
            .collect::<Vec<_>>();
        for source in &provider.sources {
            let Some(credential_ref) = &source.credential_ref else {
                continue;
            };
            let is_sole_enabled_credential = enabled_credentials.len() == 1
                && enabled_credentials[0].credential_ref == *credential_ref;
            if is_sole_enabled_credential {
                has_safe_mapping = true;
            } else {
                has_blocked_mapping = true;
            }
        }
    }

    if has_blocked_mapping {
        dispositions.push(CompatibilityDisposition::blocked(
            "provider_connectivity.source_credential_ref",
            "a source-level credential pin cannot be represented by the current provider credential pool without changing execution semantics",
        ));
    } else if has_safe_mapping {
        dispositions.push(CompatibilityDisposition::mapped(
            "provider_connectivity.source_credential_ref",
            "the source credential reference resolves to the provider's sole enabled credential; the current runtime represents it through the provider pool",
        ));
    }
}

fn map_current_semantics(manifest: &V1Manifest) -> Result<(), V1ValidationError> {
    for provider in &manifest.modules.provider_connectivity.providers {
        let _ = match provider.provider_api_key_mode {
            super::v1::V1ProviderApiKeyMode::Queue => ProviderApiKeyMode::Queue,
            super::v1::V1ProviderApiKeyMode::Random => ProviderApiKeyMode::Random,
        };
        for source in &provider.sources {
            let _ = match source.profile_type {
                super::v1::V1UpstreamProfileType::Openai => UpstreamProfileType::Openai,
                super::v1::V1UpstreamProfileType::OpenaiCompatible => {
                    UpstreamProfileType::OpenaiCompatible
                }
                super::v1::V1UpstreamProfileType::Gemini => UpstreamProfileType::Gemini,
                super::v1::V1UpstreamProfileType::Vertex => UpstreamProfileType::Vertex,
                super::v1::V1UpstreamProfileType::Anthropic => UpstreamProfileType::Anthropic,
                super::v1::V1UpstreamProfileType::Responses => UpstreamProfileType::Responses,
                super::v1::V1UpstreamProfileType::GeminiOpenai => UpstreamProfileType::GeminiOpenai,
            };
            let _ = match source.reported_cost_profile {
                super::v1::V1ReportedCostProfile::None => ReportedCostProfile::None,
                super::v1::V1ReportedCostProfile::OpenrouterUsageCostUsd => {
                    ReportedCostProfile::OpenrouterUsageCostUsd
                }
            };
        }
    }
    for model in &manifest.modules.physical_model.physical_models {
        let _ = match model.model_kind {
            super::v1::V1ModelKind::Chat => ModelKind::Chat,
            super::v1::V1ModelKind::Embedding => ModelKind::Embedding,
            super::v1::V1ModelKind::Rerank => ModelKind::Rerank,
        };
        let _ = match model.source_selection_mode {
            V1SourceSelectionMode::InheritAll => "INHERIT_ALL",
            V1SourceSelectionMode::Explicit => "EXPLICIT",
        };
        let _ = match model.billing_mode {
            super::v1::V1BillingMode::Free => BillingMode::Free,
            super::v1::V1BillingMode::Metered => BillingMode::Metered,
        };
    }
    for logical in &manifest.modules.logical_model.logical_models {
        let _ = match logical.model_kind {
            super::v1::V1ModelKind::Chat => ModelKind::Chat,
            super::v1::V1ModelKind::Embedding => ModelKind::Embedding,
            super::v1::V1ModelKind::Rerank => ModelKind::Rerank,
        };
    }
    for variant in &manifest.modules.request_patch.variants {
        for rule in &variant.rules {
            let _ = match rule.placement {
                super::v1::V1RequestPatchPlacement::Header => RequestPatchPlacement::Header,
                super::v1::V1RequestPatchPlacement::Query => RequestPatchPlacement::Query,
                super::v1::V1RequestPatchPlacement::Body => RequestPatchPlacement::Body,
            };
            let _ = match rule.operation {
                super::v1::V1RequestPatchOperation::Set => RequestPatchOperation::Set,
                super::v1::V1RequestPatchOperation::Remove => RequestPatchOperation::Remove,
            };
        }
    }
    for card in &manifest.modules.cost_configuration.rate_cards {
        CurrencyCode::parse(&card.currency_code).map_err(|_| V1ValidationError::InvalidDomain)?;
        let _ = match card.model_kind {
            super::v1::V1ModelKind::Chat => ModelKind::Chat,
            super::v1::V1ModelKind::Embedding => ModelKind::Embedding,
            super::v1::V1ModelKind::Rerank => ModelKind::Rerank,
        };
        let _ = match card.state {
            V1RateCardState::Active => CardState::Active,
            V1RateCardState::Archived => CardState::Archived,
        };
        for version in &card.versions {
            let _ = match version.state {
                V1RateVersionState::Draft => VersionState::Draft,
                V1RateVersionState::Published => VersionState::Published,
                V1RateVersionState::Cancelled => VersionState::Cancelled,
            };
            let bands = version.base.iter().chain(version.tiers.iter());
            for band in bands {
                for item in &band.items {
                    item.meter
                        .parse::<UsageMeter>()
                        .map_err(|_| V1ValidationError::InvalidDomain)?;
                }
            }
        }
    }
    for promotion in &manifest.modules.cost_configuration.promotions {
        let _ = match promotion.scope {
            V1PromotionScope::Provider => "PROVIDER",
            V1PromotionScope::Model => "MODEL",
        };
    }
    for key in &manifest.modules.downstream_api_key.api_keys {
        let _ = match key.account_currency {
            super::v1::V1AccountCurrency::Cny => AccountCurrency::Cny,
            super::v1::V1AccountCurrency::Usd => AccountCurrency::Usd,
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::portable_config::v1::{V1Secret, V1SecretCredentialResource};

    fn fixture_manifest() -> V1Manifest {
        serde_json::from_str(include_str!("v1/fixtures/r9_4_v1_manifest.json"))
            .expect("portable config fixture should parse")
    }

    #[test]
    fn source_credential_reference_is_explicitly_mapped_when_pool_equivalence_is_proven() {
        let translation = CurrentVersionTranslator::translate(fixture_manifest())
            .expect("the single-credential fixture should map");
        let disposition = translation
            .dispositions()
            .iter()
            .find(|item| item.field_category == "provider_connectivity.source_credential_ref")
            .expect("source credential mapping should be visible");
        assert_eq!(
            disposition.disposition,
            CompatibilityDispositionKind::Mapped
        );
        assert!(!disposition.message.contains("provider_credential:"));
    }

    #[test]
    fn ambiguous_source_credential_reference_is_explicitly_blocked() {
        let mut manifest = fixture_manifest();
        let provider = &mut manifest.modules.provider_connectivity.providers[0];
        provider.credentials.push(V1SecretCredentialResource {
            credential_ref: "provider_credential:00000002".to_string(),
            description: Some("second credential".to_string()),
            key_prefix: "sk-second".to_string(),
            key_last4: "2222".to_string(),
            secret: V1Secret::new("second-provider-secret"),
            is_enabled: true,
        });

        let translation = CurrentVersionTranslator::translate(manifest)
            .expect("the V1 manifest remains structurally valid");
        let disposition = translation
            .dispositions()
            .iter()
            .find(|item| item.field_category == "provider_connectivity.source_credential_ref")
            .expect("blocked source credential mapping should be visible");
        assert_eq!(
            disposition.disposition,
            CompatibilityDispositionKind::Blocked
        );
    }

    #[test]
    fn portable_resource_debug_redacts_url_and_patch_material() {
        let manifest = fixture_manifest();
        let source = &manifest.modules.provider_connectivity.providers[0].sources[0];
        let rule = &manifest.modules.request_patch.variants[0].rules[0];
        let source_debug = format!("{source:?}");
        let rule_debug = format!("{rule:?}");

        assert!(!source_debug.contains("https://example.test"));
        assert!(!rule_debug.contains("/temperature"));
        assert!(!rule_debug.contains("\"value\":1"));
    }
}
