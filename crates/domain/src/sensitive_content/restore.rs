use std::{collections::HashMap, fmt};

use aho_corasick::{AhoCorasick, AhoCorasickBuilder, Input, MatchKind};

use super::{
    SensitiveText,
    limits::*,
    replacement::{BudgetKind, ProcessingError, check_cancelled},
};

#[derive(Clone)]
pub(crate) struct MappingEntry {
    pub original: SensitiveText,
    pub target: SensitiveText,
}

#[derive(Default)]
pub(crate) struct MappingBuilder {
    entries: Vec<MappingEntry>,
    // Only targets are duplicated in this bounded index; both copies zeroize.
    index: HashMap<SensitiveText, usize>,
    bytes: usize,
}
impl MappingBuilder {
    pub fn insert(
        &mut self,
        original: &str,
        target: SensitiveText,
    ) -> Result<usize, ProcessingError> {
        if let Some(&index) = self.index.get(&target) {
            if self.entries[index].original.expose() != original {
                return Err(ProcessingError::ReplacementCollision);
            }
            return Ok(index);
        }
        if self.entries.len() == MAX_MAPPINGS {
            return Err(ProcessingError::LimitExceeded(BudgetKind::Mappings));
        }
        let added = original
            .len()
            .checked_add(target.expose().len())
            .ok_or(ProcessingError::LimitExceeded(BudgetKind::MappingBytes))?;
        let bytes = self
            .bytes
            .checked_add(added)
            .filter(|bytes| *bytes <= MAX_MAPPING_BYTES)
            .ok_or(ProcessingError::LimitExceeded(BudgetKind::MappingBytes))?;
        let index = self.entries.len();
        self.index.insert(target.clone(), index);
        self.entries.push(MappingEntry {
            original: original.into(),
            target,
        });
        self.bytes = bytes;
        Ok(index)
    }
    pub fn target(&self, index: usize) -> &str {
        self.entries[index].target.expose()
    }
    pub fn finish(self) -> Result<RestoreMap, ProcessingError> {
        // The temporary index does not survive request planning.
        let Self {
            entries,
            index,
            bytes,
        } = self;
        drop(index);
        let max_target_bytes = entries
            .iter()
            .map(|e| e.target.expose().len())
            .max()
            .unwrap_or(0);
        let matcher = if entries.is_empty() {
            None
        } else {
            Some(
                AhoCorasickBuilder::new()
                    .match_kind(MatchKind::Standard)
                    .build(entries.iter().map(|e| e.target.expose()))
                    .map_err(|_| ProcessingError::MatcherUnavailable)?,
            )
        };
        Ok(RestoreMap {
            prefix_index: {
                let mut indices = (0..entries.len()).collect::<Vec<_>>();
                indices.sort_unstable_by(|a, b| {
                    entries[*a].target.expose().cmp(entries[*b].target.expose())
                });
                indices
            },
            entries,
            matcher,
            bytes,
            max_target_bytes,
        })
    }
}

impl std::hash::Hash for SensitiveText {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(self.expose(), state);
    }
}

/// Only actual replacement mappings from this request. Never consults a policy,
/// database, previous response, or another request during restoration.
#[derive(Default)]
pub struct RestoreMap {
    entries: Vec<MappingEntry>,
    matcher: Option<AhoCorasick>,
    bytes: usize,
    max_target_bytes: usize,
    prefix_index: Vec<usize>,
}
impl fmt::Debug for RestoreMap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RestoreMap")
            .field("count", &self.entries.len())
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct RestorationResult {
    /// None means callers preserve the original field and its encoding.
    pub text: Option<SensitiveText>,
    pub restorations: u64,
}
#[derive(Debug)]
pub struct PrefixRestoration {
    pub text: Option<SensitiveText>,
    pub consumed_bytes: usize,
    pub restorations: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct PrefixVisit {
    pub consumed_bytes: usize,
    pub restorations: u64,
}

impl RestoreMap {
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn mapping_bytes(&self) -> usize {
        self.bytes
    }
    pub fn max_target_bytes(&self) -> usize {
        self.max_target_bytes
    }
    pub fn memory_usage(&self) -> usize {
        self.entries.capacity() * std::mem::size_of::<MappingEntry>()
            + self
                .entries
                .iter()
                .map(|e| e.original.capacity() + e.target.capacity())
                .sum::<usize>()
            + self.matcher.as_ref().map_or(0, AhoCorasick::memory_usage)
            + self.prefix_index.capacity() * std::mem::size_of::<usize>()
    }

