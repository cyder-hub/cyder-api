use std::fmt;

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, AhoCorasickKind, MatchKind};

use super::{
    ExactRule, PresetRule, RuleAction, RuleId, RuleSummary, SensitivePolicy, SensitiveText,
    limits::*,
    replacement::{BudgetKind, Candidate, ProcessingError, check_cancelled, resolve},
    restore::{MappingBuilder, RestoreMap},
};

#[derive(Clone, Copy, Debug)]
pub struct TextLimits {
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProtectionStats {
    pub candidates: u64,
    pub replacements: u64,
    pub mappings: u64,
    pub rules: Vec<RuleSummary>,
}

#[derive(Debug)]
pub struct ProtectionFailure {
    pub error: ProcessingError,
    pub stats: ProtectionStats,
}
impl fmt::Display for ProtectionFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}
impl std::error::Error for ProtectionFailure {}

#[derive(Debug)]
pub struct ProtectionResult {
    /// Same order as the original semantic units; None preserves untouched data.
    pub texts: Vec<Option<SensitiveText>>,
    pub restore_map: RestoreMap,
    pub stats: ProtectionStats,
}

/// Compiled once per policy revision. Preset regexes remain process-wide static.
pub struct CompiledPolicy {
    policy: SensitivePolicy,
    exact_matcher: Option<AhoCorasick>,
    exact_indices: Vec<usize>,
}
impl fmt::Debug for CompiledPolicy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompiledPolicy")
            .field("enabled", &self.policy.is_enabled())
            .field("exact_count", &self.exact_indices.len())
            .finish_non_exhaustive()
    }
}
impl CompiledPolicy {
    pub fn compile(policy: SensitivePolicy) -> Result<Self, ProcessingError> {
        let exact_indices = policy
            .exact_rules()
            .iter()
            .enumerate()
            .filter_map(|(i, r)| r.enabled.then_some(i))
            .collect::<Vec<_>>();
        let exact_matcher = if exact_indices.is_empty() {
            None
        } else {
            Some(
                AhoCorasickBuilder::new()
                    // Keep compilation predictable for the fixed snapshot budget.
                    .kind(Some(AhoCorasickKind::ContiguousNFA))
                    .dense_depth(0)
                    .match_kind(MatchKind::Standard)
                    .build(
                        exact_indices
                            .iter()
                            .map(|i| policy.exact_rules()[*i].original.expose()),
                    )
                    .map_err(|_| ProcessingError::MatcherUnavailable)?,
            )
        };
        // Force enabled static regex compilation during snapshot preparation.
        for rule in policy.presets().iter().filter(|r| r.enabled) {
            rule.rule_id.patterns();
        }
        Ok(Self {
            policy,
            exact_matcher,
            exact_indices,
        })
    }
    pub fn policy(&self) -> &SensitivePolicy {
        &self.policy
    }
    pub fn has_exact_matcher(&self) -> bool {
        self.exact_matcher.is_some()
    }
    pub fn memory_usage(&self) -> usize {
        self.policy.memory_usage()
            + self.exact_indices.capacity() * std::mem::size_of::<usize>()
            + self
                .exact_matcher
                .as_ref()
                .map_or(0, AhoCorasick::memory_usage)
            + std::mem::size_of::<Self>()
    }

    /// Conservative reservation for the sparse trie, suffix-match lists, and
    /// contiguous projection while building. The final charge uses memory_usage.
    /// This measures admitted containers/buffers, not allocator or process RSS.
    pub fn compilation_reservation_bytes(policy: &SensitivePolicy) -> Option<usize> {
        let mut bytes = 0_usize;
        let mut patterns = 0_usize;
        for rule in policy.exact_rules().iter().filter(|rule| rule.enabled) {
            bytes = bytes.checked_add(rule.original.expose().len())?;
            patterns += 1;
        }
        let automaton = if patterns == 0 {
            0
        } else {
            bytes.checked_add(4)?.checked_mul(256 + 16 * patterns)?
        };
        policy
            .memory_usage()
            .checked_mul(16)?
            .checked_add(automaton)?
            .checked_add(64 * 1024)
    }

    pub fn protect(
        &self,
        texts: &[&str],
        limits: TextLimits,
        cancelled: impl Fn() -> bool,
    ) -> Result<ProtectionResult, ProtectionFailure> {
        self.protect_with_target(texts, limits, &cancelled, |rule, original| match rule {
            ActiveRule::Exact(rule) => Ok(rule.final_target.clone()),
            ActiveRule::Preset(rule) => rule
                .hash
                .target(original, Some(rule.rule_id))
                .map_err(|_| ProcessingError::Internal),
        })
    }

