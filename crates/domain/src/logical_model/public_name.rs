use std::collections::{BTreeMap, BTreeSet};

use bincode::{Decode, Encode};
use serde::{Deserialize, Serialize};

use crate::{
    model::{EXPLICIT_MODE, INHERIT_ALL_MODE},
    request_patch::{
        RequestPatchSuffixIdentity, RequestPatchSuffixLayerIdentity,
        RequestPatchSuffixValidationError, resolve_request_patch_suffix_identity,
        validate_request_patch_suffix,
    },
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
    pub sources: Vec<LogicalPublicNameSourceState>,
    pub bindings: Vec<LogicalPublicNameBindingState>,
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
    pub source_selection_mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LogicalPublicNameSourceState {
    pub source_id: i64,
    pub provider_id: i64,
    pub enabled: bool,
    pub deleted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LogicalPublicNameBindingState {
    pub model_id: i64,
    pub source_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LogicalPublicNamePatchVariantState {
    pub variant_id: i64,
    pub source_id: i64,
    pub model_id: Option<i64>,
    pub suffix: Option<String>,
    pub enabled: bool,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Encode, Decode,
)]
#[serde(rename_all = "snake_case")]
pub enum LogicalPublicNameProvenanceKind {
    SourceSuffix,
    ModelSuffix,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Encode, Decode)]
pub struct LogicalPublicNameProvenance {
    pub source_id: i64,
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
    pub declared_source_ids: Vec<i64>,
    pub entries: Vec<LogicalPublicNameEntry>,
}

#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Encode, Decode,
)]
#[serde(rename_all = "snake_case")]
pub enum LogicalPublicNameDiagnosticKind {
    InvalidBaseName,
    InvalidSourceSelectionMode,
    InvalidSuffix,
    InvalidPublicName,
    PublicNameConflict,
    MissingTargetModel,
    MissingDeclaredSource,
    InvalidSourceBinding,
}

