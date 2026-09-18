use std::collections::{BTreeMap, BTreeSet};

use bincode::{Decode, Encode};
use serde::{Deserialize, Serialize};

use crate::channel::ApiRequestContractId;
use crate::request_patch::{
    RequestPatchSuffixIdentity, RequestPatchSuffixLayerIdentity, RequestPatchSuffixValidationError,
    resolve_request_patch_suffix_reservation, validate_request_patch_suffix,
};

use super::MAX_LOGICAL_MODEL_NAME_BYTES;

pub mod impact;

pub use impact::*;

pub const MAX_LOGICAL_PUBLIC_NAME_BYTES: usize = 193;

#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
    Encode,
    Decode,
    thiserror::Error,
)]
pub enum LogicalPublicNameValidationError {
    #[error("logical public name must not be empty")]
    Empty,
    #[error("logical public name must contain at most {max_bytes} ASCII bytes")]
    TooLong { max_bytes: usize },
    #[error("logical public name must contain only ASCII characters")]
    NonAscii,
    #[error("logical public name must start and end with an ASCII letter or digit")]
    InvalidBoundary,
    #[error("logical public name may contain only ASCII letters, digits, '.', '_' and '-'")]
    InvalidCharacter,
}

pub(super) fn validate_logical_name_with_limit(
    value: &str,
    max_bytes: usize,
) -> Result<(), LogicalPublicNameValidationError> {
    if value.is_empty() {
        return Err(LogicalPublicNameValidationError::Empty);
    }
    if value.len() > max_bytes {
        return Err(LogicalPublicNameValidationError::TooLong { max_bytes });
    }
    if !value.is_ascii() {
        return Err(LogicalPublicNameValidationError::NonAscii);
    }

    let bytes = value.as_bytes();
    if !bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        || !bytes.last().is_some_and(u8::is_ascii_alphanumeric)
    {
        return Err(LogicalPublicNameValidationError::InvalidBoundary);
    }
    if !bytes
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    {
        return Err(LogicalPublicNameValidationError::InvalidCharacter);
    }
    Ok(())
}

pub fn validate_logical_public_name(value: &str) -> Result<(), LogicalPublicNameValidationError> {
    validate_logical_name_with_limit(value, MAX_LOGICAL_PUBLIC_NAME_BYTES)
}

