use std::{collections::BTreeSet, fmt};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use thiserror::Error;
use zeroize::Zeroizing;

use super::{limits::*, presets::*};

/// Serialization is explicit for encrypted payloads and session-bound personal
/// responses. Debug never reveals plaintext, affixes, or derived targets.
#[derive(Clone, PartialEq, Eq)]
pub struct SensitiveText(Zeroizing<String>);

impl SensitiveText {
    pub(crate) fn from_buffer(value: Zeroizing<String>) -> Self {
        Self(value)
    }
    pub fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
    pub fn capacity(&self) -> usize {
        self.0.capacity()
    }
}

impl From<&str> for SensitiveText {
    fn from(value: &str) -> Self {
        Self::new(value.to_owned())
    }
}

impl fmt::Debug for SensitiveText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SensitiveText([REDACTED])")
    }
}

impl Serialize for SensitiveText {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.expose())
    }
}

impl<'de> Deserialize<'de> for SensitiveText {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(Self::new)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ExactRuleId(String);

impl ExactRuleId {
    pub fn new() -> Self {
        Self(uuid::Uuid::new_v4().to_string())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Default for ExactRuleId {
    fn default() -> Self {
        Self::new()
    }
}
impl TryFrom<String> for ExactRuleId {
    type Error = PolicyError;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        let id = uuid::Uuid::parse_str(&value).map_err(|_| PolicyError::InvalidRuleId)?;
        if id.is_nil() || id.to_string() != value {
            return Err(PolicyError::InvalidRuleId);
        }
        Ok(Self(value))
    }
}
impl From<ExactRuleId> for String {
    fn from(value: ExactRuleId) -> Self {
        value.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "id",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum RuleId {
    Preset(PresetId),
    Exact(ExactRuleId),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RuleAction {
    Block,
    #[default]
    Replace,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub enum DigestLength {
    Eight,
    #[default]
    Sixteen,
    TwentyFour,
    ThirtyTwo,
    SixtyFour,
}

impl DigestLength {
    pub const ALL: [Self; 5] = [
        Self::Eight,
        Self::Sixteen,
        Self::TwentyFour,
        Self::ThirtyTwo,
        Self::SixtyFour,
    ];
    pub const fn bytes(self) -> usize {
        match self {
            Self::Eight => 8,
            Self::Sixteen => 16,
            Self::TwentyFour => 24,
            Self::ThirtyTwo => 32,
            Self::SixtyFour => 64,
        }
    }
}
impl TryFrom<u8> for DigestLength {
    type Error = PolicyError;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|length| length.bytes() == usize::from(value))
            .ok_or(PolicyError::InvalidDigestLength)
    }
}
impl From<DigestLength> for u8 {
    fn from(value: DigestLength) -> Self {
        value.bytes() as u8
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HashConfig {
    #[serde(default = "empty_text")]
    pub prefix: SensitiveText,
    #[serde(default = "empty_text")]
    pub suffix: SensitiveText,
    #[serde(default)]
    pub digest_length: DigestLength,
}
fn empty_text() -> SensitiveText {
    SensitiveText::from("")
}
impl Default for HashConfig {
    fn default() -> Self {
        Self {
            prefix: empty_text(),
            suffix: empty_text(),
            digest_length: DigestLength::default(),
        }
    }
}
impl HashConfig {
    pub fn effective_affixes(&self, preset: Option<PresetId>) -> (&str, &str) {
        if self.prefix.expose().is_empty() && self.suffix.expose().is_empty() {
            (
                preset.map_or(EXACT_DEFAULT_PREFIX, |id| id.descriptor().default_prefix),
                DEFAULT_SUFFIX,
            )
        } else {
            (self.prefix.expose(), self.suffix.expose())
        }
    }
    pub fn validate(&self, preset: Option<PresetId>) -> Result<(), PolicyError> {
        if self.prefix.expose().len() > MAX_AFFIX_BYTES
            || self.suffix.expose().len() > MAX_AFFIX_BYTES
        {
            return Err(PolicyError::AffixTooLarge);
        }
        let (prefix, suffix) = self.effective_affixes(preset);
        if prefix.len() + self.digest_length.bytes() + suffix.len() > MAX_TARGET_BYTES {
            return Err(PolicyError::TargetTooLarge);
        }
        Ok(())
    }
    pub fn target(
        &self,
        original: &str,
        preset: Option<PresetId>,
    ) -> Result<SensitiveText, PolicyError> {
        self.validate(preset)?;
        let digest = format!("{:x}", Sha256::digest(original.as_bytes()));
        let (prefix, suffix) = self.effective_affixes(preset);
        Ok(SensitiveText::new(format!(
            "{prefix}{}{suffix}",
            &digest[..self.digest_length.bytes()]
        )))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum Replacement {
    Custom {
        text: SensitiveText,
    },
    Hash {
        #[serde(flatten)]
        config: HashConfig,
    },
}
impl Default for Replacement {
    fn default() -> Self {
        Self::Hash {
            config: HashConfig::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetRule {
    pub rule_id: PresetId,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub action: RuleAction,
    #[serde(default)]
    pub hash: HashConfig,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExactRuleDraft {
    #[serde(default)]
    pub id: Option<ExactRuleId>,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    #[serde(default)]
    pub action: RuleAction,
    pub original: SensitiveText,
    #[serde(default)]
    pub replacement: Replacement,
}
fn enabled_by_default() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicyDraft {
    pub presets: Vec<PresetRule>,
    pub exact_rules: Vec<ExactRuleDraft>,
    pub excluded_provider_ids: Vec<i64>,
}
impl Default for PolicyDraft {
    fn default() -> Self {
        Self {
            presets: PresetId::ALL
                .into_iter()
                .map(|rule_id| PresetRule {
                    rule_id,
                    enabled: false,
                    action: RuleAction::Replace,
                    hash: HashConfig::default(),
                })
                .collect(),
            exact_rules: Vec::new(),
            excluded_provider_ids: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExactRule {
    pub id: ExactRuleId,
    pub enabled: bool,
    pub action: RuleAction,
    pub original: SensitiveText,
    pub replacement: Replacement,
    pub final_target: SensitiveText,
}

/// Borrowed storage body: derived targets remain runtime/API facts only.
#[derive(Serialize)]
pub struct StoredPolicyBody<'a> {
    presets: &'a [PresetRule],
    exact_rules: StoredExactRules<'a>,
    excluded_provider_ids: &'a [i64],
}
struct StoredExactRules<'a>(&'a [ExactRule]);
impl Serialize for StoredExactRules<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Rule<'a> {
            id: &'a ExactRuleId,
            enabled: bool,
            action: RuleAction,
            original: &'a SensitiveText,
            replacement: &'a Replacement,
        }
        serializer.collect_seq(self.0.iter().map(|r| Rule {
            id: &r.id,
            enabled: r.enabled,
            action: r.action,
            original: &r.original,
            replacement: &r.replacement,
        }))
    }
}

/// Only construction and decode paths can create a validated policy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SensitivePolicy {
    presets: Vec<PresetRule>,
    exact_rules: Vec<ExactRule>,
    excluded_provider_ids: Vec<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WarningCode {
    ShortUnicode,
    AllWhitespace,
    FewDistinctCharacters,
    AllLetters,
    AllDigits,
    TargetContainsOriginal,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WarningField {
    Original,
    CustomTarget,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PolicyWarning {
    pub rule_id: ExactRuleId,
    pub field: WarningField,
    pub code: WarningCode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum PolicyError {
    #[error("sensitive policy payload is invalid")]
    InvalidPayload,
    #[error("preset catalog must contain each supported rule exactly once")]
    InvalidPresets,
    #[error("exact rule capacity exceeded")]
    TooManyRules,
    #[error("rule identity must be a non-nil canonical UUID")]
    InvalidRuleId,
    #[error("duplicate rule identity")]
    DuplicateRuleId,
    #[error("duplicate exact original")]
    DuplicateOriginal,
    #[error("sensitive text must be nonempty")]
    EmptyText,
    #[error("short ASCII alphanumeric text is not permitted")]
    ShortAscii,
    #[error("exact original exceeds the UTF-8 byte limit")]
    OriginalTooLarge,
    #[error("replacement exceeds the UTF-8 byte limit")]
    TargetTooLarge,
    #[error("affix exceeds the UTF-8 byte limit")]
    AffixTooLarge,
    #[error("digest length must be 8, 16, 24, 32, or 64")]
    InvalidDigestLength,
    #[error("provider identities must be positive and unique")]
    InvalidProviders,
}

fn validate_text(text: &str, too_large: PolicyError) -> Result<Vec<WarningCode>, PolicyError> {
    if text.is_empty() {
        return Err(PolicyError::EmptyText);
    }
    if text.len() > MAX_EXACT_TEXT_BYTES {
        return Err(too_large);
    }
    if text.len() < 8 && text.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(PolicyError::ShortAscii);
    }
    let mut warnings = Vec::new();
    if text.chars().count() < 8 {
        warnings.push(WarningCode::ShortUnicode);
    }
    if text.chars().all(char::is_whitespace) {
        warnings.push(WarningCode::AllWhitespace);
    }
    if text.chars().collect::<BTreeSet<_>>().len() <= 2 {
        warnings.push(WarningCode::FewDistinctCharacters);
    }
    if text.chars().all(char::is_alphabetic) {
        warnings.push(WarningCode::AllLetters);
    }
    if text.chars().all(char::is_numeric) {
        warnings.push(WarningCode::AllDigits);
    }
    Ok(warnings)
}

impl SensitivePolicy {
    /// Reproduce validation hints for a saved policy without changing identities
    /// or deriving new targets. Construction already enforces the hard limits.
    pub fn validation_warnings(&self) -> Vec<PolicyWarning> {
        let mut warnings = Vec::new();
        for rule in &self.exact_rules {
            for code in validate_text(rule.original.expose(), PolicyError::OriginalTooLarge)
                .expect("validated sensitive original")
            {
                warnings.push(PolicyWarning {
                    rule_id: rule.id.clone(),
                    field: WarningField::Original,
                    code,
                });
            }
            if let Replacement::Custom { text } = &rule.replacement {
                for code in validate_text(text.expose(), PolicyError::TargetTooLarge)
                    .expect("validated custom target")
                {
                    warnings.push(PolicyWarning {
                        rule_id: rule.id.clone(),
                        field: WarningField::CustomTarget,
                        code,
                    });
                }
            }
            if rule.final_target.expose().contains(rule.original.expose()) {
                warnings.push(PolicyWarning {
                    rule_id: rule.id.clone(),
                    field: WarningField::CustomTarget,
                    code: WarningCode::TargetContainsOriginal,
                });
            }
        }
        warnings
    }

    /// Owned container capacity and plaintext buffers; excludes the single
    /// process-wide static preset catalog and does not claim to measure RSS.
    pub fn memory_usage(&self) -> usize {
        fn hash_bytes(config: &HashConfig) -> usize {
            config.prefix.capacity() + config.suffix.capacity()
        }
        self.presets.capacity() * std::mem::size_of::<PresetRule>()
            + self.exact_rules.capacity() * std::mem::size_of::<ExactRule>()
            + self.excluded_provider_ids.capacity() * std::mem::size_of::<i64>()
            + self
                .presets
                .iter()
                .map(|r| hash_bytes(&r.hash))
                .sum::<usize>()
            + self
                .exact_rules
                .iter()
                .map(|r| {
                    r.id.0.capacity()
                        + r.original.capacity()
                        + r.final_target.capacity()
                        + match &r.replacement {
                            Replacement::Custom { text } => text.capacity(),
                            Replacement::Hash { config } => hash_bytes(config),
                        }
                })
                .sum::<usize>()
    }
    pub fn from_draft(draft: PolicyDraft) -> Result<(Self, Vec<PolicyWarning>), PolicyError> {
        if draft.exact_rules.len() > MAX_EXACT_RULES {
            return Err(PolicyError::TooManyRules);
        }
        if draft.presets.len() != 7
            || draft
                .presets
                .iter()
                .map(|r| r.rule_id)
                .collect::<BTreeSet<_>>()
                .len()
                != 7
        {
            return Err(PolicyError::InvalidPresets);
        }
        for rule in &draft.presets {
            rule.hash.validate(Some(rule.rule_id))?;
        }
        let providers = draft
            .excluded_provider_ids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>();
        if providers.len() != draft.excluded_provider_ids.len()
            || providers.iter().any(|id| *id <= 0)
        {
            return Err(PolicyError::InvalidProviders);
        }
        let mut ids = BTreeSet::new();
        let mut exact_rules: Vec<ExactRule> = Vec::with_capacity(draft.exact_rules.len());
        let mut warnings = Vec::new();
        for rule in draft.exact_rules {
            let id = rule.id.unwrap_or_default();
            if !ids.insert(id.clone()) {
                return Err(PolicyError::DuplicateRuleId);
            }
            let original_warnings =
                validate_text(rule.original.expose(), PolicyError::OriginalTooLarge)?;
            if exact_rules
                .iter()
                .any(|existing| existing.original == rule.original)
            {
                return Err(PolicyError::DuplicateOriginal);
            }
            warnings.extend(original_warnings.into_iter().map(|code| PolicyWarning {
                rule_id: id.clone(),
                field: WarningField::Original,
                code,
            }));
            let final_target = match &rule.replacement {
                Replacement::Custom { text } => {
                    let target_warnings =
                        validate_text(text.expose(), PolicyError::TargetTooLarge)?;
                    warnings.extend(target_warnings.into_iter().map(|code| PolicyWarning {
                        rule_id: id.clone(),
                        field: WarningField::CustomTarget,
                        code,
                    }));
                    text.clone()
                }
                Replacement::Hash { config } => config.target(rule.original.expose(), None)?,
            };
            if final_target.expose().contains(rule.original.expose()) {
                warnings.push(PolicyWarning {
                    rule_id: id.clone(),
                    field: WarningField::CustomTarget,
                    code: WarningCode::TargetContainsOriginal,
                });
            }
            exact_rules.push(ExactRule {
                id,
                enabled: rule.enabled,
                action: rule.action,
                original: rule.original,
                replacement: rule.replacement,
                final_target,
            });
        }
        let mut presets = draft.presets;
        presets.sort_by_key(|rule| rule.rule_id);
        exact_rules.sort_by(|a, b| a.id.cmp(&b.id));
        Ok((
            Self {
                presets,
                exact_rules,
                excluded_provider_ids: providers.into_iter().collect(),
            },
            warnings,
        ))
    }
    pub fn empty() -> Self {
        Self::from_draft(PolicyDraft::default())
            .expect("static default policy")
            .0
    }
    pub fn presets(&self) -> &[PresetRule] {
        &self.presets
    }
    pub fn exact_rules(&self) -> &[ExactRule] {
        &self.exact_rules
    }
    pub fn excluded_provider_ids(&self) -> &[i64] {
        &self.excluded_provider_ids
    }
    pub fn is_enabled(&self) -> bool {
        self.presets.iter().any(|r| r.enabled) || self.exact_rules.iter().any(|r| r.enabled)
    }
    pub fn excludes(&self, provider_id: i64) -> bool {
        self.excluded_provider_ids
            .binary_search(&provider_id)
            .is_ok()
    }
    pub fn draft(&self) -> PolicyDraft {
        PolicyDraft {
            presets: self.presets.clone(),
            exact_rules: self
                .exact_rules
                .iter()
                .map(|r| ExactRuleDraft {
                    id: Some(r.id.clone()),
                    enabled: r.enabled,
                    action: r.action,
                    original: r.original.clone(),
                    replacement: r.replacement.clone(),
                })
                .collect(),
            excluded_provider_ids: self.excluded_provider_ids.clone(),
        }
    }
    pub fn stored_body(&self) -> StoredPolicyBody<'_> {
        StoredPolicyBody {
            presets: &self.presets,
            exact_rules: StoredExactRules(&self.exact_rules),
            excluded_provider_ids: &self.excluded_provider_ids,
        }
    }
    pub fn decode(payload: &[u8]) -> Result<Self, PolicyError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct StoredRule {
            id: ExactRuleId,
            enabled: bool,
            action: RuleAction,
            original: SensitiveText,
            replacement: Replacement,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Stored {
            presets: Vec<PresetRule>,
            exact_rules: Vec<StoredRule>,
            excluded_provider_ids: Vec<i64>,
        }
        let codec = crate::canonical::CanonicalJsonCodec::try_new(
            payload.len().max(1),
            crate::canonical::MAX_CANONICAL_JSON_DEPTH,
        )
        .map_err(|_| PolicyError::InvalidPayload)?;
        let value: serde_json::Value = codec
            .decode(payload)
            .map_err(|_| PolicyError::InvalidPayload)?;
        if !value.is_object()
            || ["presets", "exact_rules"].into_iter().any(|field| {
                value
                    .get(field)
                    .and_then(serde_json::Value::as_array)
                    .is_none_or(|rules| rules.iter().any(|rule| !rule.is_object()))
            })
            || value["presets"].as_array().is_some_and(|rules| {
                rules
                    .iter()
                    .any(|rule| rule.get("hash").is_some_and(|hash| !hash.is_object()))
            })
            || value["exact_rules"]
                .as_array()
                .is_some_and(|rules| rules.iter().any(|rule| !rule["replacement"].is_object()))
        {
            return Err(PolicyError::InvalidPayload);
        }
        let stored: Stored =
            serde_json::from_value(value).map_err(|_| PolicyError::InvalidPayload)?;
        Self::from_draft(PolicyDraft {
            presets: stored.presets,
            exact_rules: stored
                .exact_rules
                .into_iter()
                .map(|r| ExactRuleDraft {
                    id: Some(r.id),
                    enabled: r.enabled,
                    action: r.action,
                    original: r.original,
                    replacement: r.replacement,
                })
                .collect(),
            excluded_provider_ids: stored.excluded_provider_ids,
        })
        .map(|(policy, _)| policy)
    }
}