    /// A digest seam stays private; synthetic collision tests do not need to
    /// manufacture a real SHA-256 collision or expose algorithm selection.
    fn protect_with_target(
        &self,
        texts: &[&str],
        limits: TextLimits,
        cancelled: &impl Fn() -> bool,
        target: impl Fn(ActiveRule<'_>, &str) -> Result<SensitiveText, ProcessingError>,
    ) -> Result<ProtectionResult, ProtectionFailure> {
        let mut counts = Counts::new(self);
        let result = self.prepare(texts, limits, cancelled, &target, &mut counts);
        match result {
            Ok((texts, restore_map)) => Ok(ProtectionResult {
                texts,
                stats: counts.stats(restore_map.len() as u64),
                restore_map,
            }),
            Err(error) => {
                // No output or mapping is published on failure. Candidates are
                // observations; planned replacements are not performed facts.
                for rule in &mut counts.rules {
                    rule.replacements = 0;
                }
                Err(ProtectionFailure {
                    error,
                    stats: counts.stats(0),
                })
            }
        }
    }

    fn prepare(
        &self,
        texts: &[&str],
        limits: TextLimits,
        cancelled: &impl Fn() -> bool,
        target: &impl Fn(ActiveRule<'_>, &str) -> Result<SensitiveText, ProcessingError>,
        counts: &mut Counts,
    ) -> Result<(Vec<Option<SensitiveText>>, RestoreMap), ProcessingError> {
        check_cancelled(cancelled)?;
        let input_bytes = texts
            .iter()
            .try_fold(0_usize, |sum, text| sum.checked_add(text.len()))
            .filter(|sum| *sum <= limits.max_input_bytes)
            .ok_or(ProcessingError::LimitExceeded(BudgetKind::InputBytes))?;
        if !self.policy.is_enabled() {
            if input_bytes > limits.max_output_bytes {
                return Err(ProcessingError::LimitExceeded(BudgetKind::OutputBytes));
            }
            return Ok((texts.iter().map(|_| None).collect(), RestoreMap::default()));
        }

        let mut scans = Vec::with_capacity(texts.len());
        for text in texts {
            check_cancelled(cancelled)?;
            let mut candidates = Vec::new();
            if let Some(matcher) = &self.exact_matcher {
                for matched in matcher.find_overlapping_iter(text) {
                    check_cancelled(cancelled)?;
                    let rule = 7 + self.exact_indices[matched.pattern().as_usize()];
                    counts.add(rule)?;
                    candidates.push(Candidate {
                        start: matched.start(),
                        end: matched.end(),
                        rule,
                        priority: 0,
                    });
                }
            }
            for preset in self.policy.presets().iter().filter(|r| r.enabled) {
                for regex in preset.rule_id.patterns() {
                    let mut from = 0;
                    while let Some(capture) = regex.captures_at(text, from) {
                        check_cancelled(cancelled)?;
                        let matched = capture.get(1).ok_or(ProcessingError::Internal)?;
                        let rule = preset.rule_id as usize;
                        counts.add(rule)?;
                        candidates.push(Candidate {
                            start: matched.start(),
                            end: matched.end(),
                            rule,
                            priority: rule + 1,
                        });
                        // Advance one Unicode scalar from the credential start,
                        // retaining delimiters and enumerating overlapping tokens.
                        from = matched.start()
                            + text[matched.start()..]
                                .chars()
                                .next()
                                .ok_or(ProcessingError::Internal)?
                                .len_utf8();
                    }
                }
            }
            scans.push(candidates);
        }
        if counts
            .rules
            .iter()
            .any(|r| r.action == RuleAction::Block && r.candidates > 0)
        {
            return Err(ProcessingError::Blocked);
        }

        let mut mapping = MappingBuilder::default();
        let mut plans = Vec::with_capacity(texts.len());
        let mut final_bytes = 0_usize;
        for (text, candidates) in texts.iter().zip(scans) {
            check_cancelled(cancelled)?;
            let selected = resolve(candidates)?;
            let mut field_bytes = text.len();
            let mut patches = Vec::with_capacity(selected.len());
            for candidate in selected {
                check_cancelled(cancelled)?;
                let original = &text[candidate.start..candidate.end];
                let target = target(self.active_rule(candidate.rule), original)?;
                if target.expose().is_empty() || target.expose().len() > MAX_TARGET_BYTES {
                    return Err(ProcessingError::Internal);
                }
                let index = mapping.insert(original, target)?;
                field_bytes = field_bytes
                    .checked_sub(original.len())
                    .and_then(|n| n.checked_add(mapping.target(index).len()))
                    .ok_or(ProcessingError::LimitExceeded(BudgetKind::OutputBytes))?;
                patches.push((candidate, index));
            }
            final_bytes = final_bytes
                .checked_add(field_bytes)
                .ok_or(ProcessingError::LimitExceeded(BudgetKind::OutputBytes))?;
            plans.push((field_bytes, patches));
        }
        if final_bytes > limits.max_output_bytes {
            return Err(ProcessingError::LimitExceeded(BudgetKind::OutputBytes));
        }
        let mut output = Vec::with_capacity(texts.len());
        for (text, (field_bytes, patches)) in texts.iter().zip(plans) {
            check_cancelled(cancelled)?;
            if patches.is_empty() {
                output.push(None);
                continue;
            }
            let mut field = zeroize::Zeroizing::new(String::with_capacity(field_bytes));
            let mut from = 0;
            for (candidate, index) in patches {
                check_cancelled(cancelled)?;
                field.push_str(&text[from..candidate.start]);
                field.push_str(mapping.target(index));
                from = candidate.end;
                counts.rules[candidate.rule].replacements += 1;
            }
            field.push_str(&text[from..]);
            output.push(Some(SensitiveText::from_buffer(field)));
        }
        check_cancelled(cancelled)?;
        Ok((output, mapping.finish()?))
    }

    fn active_rule(&self, slot: usize) -> ActiveRule<'_> {
        if slot < 7 {
            ActiveRule::Preset(&self.policy.presets()[slot])
        } else {
            ActiveRule::Exact(&self.policy.exact_rules()[slot - 7])
        }
    }
}

#[derive(Clone, Copy)]
enum ActiveRule<'a> {
    Exact(&'a ExactRule),
    Preset(&'a PresetRule),
}

struct Counts {
    rules: Vec<RuleSummary>,
    total: usize,
}
impl Counts {
    fn new(compiled: &CompiledPolicy) -> Self {
        let rules = compiled
            .policy
            .presets()
            .iter()
            .map(|r| RuleSummary {
                rule_id: RuleId::Preset(r.rule_id),
                action: r.action,
                candidates: 0,
                replacements: 0,
            })
            .chain(compiled.policy.exact_rules().iter().map(|r| RuleSummary {
                rule_id: RuleId::Exact(r.id.clone()),
                action: r.action,
                candidates: 0,
                replacements: 0,
            }))
            .collect();
        Self { rules, total: 0 }
    }
    fn add(&mut self, rule: usize) -> Result<(), ProcessingError> {
        if self.total == MAX_CANDIDATES {
            return Err(ProcessingError::LimitExceeded(BudgetKind::Candidates));
        }
        self.total += 1;
        self.rules[rule].candidates += 1;
        Ok(())
    }
    fn stats(&self, mappings: u64) -> ProtectionStats {
        let rules = self
            .rules
            .iter()
            .filter(|r| r.candidates > 0)
            .cloned()
            .collect::<Vec<_>>();
        ProtectionStats {
            candidates: self.total as u64,
            replacements: rules.iter().map(|r| r.replacements).sum(),
            mappings,
            rules,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sensitive_content::{HashConfig, PolicyDraft, PresetId};

    #[test]
    fn sensitive_content_synthetic_digest_collision_refuses_the_entire_request() {
        let mut draft = PolicyDraft::default();
        let preset = &mut draft.presets[PresetId::GitlabToken as usize];
        preset.enabled = true;
        preset.hash = HashConfig::default();
        let compiled =
            CompiledPolicy::compile(SensitivePolicy::from_draft(draft).unwrap().0).unwrap();
        let text = format!("glpat-{} glpat-{}", "a".repeat(20), "b".repeat(20));
        let failure = compiled
            .protect_with_target(
                &[&text],
                TextLimits {
                    max_input_bytes: 1024,
                    max_output_bytes: 1024,
                },
                &|| false,
                |_, _| Ok("injected truncated digest".into()),
            )
            .unwrap_err();
        assert_eq!(failure.error, ProcessingError::ReplacementCollision);
        assert_eq!(failure.stats.candidates, 2);
        assert_eq!(failure.stats.replacements, 0);
        assert_eq!(failure.stats.mappings, 0);
    }
}
