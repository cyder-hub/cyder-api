use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sha2::{Digest, Sha256};
use thiserror::Error;

use super::{
    LogicalPublicNameDiagnostic, LogicalPublicNameDiagnosticKey, LogicalPublicNameEntry,
    LogicalPublicNameFamily, LogicalPublicNameRegistry,
};
use crate::channel::{ApiRequestContractId, ChannelType};

pub const LOGICAL_PUBLIC_NAME_IMPACT_CONTRACT_VERSION: u16 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LogicalPublicNameImpactOperation {
    LogicalRename,
    TargetSwitch,
    LogicalDelete,
    ModelDelete,
    ProviderDelete,
    ProviderChannelUpdate,
    PatchVariantUpdate,
    PatchVariantDelete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LogicalPublicNameImpactRootKind {
    LogicalModel,
    Model,
    Provider,
    PatchVariant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogicalPublicNameImpactRoot {
    pub kind: LogicalPublicNameImpactRootKind,
    pub id: i64,
    pub affected_logical_model_ids: Vec<i64>,
    pub affected_provider_ids: Vec<i64>,
    pub affected_variant_ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LogicalPublicNameImpactPrecondition {
    LogicalModel {
        id: i64,
        name: String,
        target_model_id: i64,
        revision: i64,
        updated_at: i64,
        deleted: bool,
    },
    TargetModel {
        id: i64,
        provider_id: i64,
        current_version_id: i64,
        revision: i64,
        updated_at: i64,
        deleted: bool,
    },
    Provider {
        id: i64,
        current_version_id: i64,
        channel_type: ChannelType,
        revision: i64,
        updated_at: i64,
        deleted: bool,
    },
    PatchVariant {
        id: i64,
        current_version_id: i64,
        provider_id: i64,
        request_contract: ApiRequestContractId,
        revision: i64,
        model_id: Option<i64>,
        suffix: Option<String>,
        enabled: bool,
        updated_at: i64,
        deleted: bool,
    },
}

impl LogicalPublicNameImpactPrecondition {
    fn canonical_order(&self) -> u8 {
        match self {
            Self::LogicalModel { .. } => 0,
            Self::TargetModel { .. } => 1,
            Self::Provider { .. } => 2,
            Self::PatchVariant { .. } => 3,
        }
    }

    fn identity(&self) -> (u8, i64, Option<i64>) {
        match self {
            Self::LogicalModel { id, .. }
            | Self::TargetModel { id, .. }
            | Self::Provider { id, .. }
            | Self::PatchVariant { id, .. } => (self.canonical_order(), *id, None),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogicalPublicNameImpactInput {
    pub operation: LogicalPublicNameImpactOperation,
    pub root: LogicalPublicNameImpactRoot,
    pub preconditions: Vec<LogicalPublicNameImpactPrecondition>,
    pub before: LogicalPublicNameRegistry,
    pub after: LogicalPublicNameRegistry,
}

/// Canonical, safe projection shared by every destructive public-name mutation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LogicalPublicNameImpactV2 {
    contract_version: u16,
    operation: LogicalPublicNameImpactOperation,
    root: LogicalPublicNameImpactRoot,
    preconditions: Vec<LogicalPublicNameImpactPrecondition>,
    before_families: Vec<LogicalPublicNameFamily>,
    after_families: Vec<LogicalPublicNameFamily>,
    added_entries: Vec<LogicalPublicNameEntry>,
    removed_entries: Vec<LogicalPublicNameEntry>,
    retained_entries: Vec<LogicalPublicNameEntry>,
    diagnostics_before: Vec<LogicalPublicNameDiagnostic>,
    diagnostics_after: Vec<LogicalPublicNameDiagnostic>,
}

impl LogicalPublicNameImpactV2 {
    pub fn try_new(
        mut input: LogicalPublicNameImpactInput,
    ) -> Result<Self, LogicalPublicNameImpactError> {
        canonicalize_root(&mut input.root)?;
        validate_operation_root(input.operation, input.root.kind)?;
        canonicalize_preconditions(&mut input.preconditions)?;
        canonicalize_families(&mut input.before.families)?;
        canonicalize_families(&mut input.after.families)?;
        canonicalize_diagnostics(&mut input.before.diagnostics)?;
        canonicalize_diagnostics(&mut input.after.diagnostics)?;

        validate_registry_transition(
            &input.root,
            &input.before.families,
            &input.after.families,
            &input.before.diagnostics,
            &input.after.diagnostics,
        )?;

        let before_entries = entries_by_identity(&input.before.families)?;
        let after_entries = entries_by_identity(&input.after.families)?;
        let added_entries = after_entries
            .iter()
            .filter_map(|(key, entry)| {
                (!before_entries.contains_key(key)).then_some((*entry).clone())
            })
            .collect();
        let removed_entries = before_entries
            .iter()
            .filter_map(|(key, entry)| {
                (!after_entries.contains_key(key)).then_some((*entry).clone())
            })
            .collect();
        let retained_entries = after_entries
            .iter()
            .filter_map(|(key, entry)| before_entries.contains_key(key).then_some((*entry).clone()))
            .collect();

        Ok(Self {
            contract_version: LOGICAL_PUBLIC_NAME_IMPACT_CONTRACT_VERSION,
            operation: input.operation,
            root: input.root,
            preconditions: input.preconditions,
            before_families: input.before.families,
            after_families: input.after.families,
            added_entries,
            removed_entries,
            retained_entries,
            diagnostics_before: input.before.diagnostics,
            diagnostics_after: input.after.diagnostics,
        })
    }

    pub const fn contract_version(&self) -> u16 {
        self.contract_version
    }

    pub const fn operation(&self) -> LogicalPublicNameImpactOperation {
        self.operation
    }

    pub const fn root(&self) -> &LogicalPublicNameImpactRoot {
        &self.root
    }

    pub fn preconditions(&self) -> &[LogicalPublicNameImpactPrecondition] {
        &self.preconditions
    }

    pub fn before_families(&self) -> &[LogicalPublicNameFamily] {
        &self.before_families
    }

    pub fn after_families(&self) -> &[LogicalPublicNameFamily] {
        &self.after_families
    }

    pub fn added_entries(&self) -> &[LogicalPublicNameEntry] {
        &self.added_entries
    }

    pub fn removed_entries(&self) -> &[LogicalPublicNameEntry] {
        &self.removed_entries
    }

    pub fn retained_entries(&self) -> &[LogicalPublicNameEntry] {
        &self.retained_entries
    }

    pub fn diagnostics_before(&self) -> &[LogicalPublicNameDiagnostic] {
        &self.diagnostics_before
    }

    pub fn diagnostics_after(&self) -> &[LogicalPublicNameDiagnostic] {
        &self.diagnostics_after
    }

    pub fn families_changed(&self) -> bool {
        self.before_families != self.after_families
    }

    pub fn fingerprint(
        &self,
    ) -> Result<LogicalPublicNameImpactFingerprint, LogicalPublicNameImpactFingerprintError> {
        let encoded =
            serde_json::to_vec(self).map_err(LogicalPublicNameImpactFingerprintError::Serialize)?;
        Ok(LogicalPublicNameImpactFingerprint(
            Sha256::digest(encoded).into(),
        ))
    }
}

type EntryIdentity = (String, i64, Option<String>);

fn entries_by_identity(
    families: &[LogicalPublicNameFamily],
) -> Result<BTreeMap<EntryIdentity, &LogicalPublicNameEntry>, LogicalPublicNameImpactError> {
    let mut entries = BTreeMap::new();
    for entry in families.iter().flat_map(|family| &family.entries) {
        let key = (
            entry.public_name.clone(),
            entry.logical_model_id,
            entry.suffix.clone(),
        );
        if entries.insert(key, entry).is_some() {
            return Err(LogicalPublicNameImpactError::DuplicateEntryIdentity);
        }
    }
    Ok(entries)
}

fn canonicalize_root(
    root: &mut LogicalPublicNameImpactRoot,
) -> Result<(), LogicalPublicNameImpactError> {
    if root.id <= 0 {
        return Err(LogicalPublicNameImpactError::InvalidId);
    }
    for ids in [
        &mut root.affected_logical_model_ids,
        &mut root.affected_provider_ids,
        &mut root.affected_variant_ids,
    ] {
        ids.sort_unstable();
        if ids.iter().any(|id| *id <= 0) {
            return Err(LogicalPublicNameImpactError::InvalidId);
        }
        if ids.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(LogicalPublicNameImpactError::DuplicateRootIdentity);
        }
    }
    Ok(())
}

fn validate_operation_root(
    operation: LogicalPublicNameImpactOperation,
    root: LogicalPublicNameImpactRootKind,
) -> Result<(), LogicalPublicNameImpactError> {
    let valid = match operation {
        LogicalPublicNameImpactOperation::LogicalRename
        | LogicalPublicNameImpactOperation::TargetSwitch
        | LogicalPublicNameImpactOperation::LogicalDelete => {
            root == LogicalPublicNameImpactRootKind::LogicalModel
        }
        LogicalPublicNameImpactOperation::ModelDelete => {
            root == LogicalPublicNameImpactRootKind::Model
        }
        LogicalPublicNameImpactOperation::ProviderDelete
        | LogicalPublicNameImpactOperation::ProviderChannelUpdate => {
            root == LogicalPublicNameImpactRootKind::Provider
        }
        LogicalPublicNameImpactOperation::PatchVariantUpdate
        | LogicalPublicNameImpactOperation::PatchVariantDelete => {
            root == LogicalPublicNameImpactRootKind::PatchVariant
        }
    };
    if valid {
        Ok(())
    } else {
        Err(LogicalPublicNameImpactError::InvalidOperationRoot)
    }
}

fn canonicalize_preconditions(
    values: &mut [LogicalPublicNameImpactPrecondition],
) -> Result<(), LogicalPublicNameImpactError> {
    values.sort_by_key(LogicalPublicNameImpactPrecondition::identity);
    for value in values.iter() {
        let (_, id, related_id) = value.identity();
        if id <= 0 || related_id.is_some_and(|id| id <= 0) {
            return Err(LogicalPublicNameImpactError::InvalidId);
        }
        let valid = match value {
            LogicalPublicNameImpactPrecondition::LogicalModel {
                target_model_id,
                revision,
                updated_at,
                ..
            } => *target_model_id > 0 && *revision >= 0 && *updated_at >= 0,
            LogicalPublicNameImpactPrecondition::TargetModel {
                provider_id,
                updated_at,
                ..
            } => *provider_id > 0 && *updated_at >= 0,
            LogicalPublicNameImpactPrecondition::Provider { updated_at, .. } => *updated_at >= 0,
            LogicalPublicNameImpactPrecondition::PatchVariant {
                provider_id,
                model_id,
                updated_at,
                ..
            } => {
                *provider_id > 0 && model_id.is_none_or(|model_id| model_id > 0) && *updated_at >= 0
            }
        };
        let version_valid = match value {
            LogicalPublicNameImpactPrecondition::LogicalModel { .. } => true,
            LogicalPublicNameImpactPrecondition::TargetModel {
                current_version_id,
                revision,
                ..
            }
            | LogicalPublicNameImpactPrecondition::Provider {
                current_version_id,
                revision,
                ..
            }
            | LogicalPublicNameImpactPrecondition::PatchVariant {
                current_version_id,
                revision,
                ..
            } => *current_version_id > 0 && *revision >= 0,
        };
        let patch_valid = match value {
            LogicalPublicNameImpactPrecondition::PatchVariant {
                request_contract, ..
            } => request_contract.accepts_patch(),
            _ => true,
        };
        if !valid || !version_valid || !patch_valid {
            return Err(LogicalPublicNameImpactError::InvalidPreconditionState);
        }
    }
    if values
        .windows(2)
        .any(|pair| pair[0].identity() == pair[1].identity())
    {
        return Err(LogicalPublicNameImpactError::DuplicatePreconditionIdentity);
    }
    Ok(())
}

fn canonicalize_families(
    families: &mut [LogicalPublicNameFamily],
) -> Result<(), LogicalPublicNameImpactError> {
    for family in families.iter_mut() {
        if family.provider_id.is_some_and(|id| id <= 0) {
            return Err(LogicalPublicNameImpactError::InvalidId);
        }
        family.declared_request_contracts.sort_unstable();
        if family
            .declared_request_contracts
            .windows(2)
            .any(|pair| pair[0] == pair[1])
        {
            return Err(LogicalPublicNameImpactError::DuplicateDeclaredRequestContract);
        }
        for entry in &mut family.entries {
            entry.provenance.sort();
            if entry.provenance.windows(2).any(|pair| pair[0] == pair[1]) {
                return Err(LogicalPublicNameImpactError::DuplicateProvenance);
            }
        }
        family.entries.sort_by(|left, right| {
            left.public_name
                .cmp(&right.public_name)
                .then_with(|| left.logical_model_id.cmp(&right.logical_model_id))
                .then_with(|| left.suffix.cmp(&right.suffix))
        });
    }
    families.sort_by(|left, right| {
        left.logical_model_id
            .cmp(&right.logical_model_id)
            .then_with(|| left.base_name.cmp(&right.base_name))
    });
    if families
        .windows(2)
        .any(|pair| pair[0].logical_model_id == pair[1].logical_model_id)
    {
        return Err(LogicalPublicNameImpactError::DuplicateFamilyIdentity);
    }
    entries_by_identity(families)?;
    Ok(())
}

fn canonicalize_diagnostics(
    diagnostics: &mut [LogicalPublicNameDiagnostic],
) -> Result<(), LogicalPublicNameImpactError> {
    for diagnostic in diagnostics.iter_mut() {
        diagnostic.key.logical_model_ids.sort_unstable();
        diagnostic.key.suffixes.sort();
        diagnostic.key.provider_ids.sort_unstable();
        diagnostic.key.variant_ids.sort_unstable();
        if diagnostic
            .key
            .logical_model_ids
            .windows(2)
            .any(|pair| pair[0] == pair[1])
            || diagnostic
                .key
                .suffixes
                .windows(2)
                .any(|pair| pair[0] == pair[1])
            || diagnostic
                .key
                .provider_ids
                .windows(2)
                .any(|pair| pair[0] == pair[1])
            || diagnostic
                .key
                .variant_ids
                .windows(2)
                .any(|pair| pair[0] == pair[1])
        {
            return Err(LogicalPublicNameImpactError::DuplicateDiagnosticIdentity);
        }
    }
    diagnostics.sort_by(|left, right| left.key.cmp(&right.key));
    if diagnostics
        .windows(2)
        .any(|pair| pair[0].key == pair[1].key)
    {
        return Err(LogicalPublicNameImpactError::DuplicateDiagnosticKey);
    }
    Ok(())
}

fn diagnostic_related_to_root(
    root: &LogicalPublicNameImpactRoot,
    key: &LogicalPublicNameDiagnosticKey,
) -> bool {
    let logical_ids = root
        .affected_logical_model_ids
        .iter()
        .chain((root.kind == LogicalPublicNameImpactRootKind::LogicalModel).then_some(&root.id));
    let provider_ids = root
        .affected_provider_ids
        .iter()
        .chain((root.kind == LogicalPublicNameImpactRootKind::Provider).then_some(&root.id));
    let variant_ids = root
        .affected_variant_ids
        .iter()
        .chain((root.kind == LogicalPublicNameImpactRootKind::PatchVariant).then_some(&root.id));
    logical_ids
        .into_iter()
        .any(|id| key.logical_model_ids.binary_search(id).is_ok())
        || provider_ids
            .into_iter()
            .any(|id| key.provider_ids.binary_search(id).is_ok())
        || variant_ids
            .into_iter()
            .any(|id| key.variant_ids.binary_search(id).is_ok())
}

pub fn validate_registry_transition(
    root: &LogicalPublicNameImpactRoot,
    before_families: &[LogicalPublicNameFamily],
    after_families: &[LogicalPublicNameFamily],
    diagnostics_before: &[LogicalPublicNameDiagnostic],
    diagnostics_after: &[LogicalPublicNameDiagnostic],
) -> Result<(), LogicalPublicNameImpactError> {
    let before = diagnostics_before
        .iter()
        .map(|diagnostic| &diagnostic.key)
        .collect::<std::collections::BTreeSet<_>>();
    let after = diagnostics_after
        .iter()
        .map(|diagnostic| &diagnostic.key)
        .collect::<std::collections::BTreeSet<_>>();
    if !after.is_subset(&before) {
        return Err(LogicalPublicNameImpactError::DiagnosticSetExpanded);
    }

    let families_changed = before_families != after_families;
    if !before.is_empty() && families_changed {
        if after.len() >= before.len() {
            return Err(LogicalPublicNameImpactError::DiagnosticSetNotReduced);
        }
        let removed = before.difference(&after);
        if !removed
            .into_iter()
            .any(|key| diagnostic_related_to_root(root, key))
        {
            return Err(LogicalPublicNameImpactError::UnrelatedDiagnosticRepair);
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct LogicalPublicNameImpactFingerprint([u8; 32]);

impl LogicalPublicNameImpactFingerprint {
    pub const fn from_bytes(value: [u8; 32]) -> Self {
        Self(value)
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn as_hex(&self) -> String {
        format!("{:x}", self)
    }

    pub fn parse_hex(value: &str) -> Result<Self, LogicalPublicNameImpactFingerprintError> {
        if value.len() != 64 {
            return Err(LogicalPublicNameImpactFingerprintError::InvalidHex);
        }
        let mut bytes = [0_u8; 32];
        for (index, pair) in value.as_bytes().chunks_exact(2).enumerate() {
            bytes[index] = (decode_nibble(pair[0])? << 4) | decode_nibble(pair[1])?;
        }
        Ok(Self(bytes))
    }
}

impl fmt::Debug for LogicalPublicNameImpactFingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("LogicalPublicNameImpactFingerprint")
            .field(&self.as_hex())
            .finish()
    }
}

impl fmt::LowerHex for LogicalPublicNameImpactFingerprint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl Serialize for LogicalPublicNameImpactFingerprint {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.as_hex())
    }
}

impl<'de> Deserialize<'de> for LogicalPublicNameImpactFingerprint {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        Self::parse_hex(&String::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

fn decode_nibble(value: u8) -> Result<u8, LogicalPublicNameImpactFingerprintError> {
    match value {
        b'0'..=b'9' => Ok(value - b'0'),
        b'a'..=b'f' => Ok(value - b'a' + 10),
        _ => Err(LogicalPublicNameImpactFingerprintError::InvalidHex),
    }
}

#[derive(Debug, Error)]
pub enum LogicalPublicNameImpactFingerprintError {
    #[error("public-name impact fingerprint must be 64 lowercase hexadecimal characters")]
    InvalidHex,
    #[error("public-name impact canonical serialization failed")]
    Serialize(#[source] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LogicalPublicNameImpactError {
    #[error("public-name impact contains a non-positive identifier")]
    InvalidId,
    #[error("public-name impact operation does not match its root")]
    InvalidOperationRoot,
    #[error("public-name impact root contains a duplicate affected identity")]
    DuplicateRootIdentity,
    #[error("public-name impact contains a duplicate precondition identity")]
    DuplicatePreconditionIdentity,
    #[error("public-name impact contains an invalid revision, timestamp, or related identifier")]
    InvalidPreconditionState,
    #[error("public-name impact contains a duplicate family identity")]
    DuplicateFamilyIdentity,
    #[error("public-name impact contains a duplicate entry identity")]
    DuplicateEntryIdentity,
    #[error("public-name impact contains a duplicate declared request contract")]
    DuplicateDeclaredRequestContract,
    #[error("public-name impact contains duplicate provenance")]
    DuplicateProvenance,
    #[error("public-name impact contains a duplicate diagnostic key")]
    DuplicateDiagnosticKey,
    #[error("public-name impact diagnostic key contains a duplicate stable identity")]
    DuplicateDiagnosticIdentity,
    #[error("public-name Registry transition introduces or replaces diagnostics")]
    DiagnosticSetExpanded,
    #[error("a family-changing repair must strictly reduce diagnostics")]
    DiagnosticSetNotReduced,
    #[error("a family-changing repair must remove a diagnostic related to its mutation root")]
    UnrelatedDiagnosticRepair,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logical_model::{
        LogicalPublicNameDiagnosticKind, LogicalPublicNameDiagnosticReason,
        LogicalPublicNameProvenance, LogicalPublicNameProvenanceKind,
    };

    fn entry(public_name: &str, suffix: Option<&str>) -> LogicalPublicNameEntry {
        LogicalPublicNameEntry {
            public_name: public_name.to_string(),
            logical_model_id: 10,
            base_name: "chat".to_string(),
            suffix: suffix.map(str::to_string),
            provenance: suffix
                .map(|_| {
                    vec![LogicalPublicNameProvenance {
                        provider_id: 100,
                        request_contract: ApiRequestContractId::ChatCompletions,
                        variant_id: 1000,
                        kind: LogicalPublicNameProvenanceKind::ProviderSuffix,
                    }]
                })
                .unwrap_or_default(),
        }
    }

    fn registry(entries: Vec<LogicalPublicNameEntry>) -> LogicalPublicNameRegistry {
        LogicalPublicNameRegistry {
            families: vec![LogicalPublicNameFamily {
                logical_model_id: 10,
                base_name: "chat".to_string(),
                provider_id: Some(100),
                declared_request_contracts: vec![ApiRequestContractId::ChatCompletions],
                entries: entries.clone(),
            }],
            entries,
            diagnostics: Vec::new(),
        }
    }

    fn diagnostic(
        public_name: &str,
        logical_model_id: i64,
        provider_id: i64,
        variant_id: i64,
    ) -> LogicalPublicNameDiagnostic {
        LogicalPublicNameDiagnostic {
            key: LogicalPublicNameDiagnosticKey {
                kind: LogicalPublicNameDiagnosticKind::PublicNameConflict,
                public_name: Some(public_name.to_string()),
                logical_model_ids: vec![logical_model_id],
                suffixes: Vec::new(),
                provider_ids: vec![provider_id],
                variant_ids: vec![variant_id],
            },
            reason: LogicalPublicNameDiagnosticReason::Conflict,
        }
    }

    fn root(kind: LogicalPublicNameImpactRootKind, id: i64) -> LogicalPublicNameImpactRoot {
        LogicalPublicNameImpactRoot {
            kind,
            id,
            affected_logical_model_ids: vec![10],
            affected_provider_ids: vec![100],
            affected_variant_ids: vec![1000],
        }
    }

    fn preconditions() -> Vec<LogicalPublicNameImpactPrecondition> {
        vec![
            LogicalPublicNameImpactPrecondition::PatchVariant {
                id: 1000,
                current_version_id: 2000,
                provider_id: 100,
                request_contract: ApiRequestContractId::ChatCompletions,
                revision: 3,
                model_id: Some(20),
                suffix: Some("fast".to_string()),
                enabled: true,
                updated_at: 30,
                deleted: false,
            },
            LogicalPublicNameImpactPrecondition::LogicalModel {
                id: 10,
                name: "chat".to_string(),
                target_model_id: 20,
                revision: 4,
                updated_at: 25,
                deleted: false,
            },
            LogicalPublicNameImpactPrecondition::Provider {
                id: 100,
                current_version_id: 200,
                channel_type: ChannelType::Openai,
                revision: 4,
                updated_at: 28,
                deleted: false,
            },
        ]
    }

    fn impact_input() -> LogicalPublicNameImpactInput {
        LogicalPublicNameImpactInput {
            operation: LogicalPublicNameImpactOperation::PatchVariantUpdate,
            root: root(LogicalPublicNameImpactRootKind::PatchVariant, 1000),
            preconditions: preconditions(),
            before: registry(vec![entry("chat", None), entry("chat-fast", Some("fast"))]),
            after: registry(vec![entry("chat", None), entry("chat-safe", Some("safe"))]),
        }
    }

    #[test]
    fn channel_public_name_impact_supports_all_eight_typed_operations_and_roots() {
        let cases = [
            (
                LogicalPublicNameImpactOperation::LogicalRename,
                LogicalPublicNameImpactRootKind::LogicalModel,
            ),
            (
                LogicalPublicNameImpactOperation::TargetSwitch,
                LogicalPublicNameImpactRootKind::LogicalModel,
            ),
            (
                LogicalPublicNameImpactOperation::LogicalDelete,
                LogicalPublicNameImpactRootKind::LogicalModel,
            ),
            (
                LogicalPublicNameImpactOperation::ModelDelete,
                LogicalPublicNameImpactRootKind::Model,
            ),
            (
                LogicalPublicNameImpactOperation::ProviderDelete,
                LogicalPublicNameImpactRootKind::Provider,
            ),
            (
                LogicalPublicNameImpactOperation::ProviderChannelUpdate,
                LogicalPublicNameImpactRootKind::Provider,
            ),
            (
                LogicalPublicNameImpactOperation::PatchVariantUpdate,
                LogicalPublicNameImpactRootKind::PatchVariant,
            ),
            (
                LogicalPublicNameImpactOperation::PatchVariantDelete,
                LogicalPublicNameImpactRootKind::PatchVariant,
            ),
        ];

        for (operation, root_kind) in cases {
            let mut input = impact_input();
            input.operation = operation;
            input.root = root(root_kind, 10);
            let impact = LogicalPublicNameImpactV2::try_new(input).unwrap();
            assert_eq!(impact.operation(), operation);
            assert_eq!(impact.root().kind, root_kind);
            assert_eq!(impact.added_entries()[0].public_name, "chat-safe");
            assert_eq!(impact.removed_entries()[0].public_name, "chat-fast");
            assert_eq!(impact.retained_entries().len(), 1);
        }
    }

    #[test]
    fn r53_public_name_impact_diff_is_identity_based_and_keeps_safe_provenance() {
        let impact = LogicalPublicNameImpactV2::try_new(impact_input()).unwrap();
        assert_eq!(impact.added_entries()[0].public_name, "chat-safe");
        assert_eq!(impact.removed_entries()[0].public_name, "chat-fast");
        assert_eq!(impact.retained_entries()[0].public_name, "chat");
        assert!(impact.families_changed());
        let json = serde_json::to_string(&impact).unwrap();
        assert!(!json.contains("description"));
        assert!(!json.contains("value_json"));
        assert!(!json.contains("credential"));
    }

    #[test]
    fn r53_public_name_impact_fingerprint_is_order_independent_and_guard_complete() {
        let baseline = LogicalPublicNameImpactV2::try_new(impact_input()).unwrap();
        let baseline_fingerprint = baseline.fingerprint().unwrap();

        let mut reordered = impact_input();
        reordered.preconditions.reverse();
        reordered.before.families[0].entries.reverse();
        reordered.after.families[0].entries.reverse();
        let reordered = LogicalPublicNameImpactV2::try_new(reordered).unwrap();
        assert_eq!(baseline_fingerprint, reordered.fingerprint().unwrap());

        let assert_guard_changes = |mutate: fn(&mut Vec<LogicalPublicNameImpactPrecondition>)| {
            let mut changed = impact_input();
            mutate(&mut changed.preconditions);
            assert_ne!(
                baseline_fingerprint,
                LogicalPublicNameImpactV2::try_new(changed)
                    .unwrap()
                    .fingerprint()
                    .unwrap()
            );
        };
        assert_guard_changes(|values| match &mut values[1] {
            LogicalPublicNameImpactPrecondition::LogicalModel { revision, .. } => *revision += 1,
            _ => panic!("logical precondition fixture drift"),
        });
        assert_guard_changes(|values| match &mut values[2] {
            LogicalPublicNameImpactPrecondition::Provider { revision, .. } => {
                *revision += 1;
            }
            _ => panic!("binding precondition fixture drift"),
        });
        assert_guard_changes(|values| match &mut values[0] {
            LogicalPublicNameImpactPrecondition::PatchVariant { enabled, .. } => *enabled = false,
            _ => panic!("variant precondition fixture drift"),
        });
        assert_guard_changes(|values| match &mut values[2] {
            LogicalPublicNameImpactPrecondition::Provider {
                current_version_id, ..
            } => *current_version_id += 1,
            _ => panic!("provider precondition fixture drift"),
        });
        assert_guard_changes(|values| match &mut values[2] {
            LogicalPublicNameImpactPrecondition::Provider { channel_type, .. } => {
                *channel_type = ChannelType::Gemini
            }
            _ => panic!("provider precondition fixture drift"),
        });
        assert_guard_changes(|values| match &mut values[0] {
            LogicalPublicNameImpactPrecondition::PatchVariant {
                current_version_id, ..
            } => *current_version_id += 1,
            _ => panic!("variant precondition fixture drift"),
        });
        assert_guard_changes(|values| match &mut values[0] {
            LogicalPublicNameImpactPrecondition::PatchVariant {
                request_contract, ..
            } => *request_contract = ApiRequestContractId::Responses,
            _ => panic!("variant precondition fixture drift"),
        });

        let encoded = serde_json::to_vec(&baseline).unwrap();
        assert_eq!(
            encoded,
            include_str!("fixtures/channel_impact_v2.json")
                .trim_end()
                .as_bytes()
        );
        assert!(encoded.starts_with(b"{\"contract_version\":2,"));
        assert_eq!(
            baseline_fingerprint.as_hex(),
            "bcfcd76b3b8e6f3d24706848db4c19ea197f86cd31a9a2d74281cb7e51e37b81"
        );
    }

    #[test]
    fn r53_public_name_impact_monotonic_repair_rejects_new_replaced_and_unrelated_diagnostics() {
        let valid = registry(vec![entry("chat", None)]);
        let mut invalid = valid.clone();
        invalid.diagnostics = vec![diagnostic("chat", 10, 100, 1000)];
        let base = LogicalPublicNameImpactInput {
            operation: LogicalPublicNameImpactOperation::ProviderDelete,
            root: root(LogicalPublicNameImpactRootKind::Provider, 100),
            preconditions: Vec::new(),
            before: valid.clone(),
            after: invalid.clone(),
        };
        assert_eq!(
            LogicalPublicNameImpactV2::try_new(base).unwrap_err(),
            LogicalPublicNameImpactError::DiagnosticSetExpanded
        );

        let mut replaced = invalid.clone();
        replaced.diagnostics = vec![diagnostic("other", 11, 101, 1001)];
        assert_eq!(
            LogicalPublicNameImpactV2::try_new(LogicalPublicNameImpactInput {
                before: invalid.clone(),
                after: replaced,
                ..impact_input()
            })
            .unwrap_err(),
            LogicalPublicNameImpactError::DiagnosticSetExpanded
        );

        let unrelated = diagnostic("other", 11, 101, 1001);
        let mut two_diagnostics = invalid.clone();
        two_diagnostics.diagnostics.push(unrelated.clone());
        let mut family_changed = invalid.clone();
        family_changed.families[0]
            .entries
            .push(entry("chat-fast", Some("fast")));
        family_changed.entries = family_changed.families[0].entries.clone();
        family_changed.diagnostics = vec![invalid.diagnostics[0].clone()];
        assert_eq!(
            LogicalPublicNameImpactV2::try_new(LogicalPublicNameImpactInput {
                operation: LogicalPublicNameImpactOperation::ProviderDelete,
                root: root(LogicalPublicNameImpactRootKind::Provider, 100),
                preconditions: Vec::new(),
                before: two_diagnostics,
                after: family_changed,
            })
            .unwrap_err(),
            LogicalPublicNameImpactError::UnrelatedDiagnosticRepair
        );
    }

    #[test]
    fn r53_public_name_impact_monotonic_repair_allows_strict_related_reduction_or_unchanged_family()
    {
        let related = diagnostic("chat", 10, 100, 1000);
        let unrelated = diagnostic("other", 11, 101, 1001);
        let mut before = registry(vec![entry("chat", None)]);
        before.diagnostics = vec![related, unrelated.clone()];
        let mut after = registry(vec![entry("chat", None), entry("chat-fast", Some("fast"))]);
        after.diagnostics = vec![unrelated];
        assert!(
            LogicalPublicNameImpactV2::try_new(LogicalPublicNameImpactInput {
                operation: LogicalPublicNameImpactOperation::ProviderDelete,
                root: root(LogicalPublicNameImpactRootKind::Provider, 100),
                preconditions: Vec::new(),
                before,
                after,
            })
            .is_ok()
        );

        let mut invalid = registry(vec![entry("chat", None)]);
        invalid.diagnostics = vec![diagnostic("chat", 10, 100, 1000)];
        assert!(
            LogicalPublicNameImpactV2::try_new(LogicalPublicNameImpactInput {
                operation: LogicalPublicNameImpactOperation::PatchVariantUpdate,
                root: root(LogicalPublicNameImpactRootKind::PatchVariant, 1000),
                preconditions: Vec::new(),
                before: invalid.clone(),
                after: invalid,
            })
            .is_ok()
        );
    }
}