/// Minimal database-independent projection required to rebuild the Registry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogicalPublicNameState {
    pub logical_models: Vec<LogicalPublicNameLogicalState>,
    pub target_models: Vec<LogicalPublicNameTargetState>,
    pub providers: Vec<LogicalPublicNameProviderState>,
    pub patch_variants: Vec<LogicalPublicNamePatchVariantState>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LogicalPublicNameLogicalState {
    pub logical_model_id: i64,
    pub base_name: String,
    pub target_model_id: i64,
    pub deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LogicalPublicNameTargetState {
    pub model_id: i64,
    pub provider_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LogicalPublicNameProviderState {
    pub provider_id: i64,
    pub deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LogicalPublicNamePatchVariantState {
    pub variant_id: i64,
    pub provider_id: i64,
    pub request_contract: ApiRequestContractId,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub enabled: bool,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Encode, Decode,
)]
#[serde(rename_all = "snake_case")]
pub enum LogicalPublicNameProvenanceKind {
    ProviderSuffix,
    ModelSuffix,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Encode, Decode)]
pub struct LogicalPublicNameProvenance {
    pub provider_id: i64,
    pub request_contract: ApiRequestContractId,
    pub variant_id: i64,
    pub kind: LogicalPublicNameProvenanceKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct LogicalPublicNameEntry {
    pub public_name: String,
    pub logical_model_id: i64,
    pub base_name: String,
    pub suffix: Option<String>,
    pub provenance: Vec<LogicalPublicNameProvenance>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct LogicalPublicNameFamily {
    pub logical_model_id: i64,
    pub base_name: String,
    pub provider_id: Option<i64>,
    pub declared_request_contracts: Vec<ApiRequestContractId>,
    pub entries: Vec<LogicalPublicNameEntry>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Encode, Decode,
)]
#[serde(rename_all = "snake_case")]
pub enum LogicalPublicNameDiagnosticKind {
    InvalidBaseName,
    InvalidSuffix,
    InvalidPublicName,
    PublicNameConflict,
    MissingTargetModel,
    MissingProvider,
    InvalidPatchScope,
    DuplicatePatchScope,
}

/// Stable, structured identity used by transaction monotonic-repair checks.
/// Every field participates in ordering and equality; empty vectors are explicit.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Encode, Decode)]
pub struct LogicalPublicNameDiagnosticKey {
    pub kind: LogicalPublicNameDiagnosticKind,
    pub public_name: Option<String>,
    pub logical_model_ids: Vec<i64>,
    pub suffixes: Vec<Option<String>>,
    pub provider_ids: Vec<i64>,
    pub variant_ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LogicalPublicNameDiagnosticReason {
    InvalidName {
        violation: LogicalPublicNameValidationError,
    },
    InvalidSuffix {
        violation: RequestPatchSuffixValidationError,
    },
    MissingTargetModel {
        target_model_id: i64,
    },
    MissingProvider {
        provider_id: i64,
        deleted: bool,
    },
    InvalidPatchScope {
        variant_id: i64,
    },
    DuplicatePatchScope {
        provider_id: i64,
        request_contract: ApiRequestContractId,
        model_id: Option<i64>,
        suffix: Option<String>,
    },
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct LogicalPublicNameDiagnostic {
    pub key: LogicalPublicNameDiagnosticKey,
    pub reason: LogicalPublicNameDiagnosticReason,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, Encode, Decode)]
pub struct LogicalPublicNameRegistry {
    pub families: Vec<LogicalPublicNameFamily>,
    pub entries: Vec<LogicalPublicNameEntry>,
    pub diagnostics: Vec<LogicalPublicNameDiagnostic>,
}

impl LogicalPublicNameRegistry {
    pub fn build(state: &LogicalPublicNameState) -> Self {
        build_logical_public_name_registry(state)
    }

    pub fn is_trusted(&self) -> bool {
        self.diagnostics.is_empty()
    }

    pub fn trusted_entries(
        &self,
    ) -> Result<&[LogicalPublicNameEntry], &[LogicalPublicNameDiagnostic]> {
        if self.is_trusted() {
            Ok(&self.entries)
        } else {
            Err(&self.diagnostics)
        }
    }

    pub fn find_trusted(
        &self,
        public_name: &str,
    ) -> Result<Option<&LogicalPublicNameEntry>, &[LogicalPublicNameDiagnostic]> {
        let entries = self.trusted_entries()?;
        Ok(entries
            .binary_search_by(|entry| entry.public_name.as_str().cmp(public_name))
            .ok()
            .map(|index| &entries[index]))
    }

    pub fn diagnostic_keys(&self) -> BTreeSet<LogicalPublicNameDiagnosticKey> {
        self.diagnostics
            .iter()
            .map(|diagnostic| diagnostic.key.clone())
            .collect()
    }
}

fn entry_order(
    left: &LogicalPublicNameEntry,
    right: &LogicalPublicNameEntry,
) -> std::cmp::Ordering {
    left.public_name
        .cmp(&right.public_name)
        .then_with(|| left.logical_model_id.cmp(&right.logical_model_id))
        .then_with(|| left.suffix.cmp(&right.suffix))
}

fn insert_diagnostic(
    diagnostics: &mut BTreeMap<LogicalPublicNameDiagnosticKey, LogicalPublicNameDiagnostic>,
    diagnostic: LogicalPublicNameDiagnostic,
) {
    diagnostics
        .entry(diagnostic.key.clone())
        .or_insert(diagnostic);
}

fn select_variant<'a>(
    variants: &'a [LogicalPublicNamePatchVariantState],
    provider_id: i64,
    request_contract: ApiRequestContractId,
    model_id: Option<i64>,
    suffix: &str,
) -> Option<&'a LogicalPublicNamePatchVariantState> {
    variants
        .iter()
        .filter(|variant| {
            variant.provider_id == provider_id
                && variant.request_contract == request_contract
                && variant.model_id == model_id
                && variant.suffix.as_deref() == Some(suffix)
        })
        .min_by_key(|variant| (variant.variant_id, variant.enabled))
}

fn layer_identity(
    variant: Option<&LogicalPublicNamePatchVariantState>,
) -> Option<RequestPatchSuffixLayerIdentity> {
    variant.map(|variant| RequestPatchSuffixLayerIdentity {
        variant_id: variant.variant_id,
        enabled: variant.enabled,
    })
}

fn diagnostic_key(
    kind: LogicalPublicNameDiagnosticKind,
    public_name: Option<String>,
    logical_model_ids: impl IntoIterator<Item = i64>,
    suffixes: impl IntoIterator<Item = Option<String>>,
    provider_ids: impl IntoIterator<Item = i64>,
    variant_ids: impl IntoIterator<Item = i64>,
) -> LogicalPublicNameDiagnosticKey {
    let mut logical_model_ids = logical_model_ids.into_iter().collect::<Vec<_>>();
    let mut suffixes = suffixes.into_iter().collect::<Vec<_>>();
    let mut provider_ids = provider_ids.into_iter().collect::<Vec<_>>();
    let mut variant_ids = variant_ids.into_iter().collect::<Vec<_>>();
    logical_model_ids.sort_unstable();
    logical_model_ids.dedup();
    suffixes.sort();
    suffixes.dedup();
    provider_ids.sort_unstable();
    provider_ids.dedup();
    variant_ids.sort_unstable();
    variant_ids.dedup();
    LogicalPublicNameDiagnosticKey {
        kind,
        public_name,
        logical_model_ids,
        suffixes,
        provider_ids,
        variant_ids,
    }
}

pub fn build_logical_public_name_registry(
    state: &LogicalPublicNameState,
) -> LogicalPublicNameRegistry {
    let mut targets = state.target_models.iter().collect::<Vec<_>>();
    targets.sort();
    let targets = targets
        .into_iter()
        .fold(BTreeMap::new(), |mut by_id, target| {
            by_id.entry(target.model_id).or_insert(target);
            by_id
        });

    let mut providers = state.providers.iter().collect::<Vec<_>>();
    providers.sort();
    let providers = providers
        .into_iter()
        .fold(BTreeMap::new(), |mut by_id, provider| {
            by_id.entry(provider.provider_id).or_insert(provider);
            by_id
        });

    let mut variants = state.patch_variants.clone();
    variants.sort();

    let mut logical_models = state.logical_models.iter().collect::<Vec<_>>();
    logical_models.sort();
    let logical_models = logical_models
        .into_iter()
        .fold(BTreeMap::new(), |mut by_id, logical| {
            by_id.entry(logical.logical_model_id).or_insert(logical);
            by_id
        });

    let mut families = Vec::new();
    let mut diagnostics = BTreeMap::new();

    for logical in logical_models.values().filter(|logical| !logical.deleted) {
        let mut family = LogicalPublicNameFamily {
            logical_model_id: logical.logical_model_id,
            base_name: logical.base_name.clone(),
            provider_id: None,
            declared_request_contracts: Vec::new(),
            entries: Vec::new(),
        };

        if let Err(violation) =
            validate_logical_name_with_limit(&logical.base_name, MAX_LOGICAL_MODEL_NAME_BYTES)
        {
            let key = diagnostic_key(
                LogicalPublicNameDiagnosticKind::InvalidBaseName,
                Some(logical.base_name.clone()),
                [logical.logical_model_id],
                [None],
                [],
                [],
            );
            insert_diagnostic(
                &mut diagnostics,
                LogicalPublicNameDiagnostic {
                    key,
                    reason: LogicalPublicNameDiagnosticReason::InvalidName { violation },
                },
            );
            families.push(family);
            continue;
        }

        family.entries.push(LogicalPublicNameEntry {
            public_name: logical.base_name.clone(),
            logical_model_id: logical.logical_model_id,
            base_name: logical.base_name.clone(),
            suffix: None,
            provenance: Vec::new(),
        });

        let Some(target) = targets.get(&logical.target_model_id).copied() else {
            let key = diagnostic_key(
                LogicalPublicNameDiagnosticKind::MissingTargetModel,
                Some(logical.base_name.clone()),
                [logical.logical_model_id],
                [],
                [],
                [],
            );
            insert_diagnostic(
                &mut diagnostics,
                LogicalPublicNameDiagnostic {
                    key,
                    reason: LogicalPublicNameDiagnosticReason::MissingTargetModel {
                        target_model_id: logical.target_model_id,
                    },
                },
            );
            families.push(family);
            continue;
        };

        family.provider_id = Some(target.provider_id);
        let provider = providers.get(&target.provider_id).copied();
        if provider.is_none_or(|provider| provider.deleted) {
            insert_diagnostic(
                &mut diagnostics,
                LogicalPublicNameDiagnostic {
                    key: diagnostic_key(
                        LogicalPublicNameDiagnosticKind::MissingProvider,
                        Some(logical.base_name.clone()),
                        [logical.logical_model_id],
                        [],
                        [target.provider_id],
                        [],
                    ),
                    reason: LogicalPublicNameDiagnosticReason::MissingProvider {
                        provider_id: target.provider_id,
                        deleted: provider.is_some_and(|provider| provider.deleted),
                    },
                },
            );
            families.push(family);
            continue;
        }
        let relevant = variants
            .iter()
            .filter(|variant| {
                (variant.provider_id == target.provider_id && variant.model_id.is_none())
                    || variant.model_id == Some(target.model_id)
            })
            .collect::<Vec<_>>();
        let mut scopes =
            BTreeMap::<(ApiRequestContractId, Option<i64>, Option<&str>), Vec<i64>>::new();
        for variant in &relevant {
            if variant.variant_id <= 0
                || !variant.request_contract.accepts_patch()
                || variant.provider_id != target.provider_id
            {
                insert_diagnostic(
                    &mut diagnostics,
                    LogicalPublicNameDiagnostic {
                        key: diagnostic_key(
                            LogicalPublicNameDiagnosticKind::InvalidPatchScope,
                            Some(logical.base_name.clone()),
                            [logical.logical_model_id],
                            [variant.suffix.clone()],
                            [target.provider_id],
                            [variant.variant_id],
                        ),
                        reason: LogicalPublicNameDiagnosticReason::InvalidPatchScope {
                            variant_id: variant.variant_id,
                        },
                    },
                );
                continue;
            }
            scopes
                .entry((
                    variant.request_contract,
                    variant.model_id,
                    variant.suffix.as_deref(),
                ))
                .or_default()
                .push(variant.variant_id);
        }
        for ((request_contract, model_id, suffix), ids) in
            scopes.iter().filter(|(_, ids)| ids.len() > 1)
        {
            insert_diagnostic(
                &mut diagnostics,
                LogicalPublicNameDiagnostic {
                    key: diagnostic_key(
                        LogicalPublicNameDiagnosticKind::DuplicatePatchScope,
                        Some(logical.base_name.clone()),
                        [logical.logical_model_id],
                        [suffix.map(str::to_owned)],
                        [target.provider_id],
                        ids.iter().copied(),
                    ),
                    reason: LogicalPublicNameDiagnosticReason::DuplicatePatchScope {
                        provider_id: target.provider_id,
                        request_contract: *request_contract,
                        model_id: *model_id,
                        suffix: suffix.map(str::to_owned),
                    },
                },
            );
        }
        let contracts = relevant
            .iter()
            .filter(|v| v.request_contract.accepts_patch())
            .map(|v| v.request_contract)
            .collect::<BTreeSet<_>>();
        family.declared_request_contracts = contracts.iter().copied().collect();

        let mut derived =
            BTreeMap::<String, (String, BTreeSet<LogicalPublicNameProvenance>)>::new();
        let provider_id = target.provider_id;
        for request_contract in contracts {
            let suffixes = variants
                .iter()
                .filter(|variant| {
                    variant.provider_id == provider_id
                        && variant.request_contract == request_contract
                        && (variant.model_id.is_none() || variant.model_id == Some(target.model_id))
                })
                .filter_map(|variant| variant.suffix.clone())
                .collect::<BTreeSet<_>>();

            for suffix in suffixes {
                let source_variant =
                    select_variant(&variants, provider_id, request_contract, None, &suffix);
                let model_variant = select_variant(
                    &variants,
                    provider_id,
                    request_contract,
                    Some(target.model_id),
                    &suffix,
                );
                let identity = resolve_request_patch_suffix_reservation(
                    layer_identity(source_variant),
                    layer_identity(model_variant),
                );
                let (variant_id, kind) = match identity {
                    RequestPatchSuffixIdentity::Provider { variant_id } => {
                        (variant_id, LogicalPublicNameProvenanceKind::ProviderSuffix)
                    }
                    RequestPatchSuffixIdentity::Model { variant_id }
                    | RequestPatchSuffixIdentity::ModelTombstone { variant_id } => {
                        (variant_id, LogicalPublicNameProvenanceKind::ModelSuffix)
                    }
                    RequestPatchSuffixIdentity::Absent => continue,
                };

                let public_name = format!("{}-{suffix}", logical.base_name);
                if let Err(violation) = validate_request_patch_suffix(&suffix) {
                    let key = diagnostic_key(
                        LogicalPublicNameDiagnosticKind::InvalidSuffix,
                        Some(public_name),
                        [logical.logical_model_id],
                        [Some(suffix.clone())],
                        [provider_id],
                        [variant_id],
                    );
                    insert_diagnostic(
                        &mut diagnostics,
                        LogicalPublicNameDiagnostic {
                            key,
                            reason: LogicalPublicNameDiagnosticReason::InvalidSuffix { violation },
                        },
                    );
                    continue;
                }
                if let Err(violation) = validate_logical_public_name(&public_name) {
                    let key = diagnostic_key(
                        LogicalPublicNameDiagnosticKind::InvalidPublicName,
                        Some(public_name),
                        [logical.logical_model_id],
                        [Some(suffix.clone())],
                        [provider_id],
                        [variant_id],
                    );
                    insert_diagnostic(
                        &mut diagnostics,
                        LogicalPublicNameDiagnostic {
                            key,
                            reason: LogicalPublicNameDiagnosticReason::InvalidName { violation },
                        },
                    );
                    continue;
                }

                derived
                    .entry(public_name)
                    .or_insert_with(|| (suffix, BTreeSet::new()))
                    .1
                    .insert(LogicalPublicNameProvenance {
                        provider_id,
                        request_contract,
                        variant_id,
                        kind,
                    });
            }
        }

        family.entries.extend(
            derived.into_iter().map(
                |(public_name, (suffix, provenance))| LogicalPublicNameEntry {
                    public_name,
                    logical_model_id: logical.logical_model_id,
                    base_name: logical.base_name.clone(),
                    suffix: Some(suffix),
                    provenance: provenance.into_iter().collect(),
                },
            ),
        );
        family.entries.sort_by(entry_order);
        families.push(family);
    }

    families.sort_by(|left, right| {
        left.logical_model_id
            .cmp(&right.logical_model_id)
            .then_with(|| left.base_name.cmp(&right.base_name))
    });
    let mut entries = families
        .iter()
        .flat_map(|family| family.entries.iter().cloned())
        .collect::<Vec<_>>();
    entries.sort_by(entry_order);

    for (public_name, conflicting_entries) in entries.iter().fold(
        BTreeMap::<String, Vec<&LogicalPublicNameEntry>>::new(),
        |mut by_name, entry| {
            by_name
                .entry(entry.public_name.clone())
                .or_default()
                .push(entry);
            by_name
        },
    ) {
        let logical_model_ids = conflicting_entries
            .iter()
            .map(|entry| entry.logical_model_id)
            .collect::<BTreeSet<_>>();
        if logical_model_ids.len() < 2 {
            continue;
        }
        let suffixes = conflicting_entries
            .iter()
            .map(|entry| entry.suffix.clone())
            .collect::<Vec<_>>();
        let provider_ids = conflicting_entries
            .iter()
            .flat_map(|entry| entry.provenance.iter().map(|item| item.provider_id))
            .collect::<Vec<_>>();
        let variant_ids = conflicting_entries
            .iter()
            .flat_map(|entry| entry.provenance.iter().map(|item| item.variant_id))
            .collect::<Vec<_>>();
        let key = diagnostic_key(
            LogicalPublicNameDiagnosticKind::PublicNameConflict,
            Some(public_name),
            logical_model_ids,
            suffixes,
            provider_ids,
            variant_ids,
        );
        insert_diagnostic(
            &mut diagnostics,
            LogicalPublicNameDiagnostic {
                key,
                reason: LogicalPublicNameDiagnosticReason::Conflict,
            },
        );
    }

    LogicalPublicNameRegistry {
        families,
        entries,
        diagnostics: diagnostics.into_values().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actual_config_switch_preserves_patch_and_reservation_while_execution_changes() {
        use crate::channel::{ChannelConfig, ChannelType, KnownApiRootConfig};
        use crate::enums::{RequestPatchOperation, RequestPatchPlacement};
        use crate::request_patch::{
            CatalogRequestPatchRule, CatalogRequestPatchVariant, RequestPatchApplicability,
            evaluate_request_patch_variants_for_channel,
        };
        let patches = [CatalogRequestPatchVariant {
            id: 3,
            version_id: 30,
            provider_id: 7,
            request_contract: ApiRequestContractId::ChatCompletions,
            model_id: None,
            suffix: Some("biased".into()),
            enabled: true,
            expose_in_models: true,
            rules: vec![CatalogRequestPatchRule {
                variant_id: 3,
                version_id: 30,
                ordinal: 1,
                placement: RequestPatchPlacement::Body,
                target: "/logit_bias".into(),
                operation: RequestPatchOperation::Set,
                value_json: Some("{\"42\":5}".into()),
                description: Some("keep original rule".into()),
                created_at: 1,
                updated_at: 1,
            }],
        }];
        let state = LogicalPublicNameState {
            logical_models: vec![logical(1, "chat", 10), logical(2, "chat-biased", 20)],
            target_models: vec![target(10, 7), target(20, 8)],
            providers: vec![provider(7), provider(8)],
            patch_variants: vec![variant(3, 7, None, "biased", true)],
        };
        let before = LogicalPublicNameRegistry::build(&state);
        assert!(!before.is_trusted()); // Another logical base cannot claim the reservation.
        let bytes = serde_json::to_vec(&patches).unwrap();
        let mut config = ChannelConfig::Openai(KnownApiRootConfig::default());
        for (channel, expected) in [
            (
                ChannelType::Anthropic,
                RequestPatchApplicability::UnsupportedRequestContract,
            ),
            (ChannelType::Gemini, RequestPatchApplicability::InvalidRules),
            (ChannelType::Openai, RequestPatchApplicability::Applicable),
        ] {
            config = config.plan_type_switch(channel, None).unwrap().config;
            let evaluation = evaluate_request_patch_variants_for_channel(
                &patches,
                7,
                config.channel_type(),
                ApiRequestContractId::ChatCompletions,
                Some(10),
                Some("biased"),
            );
            assert_eq!(evaluation.applicability, expected);
            assert_eq!(
                evaluation.executable,
                expected == RequestPatchApplicability::Applicable
            );
            assert!(patches[0].enabled);
            assert_eq!(serde_json::to_vec(&patches).unwrap(), bytes);
            assert_eq!(LogicalPublicNameRegistry::build(&state), before);
        }
    }

    #[test]
    fn disabled_and_inapplicable_suffixes_cannot_be_reclaimed_by_another_logical_base() {
        let state = LogicalPublicNameState {
            logical_models: vec![logical(1, "chat", 10), logical(2, "chat-fast", 20)],
            target_models: vec![target(10, 7), target(20, 8)],
            providers: vec![provider(7), provider(8)],
            patch_variants: vec![variant(1, 7, None, "fast", false)],
        };
        let registry = LogicalPublicNameRegistry::build(&state);
        assert!(!registry.is_trusted());
        assert!(
            registry
                .diagnostics
                .iter()
                .any(|d| d.key.kind == LogicalPublicNameDiagnosticKind::PublicNameConflict)
        );
        let original = state.clone();
        for channel in crate::channel::ChannelType::ALL {
            // Channel support affects execution, never reservation inputs.
            let _ = crate::request_patch::request_patch_contract_applicability(
                channel,
                ApiRequestContractId::ChatCompletions,
            );
            assert_eq!(LogicalPublicNameRegistry::build(&state), registry);
        }
        assert_eq!(state, original);
        let mut deleted = state;
        deleted.patch_variants.clear();
        assert!(LogicalPublicNameRegistry::build(&deleted).is_trusted());
    }

    #[test]
    fn duplicate_patch_scope_and_utility_contract_make_registry_untrusted() {
        let mut state = LogicalPublicNameState {
            logical_models: vec![logical(1, "chat", 10)],
            target_models: vec![target(10, 7)],
            providers: vec![provider(7)],
            patch_variants: vec![
                variant(1, 7, None, "fast", true),
                variant(2, 7, None, "fast", false),
            ],
        };
        let registry = LogicalPublicNameRegistry::build(&state);
        assert!(
            registry
                .diagnostics
                .iter()
                .any(|d| d.key.kind == LogicalPublicNameDiagnosticKind::DuplicatePatchScope)
        );
        state.patch_variants.truncate(1);
        state.patch_variants[0].request_contract = ApiRequestContractId::OpenaiEmbeddings;
        assert!(
            LogicalPublicNameRegistry::build(&state)
                .diagnostics
                .iter()
                .any(|d| d.key.kind == LogicalPublicNameDiagnosticKind::InvalidPatchScope)
        );
        state.patch_variants.clear();
        state.providers.clear();
        assert!(
            LogicalPublicNameRegistry::build(&state)
                .diagnostics
                .iter()
                .any(|d| d.key.kind == LogicalPublicNameDiagnosticKind::MissingProvider)
        );
    }

    fn logical(id: i64, base_name: &str, target_model_id: i64) -> LogicalPublicNameLogicalState {
        LogicalPublicNameLogicalState {
            logical_model_id: id,
            base_name: base_name.to_string(),
            target_model_id,
            deleted: false,
        }
    }

    #[test]
    fn foreign_provider_model_patch_is_diagnosed_not_silently_filtered() {
        let state = LogicalPublicNameState {
            logical_models: vec![logical(1, "chat", 10)],
            target_models: vec![target(10, 7)],
            providers: vec![provider(7), provider(8)],
            patch_variants: vec![variant(1, 8, Some(10), "fast", true)],
        };
        let registry = LogicalPublicNameRegistry::build(&state);
        assert!(!registry.is_trusted());
        assert!(
            registry
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.key.kind
                    == LogicalPublicNameDiagnosticKind::InvalidPatchScope
                    && diagnostic.key.variant_ids == vec![1]
                    && diagnostic.key.logical_model_ids == vec![1])
        );
    }

    fn target(model_id: i64, provider_id: i64) -> LogicalPublicNameTargetState {
        LogicalPublicNameTargetState {
            model_id,
            provider_id,
        }
    }
    fn provider(provider_id: i64) -> LogicalPublicNameProviderState {
        LogicalPublicNameProviderState {
            provider_id,
            deleted: false,
        }
    }

    fn variant(
        variant_id: i64,
        provider_id: i64,
        model_id: Option<i64>,
        suffix: &str,
        enabled: bool,
    ) -> LogicalPublicNamePatchVariantState {
        LogicalPublicNamePatchVariantState {
            variant_id,
            provider_id,
            request_contract: ApiRequestContractId::ChatCompletions,
            model_id,
            suffix: Some(suffix.to_string()),
            enabled,
        }
    }

    #[test]
    fn r53_public_name_validators_enforce_64_and_193_byte_boundaries() {
        assert!(validate_request_patch_suffix(&"a".repeat(64)).is_ok());
        assert_eq!(
            validate_request_patch_suffix(&"a".repeat(65)),
            Err(RequestPatchSuffixValidationError::TooLong)
        );

        let maximum = format!("{}-{}", "a".repeat(128), "b".repeat(64));
        assert_eq!(maximum.len(), MAX_LOGICAL_PUBLIC_NAME_BYTES);
        assert!(validate_logical_public_name(&maximum).is_ok());
        assert_eq!(
            validate_logical_public_name(&format!("{maximum}b")),
            Err(LogicalPublicNameValidationError::TooLong {
                max_bytes: MAX_LOGICAL_PUBLIC_NAME_BYTES,
            })
        );
    }

    #[test]
    fn channel_contract_suffix_union_preserves_disabled_reservations_and_provenance() {
        let mut responses = variant(1002, 7, Some(10), "fast", false);
        responses.request_contract = ApiRequestContractId::Responses;
        let state = LogicalPublicNameState {
            logical_models: vec![logical(1, "Chat", 10)],
            target_models: vec![target(10, 7)],
            providers: vec![provider(7)],
            patch_variants: vec![variant(1001, 7, None, "fast", false), responses],
        };
        let registry = LogicalPublicNameRegistry::build(&state);
        assert!(registry.is_trusted(), "{:?}", registry.diagnostics);
        assert_eq!(registry.families[0].provider_id, Some(7));
        assert_eq!(
            registry.families[0].declared_request_contracts,
            vec![
                ApiRequestContractId::ChatCompletions,
                ApiRequestContractId::Responses
            ]
        );
        let derived = registry.find_trusted("Chat-fast").unwrap().unwrap();
        assert_eq!(derived.provenance.len(), 2);
        assert_eq!(
            derived.provenance[0].kind,
            LogicalPublicNameProvenanceKind::ProviderSuffix
        );
        assert_eq!(
            derived.provenance[1].kind,
            LogicalPublicNameProvenanceKind::ModelSuffix
        );
        assert_eq!(
            registry
                .entries
                .iter()
                .filter(|e| e.public_name == "Chat-fast")
                .count(),
            1
        );
        assert!(registry.find_trusted("chat-fast").unwrap().is_none());
    }

    #[test]
    fn model_tombstone_reserves_name_and_other_instance_never_contributes() {
        let state = LogicalPublicNameState {
            logical_models: vec![logical(1, "chat", 10)],
            target_models: vec![target(10, 7)],
            providers: vec![provider(7), provider(8)],
            patch_variants: vec![
                variant(1, 7, None, "provider-only", false),
                variant(2, 7, None, "masked", true),
                variant(3, 7, Some(10), "masked", false),
                variant(4, 8, None, "other-instance", true),
            ],
        };
        let registry = LogicalPublicNameRegistry::build(&state);
        assert!(registry.is_trusted());
        assert!(
            registry
                .find_trusted("chat-provider-only")
                .unwrap()
                .is_some()
        );
        let masked = registry.find_trusted("chat-masked").unwrap().unwrap();
        assert_eq!(masked.provenance[0].variant_id, 3);
        assert_eq!(
            masked.provenance[0].kind,
            LogicalPublicNameProvenanceKind::ModelSuffix
        );
        assert!(
            registry
                .find_trusted("chat-other-instance")
                .unwrap()
                .is_none()
        );
        let mut deleted = state.clone();
        deleted
            .patch_variants
            .retain(|v| v.suffix.as_deref() != Some("masked"));
        assert!(
            LogicalPublicNameRegistry::build(&deleted)
                .find_trusted("chat-masked")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn r53_public_name_conflicts_cover_base_and_derived_without_case_folding() {
        let state = LogicalPublicNameState {
            logical_models: vec![
                logical(1, "alpha", 10),
                logical(2, "alpha-fast", 20),
                logical(3, "Alpha-fast", 30),
                logical(4, "alpha", 40),
                logical(5, "alpha-fast-x", 50),
            ],
            target_models: vec![
                target(10, 7),
                target(20, 7),
                target(30, 7),
                target(40, 7),
                target(50, 7),
            ],
            providers: vec![provider(7)],
            patch_variants: vec![
                variant(1, 7, Some(10), "fast", true),
                variant(2, 7, Some(20), "x", true),
                variant(3, 7, Some(10), "fast-x", true),
            ],
            ..LogicalPublicNameState::default()
        };

        let registry = LogicalPublicNameRegistry::build(&state);
        let conflicts = registry
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                diagnostic.key.kind == LogicalPublicNameDiagnosticKind::PublicNameConflict
            })
            .collect::<Vec<_>>();
        assert_eq!(conflicts.len(), 3);
        assert_eq!(
            conflicts
                .iter()
                .map(|diagnostic| diagnostic.key.public_name.as_deref().unwrap())
                .collect::<Vec<_>>(),
            vec!["alpha", "alpha-fast", "alpha-fast-x"]
        );
        assert!(
            registry
                .entries
                .iter()
                .any(|entry| entry.public_name == "Alpha-fast")
        );
        assert!(registry.find_trusted("alpha").is_err());
    }

    #[test]
    fn r53_public_name_only_reserved_invalid_suffixes_produce_stable_typed_diagnostics() {
        let too_long = "x".repeat(65);
        let state = LogicalPublicNameState {
            logical_models: vec![logical(1, "chat", 10)],
            target_models: vec![target(10, 7)],
            providers: vec![provider(7)],
            patch_variants: vec![
                variant(1, 7, None, &too_long, true),
                variant(2, 7, Some(10), &too_long, false),
                variant(3, 7, None, "UPPER", false),
                variant(4, 7, Some(10), "bad_suffix", true),
            ],
            ..LogicalPublicNameState::default()
        };

        let registry = LogicalPublicNameRegistry::build(&state);
        assert_eq!(registry.diagnostics.len(), 3);
        let diagnostic = registry
            .diagnostics
            .iter()
            .find(|d| d.key.public_name.as_deref() == Some("chat-bad_suffix"))
            .unwrap();
        assert_eq!(
            diagnostic.key.kind,
            LogicalPublicNameDiagnosticKind::InvalidSuffix
        );
        assert_eq!(
            diagnostic.key.public_name.as_deref(),
            Some("chat-bad_suffix")
        );
        assert_eq!(diagnostic.key.logical_model_ids, vec![1]);
        assert_eq!(
            diagnostic.key.suffixes,
            vec![Some("bad_suffix".to_string())]
        );
        assert_eq!(diagnostic.key.provider_ids, vec![7]);
        assert_eq!(diagnostic.key.variant_ids, vec![4]);
        assert_eq!(
            diagnostic.reason,
            LogicalPublicNameDiagnosticReason::InvalidSuffix {
                violation: RequestPatchSuffixValidationError::InvalidFormat,
            }
        );

        let reversed = LogicalPublicNameState {
            logical_models: state.logical_models.into_iter().rev().collect(),
            target_models: state.target_models.into_iter().rev().collect(),
            providers: state.providers.into_iter().rev().collect(),
            patch_variants: state.patch_variants.into_iter().rev().collect(),
        };
        assert_eq!(registry, LogicalPublicNameRegistry::build(&reversed));
    }
}