/// Stable, structured identity used by transaction monotonic-repair checks.
/// Every field participates in ordering and equality; empty vectors are explicit.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Encode, Decode)]
pub struct LogicalPublicNameDiagnosticKey {
    pub kind: LogicalPublicNameDiagnosticKind,
    pub public_name: Option<String>,
    pub logical_model_ids: Vec<i64>,
    pub suffixes: Vec<Option<String>>,
    pub source_ids: Vec<i64>,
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
    InvalidSourceSelectionMode {
        source_selection_mode: String,
    },
    MissingTargetModel {
        target_model_id: i64,
    },
    MissingDeclaredSource {
        source_id: i64,
        deleted: bool,
    },
    InvalidSourceBinding {
        model_id: i64,
        source_id: i64,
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
    source_id: i64,
    model_id: Option<i64>,
    suffix: &str,
) -> Option<&'a LogicalPublicNamePatchVariantState> {
    variants
        .iter()
        .filter(|variant| {
            variant.source_id == source_id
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
    source_ids: impl IntoIterator<Item = i64>,
    variant_ids: impl IntoIterator<Item = i64>,
) -> LogicalPublicNameDiagnosticKey {
    let mut logical_model_ids = logical_model_ids.into_iter().collect::<Vec<_>>();
    let mut suffixes = suffixes.into_iter().collect::<Vec<_>>();
    let mut source_ids = source_ids.into_iter().collect::<Vec<_>>();
    let mut variant_ids = variant_ids.into_iter().collect::<Vec<_>>();
    logical_model_ids.sort_unstable();
    logical_model_ids.dedup();
    suffixes.sort();
    suffixes.dedup();
    source_ids.sort_unstable();
    source_ids.dedup();
    variant_ids.sort_unstable();
    variant_ids.dedup();
    LogicalPublicNameDiagnosticKey {
        kind,
        public_name,
        logical_model_ids,
        suffixes,
        source_ids,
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

    let mut sources = state.sources.iter().collect::<Vec<_>>();
    sources.sort();
    let sources = sources
        .into_iter()
        .fold(BTreeMap::new(), |mut by_id, source| {
            by_id.entry(source.source_id).or_insert(source);
            by_id
        });
    let bindings = state.bindings.iter().cloned().collect::<BTreeSet<_>>();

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
            declared_source_ids: Vec::new(),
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

        let declared_source_ids = match target.source_selection_mode.as_str() {
            INHERIT_ALL_MODE => {
                for binding in bindings
                    .iter()
                    .filter(|binding| binding.model_id == target.model_id)
                {
                    let key = diagnostic_key(
                        LogicalPublicNameDiagnosticKind::InvalidSourceBinding,
                        Some(logical.base_name.clone()),
                        [logical.logical_model_id],
                        [],
                        [binding.source_id],
                        [],
                    );
                    insert_diagnostic(
                        &mut diagnostics,
                        LogicalPublicNameDiagnostic {
                            key,
                            reason: LogicalPublicNameDiagnosticReason::InvalidSourceBinding {
                                model_id: target.model_id,
                                source_id: binding.source_id,
                            },
                        },
                    );
                }
                sources
                    .values()
                    .filter(|source| source.provider_id == target.provider_id && !source.deleted)
                    .map(|source| source.source_id)
                    .collect::<BTreeSet<_>>()
            }
            EXPLICIT_MODE => {
                let mut declared = BTreeSet::new();
                for binding in bindings
                    .iter()
                    .filter(|binding| binding.model_id == target.model_id)
                {
                    match sources.get(&binding.source_id) {
                        Some(source) if source.deleted => {
                            let key = diagnostic_key(
                                LogicalPublicNameDiagnosticKind::MissingDeclaredSource,
                                Some(logical.base_name.clone()),
                                [logical.logical_model_id],
                                [],
                                [binding.source_id],
                                [],
                            );
                            insert_diagnostic(
                                &mut diagnostics,
                                LogicalPublicNameDiagnostic {
                                    key,
                                    reason:
                                        LogicalPublicNameDiagnosticReason::MissingDeclaredSource {
                                            source_id: binding.source_id,
                                            deleted: true,
                                        },
                                },
                            );
                        }
                        Some(source) if source.provider_id != target.provider_id => {
                            let key = diagnostic_key(
                                LogicalPublicNameDiagnosticKind::InvalidSourceBinding,
                                Some(logical.base_name.clone()),
                                [logical.logical_model_id],
                                [],
                                [binding.source_id],
                                [],
                            );
                            insert_diagnostic(
                                &mut diagnostics,
                                LogicalPublicNameDiagnostic {
                                    key,
                                    reason:
                                        LogicalPublicNameDiagnosticReason::InvalidSourceBinding {
                                            model_id: target.model_id,
                                            source_id: binding.source_id,
                                        },
                                },
                            );
                        }
                        Some(source) => {
                            declared.insert(source.source_id);
                        }
                        None => {
                            let key = diagnostic_key(
                                LogicalPublicNameDiagnosticKind::MissingDeclaredSource,
                                Some(logical.base_name.clone()),
                                [logical.logical_model_id],
                                [],
                                [binding.source_id],
                                [],
                            );
                            insert_diagnostic(
                                &mut diagnostics,
                                LogicalPublicNameDiagnostic {
                                    key,
                                    reason:
                                        LogicalPublicNameDiagnosticReason::MissingDeclaredSource {
                                            source_id: binding.source_id,
                                            deleted: false,
                                        },
                                },
                            );
                        }
                    }
                }
                declared
            }
            _ => {
                let key = diagnostic_key(
                    LogicalPublicNameDiagnosticKind::InvalidSourceSelectionMode,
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
                        reason: LogicalPublicNameDiagnosticReason::InvalidSourceSelectionMode {
                            source_selection_mode: target.source_selection_mode.clone(),
                        },
                    },
                );
                BTreeSet::new()
            }
        };
        family.declared_source_ids = declared_source_ids.iter().copied().collect();

        let mut derived =
            BTreeMap::<String, (String, BTreeSet<LogicalPublicNameProvenance>)>::new();
        for source_id in declared_source_ids {
            let suffixes = variants
                .iter()
                .filter(|variant| {
                    variant.source_id == source_id
                        && (variant.model_id.is_none() || variant.model_id == Some(target.model_id))
                })
                .filter_map(|variant| variant.suffix.clone())
                .collect::<BTreeSet<_>>();

            for suffix in suffixes {
                let source_variant = select_variant(&variants, source_id, None, &suffix);
                let model_variant =
                    select_variant(&variants, source_id, Some(target.model_id), &suffix);
                let identity = resolve_request_patch_suffix_identity(
                    layer_identity(source_variant),
                    layer_identity(model_variant),
                );
                let (variant_id, kind) = match identity {
                    RequestPatchSuffixIdentity::Source { variant_id } => {
                        (variant_id, LogicalPublicNameProvenanceKind::SourceSuffix)
                    }
                    RequestPatchSuffixIdentity::Model { variant_id } => {
                        (variant_id, LogicalPublicNameProvenanceKind::ModelSuffix)
                    }
                    RequestPatchSuffixIdentity::Absent
                    | RequestPatchSuffixIdentity::ModelTombstone { .. } => continue,
                };

                let public_name = format!("{}-{suffix}", logical.base_name);
                if let Err(violation) = validate_request_patch_suffix(&suffix) {
                    let key = diagnostic_key(
                        LogicalPublicNameDiagnosticKind::InvalidSuffix,
                        Some(public_name),
                        [logical.logical_model_id],
                        [Some(suffix.clone())],
                        [source_id],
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
                        [source_id],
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
                        source_id,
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
        let source_ids = conflicting_entries
            .iter()
            .flat_map(|entry| entry.provenance.iter().map(|item| item.source_id))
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
            source_ids,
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

    fn logical(id: i64, base_name: &str, target_model_id: i64) -> LogicalPublicNameLogicalState {
        LogicalPublicNameLogicalState {
            logical_model_id: id,
            base_name: base_name.to_string(),
            target_model_id,
            deleted: false,
        }
    }

    fn target(
        model_id: i64,
        provider_id: i64,
        source_selection_mode: &str,
    ) -> LogicalPublicNameTargetState {
        LogicalPublicNameTargetState {
            model_id,
            provider_id,
            source_selection_mode: source_selection_mode.to_string(),
        }
    }

    fn source(source_id: i64, provider_id: i64, enabled: bool) -> LogicalPublicNameSourceState {
        LogicalPublicNameSourceState {
            source_id,
            provider_id,
            enabled,
            deleted: false,
        }
    }

    fn variant(
        variant_id: i64,
        source_id: i64,
        model_id: Option<i64>,
        suffix: &str,
        enabled: bool,
    ) -> LogicalPublicNamePatchVariantState {
        LogicalPublicNamePatchVariantState {
            variant_id,
            source_id,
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
    fn r53_public_name_inherit_all_uses_disabled_sources_and_deduplicates_provenance() {
        let state = LogicalPublicNameState {
            logical_models: vec![logical(1, "Chat", 10)],
            target_models: vec![target(10, 7, INHERIT_ALL_MODE)],
            sources: vec![source(101, 7, false), source(100, 7, true)],
            patch_variants: vec![
                variant(1001, 100, None, "fast", true),
                variant(1002, 101, Some(10), "fast", true),
            ],
            ..LogicalPublicNameState::default()
        };

        let registry = LogicalPublicNameRegistry::build(&state);
        assert!(registry.is_trusted());
        assert_eq!(registry.families[0].declared_source_ids, vec![100, 101]);
        let derived = registry
            .find_trusted("Chat-fast")
            .unwrap()
            .expect("derived entry");
        assert_eq!(derived.suffix.as_deref(), Some("fast"));
        assert_eq!(
            derived.provenance,
            vec![
                LogicalPublicNameProvenance {
                    source_id: 100,
                    variant_id: 1001,
                    kind: LogicalPublicNameProvenanceKind::SourceSuffix,
                },
                LogicalPublicNameProvenance {
                    source_id: 101,
                    variant_id: 1002,
                    kind: LogicalPublicNameProvenanceKind::ModelSuffix,
                },
            ]
        );
        assert!(registry.find_trusted("chat-fast").unwrap().is_none());
    }

    #[test]
    fn r53_public_name_explicit_tombstone_and_deleted_source_control_declarations() {
        let mut deleted = source(102, 7, true);
        deleted.deleted = true;
        let state = LogicalPublicNameState {
            logical_models: vec![logical(1, "chat", 10)],
            target_models: vec![target(10, 7, EXPLICIT_MODE)],
            sources: vec![source(100, 7, false), source(101, 7, true), deleted],
            bindings: vec![LogicalPublicNameBindingState {
                model_id: 10,
                source_id: 100,
            }],
            patch_variants: vec![
                variant(1, 100, None, "source-only", true),
                variant(2, 100, None, "masked", true),
                variant(3, 100, Some(10), "masked", false),
                variant(4, 101, None, "not-bound", true),
                variant(5, 102, None, "deleted", true),
            ],
        };

        let registry = LogicalPublicNameRegistry::build(&state);
        assert!(registry.is_trusted());
        assert_eq!(registry.families[0].declared_source_ids, vec![100]);
        assert!(registry.find_trusted("chat-source-only").unwrap().is_some());
        for absent in ["chat-masked", "chat-not-bound", "chat-deleted"] {
            assert!(registry.find_trusted(absent).unwrap().is_none(), "{absent}");
        }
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
                target(10, 7, INHERIT_ALL_MODE),
                target(20, 7, INHERIT_ALL_MODE),
                target(30, 7, INHERIT_ALL_MODE),
                target(40, 7, INHERIT_ALL_MODE),
                target(50, 7, INHERIT_ALL_MODE),
            ],
            sources: vec![source(100, 7, true)],
            patch_variants: vec![
                variant(1, 100, Some(10), "fast", true),
                variant(2, 100, Some(20), "x", true),
                variant(3, 100, Some(10), "fast-x", true),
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
            target_models: vec![target(10, 7, INHERIT_ALL_MODE)],
            sources: vec![source(100, 7, false)],
            patch_variants: vec![
                variant(1, 100, None, &too_long, true),
                variant(2, 100, Some(10), &too_long, false),
                variant(3, 100, None, "UPPER", false),
                variant(4, 100, Some(10), "bad_suffix", true),
            ],
            ..LogicalPublicNameState::default()
        };

        let registry = LogicalPublicNameRegistry::build(&state);
        assert_eq!(registry.diagnostics.len(), 1);
        let diagnostic = &registry.diagnostics[0];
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
        assert_eq!(diagnostic.key.source_ids, vec![100]);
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
            sources: state.sources.into_iter().rev().collect(),
            bindings: state.bindings.into_iter().rev().collect(),
            patch_variants: state.patch_variants.into_iter().rev().collect(),
        };
        assert_eq!(registry, LogicalPublicNameRegistry::build(&reversed));
    }
}