    pub fn restore(
        &self,
        text: &str,
        max_output_bytes: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<RestorationResult, ProcessingError> {
        let result = self.restore_prefix(text, true, max_output_bytes, cancelled)?;
        Ok(RestorationResult {
            text: result.text,
            restorations: result.restorations,
        })
    }

    /// Longest proper target-prefix suffix, using a sorted index without
    /// allocating prefix strings or consulting any policy outside this map.
    fn pending_suffix(&self, text: &str) -> usize {
        let mut minimum = text
            .len()
            .saturating_sub(self.max_target_bytes.saturating_sub(1));
        while !text.is_char_boundary(minimum) {
            minimum += 1;
        }
        for (offset, _) in text[minimum..].char_indices() {
            let start = minimum + offset;
            let suffix = &text[start..];
            let i = self
                .prefix_index
                .partition_point(|i| self.entries[*i].target.expose() < suffix);
            for index in self
                .prefix_index
                .get(i..)
                .unwrap_or_default()
                .iter()
                .take(2)
            {
                let target = self.entries[*index].target.expose();
                if target.len() > suffix.len() && target.starts_with(suffix) {
                    return suffix.len();
                }
            }
        }
        0
    }
    /// Release an unambiguous original-input prefix. A complete shorter marker
    /// is withheld when it may become a longer marker across the next chunk.
    /// Matches beginning before a potential suffix consume that suffix, keeping
    /// the same leftmost/longest semantics as non-stream restoration.
    pub fn restore_prefix(
        &self,
        text: &str,
        finished: bool,
        max_output_bytes: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<PrefixRestoration, ProcessingError> {
        let mut output = zeroize::Zeroizing::new(String::new());
        let mut changed = false;
        let visit = self.visit_prefix(text, finished, cancelled, |range, recovered| {
            if let Some(original) = recovered {
                if !changed {
                    append_bounded(&mut output, &text[..range.start], max_output_bytes)?;
                    changed = true;
                }
                append_bounded(&mut output, original, max_output_bytes)?;
            } else if changed {
                append_bounded(&mut output, &text[range], max_output_bytes)?;
            }
            Ok(())
        })?;
        if !changed && visit.consumed_bytes > max_output_bytes {
            return Err(ProcessingError::LimitExceeded(BudgetKind::OutputBytes));
        }
        Ok(PrefixRestoration {
            text: changed.then(|| SensitiveText::from_buffer(output)),
            consumed_bytes: visit.consumed_bytes,
            restorations: visit.restorations,
        })
    }

    /// Project original-input ranges without allocating a match list. A sink
    /// receives None for unchanged input and Some(original) for a single actual
    /// mapping. Returned originals are never scanned again.
    pub fn visit_prefix(
        &self,
        text: &str,
        finished: bool,
        cancelled: impl Fn() -> bool,
        mut visit: impl FnMut(std::ops::Range<usize>, Option<&str>) -> Result<(), ProcessingError>,
    ) -> Result<PrefixVisit, ProcessingError> {
        check_cancelled(&cancelled)?;
        let Some(matcher) = &self.matcher else {
            visit(0..text.len(), None)?;
            return Ok(PrefixVisit {
                consumed_bytes: text.len(),
                restorations: 0,
            });
        };
        let (mut cursor, mut restorations) = (0, 0_u64);
        let mut cut = if finished {
            text.len()
        } else {
            text.len() - self.pending_suffix(text)
        };
        loop {
            check_cancelled(&cancelled)?;
            let Some(first) = matcher.find(Input::new(text).span(cursor..text.len())) else {
                break;
            };
            let end = first
                .start()
                .saturating_add(self.max_target_bytes)
                .min(text.len());
            let best = matcher
                .find_overlapping_iter(Input::new(text).span(cursor..end))
                .min_by_key(|m| (m.start(), std::cmp::Reverse(m.len()), m.pattern()))
                .ok_or(ProcessingError::Internal)?;
            if best.start() >= cut {
                break;
            }
            if cursor < best.start() {
                visit(cursor..best.start(), None)?;
            }
            visit(
                best.start()..best.end(),
                Some(self.entries[best.pattern().as_usize()].original.expose()),
            )?;
            restorations = restorations
                .checked_add(1)
                .ok_or(ProcessingError::Internal)?;
            cursor = best.end();
            if cursor > cut {
                cut = if finished {
                    text.len()
                } else {
                    text.len() - self.pending_suffix(&text[cursor..])
                };
            }
        }
        if cursor < cut {
            visit(cursor..cut, None)?;
        }
        Ok(PrefixVisit {
            consumed_bytes: cut,
            restorations,
        })
    }
}

fn append_bounded(output: &mut String, text: &str, limit: usize) -> Result<(), ProcessingError> {
    let required = output
        .len()
        .checked_add(text.len())
        .filter(|len| *len <= limit)
        .ok_or(ProcessingError::LimitExceeded(BudgetKind::OutputBytes))?;
    if output.capacity() - output.len() < text.len() {
        // Exact growth for every match makes cumulative allocation quadratic
        // on dense responses. Geometric growth remains capped by the caller's
        // output reservation and requires only logarithmically many reallocs.
        let capacity = required.max(output.capacity().saturating_mul(2)).min(limit);
        output.reserve_exact(capacity - output.len());
    }
    output.push_str(text);
    Ok(())
}
