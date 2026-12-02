use cyder_domain::sensitive_content::{BudgetKind, ProcessingError, RestoreMap, SensitiveText};
use zeroize::Zeroizing;

use super::StreamRestoreError;

#[derive(Debug)]
pub struct FragmentOutput {
    pub text: SensitiveText,
    pub restorations: u64,
}
/// Only the possible proper target-prefix suffix survives a call.
#[derive(Default)]
pub struct TextFragments {
    tail: Zeroizing<String>,
    utf8: Zeroizing<Vec<u8>>,
    finished: bool,
    failed: bool,
}
impl std::fmt::Debug for TextFragments {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextFragments")
            .field("pending_bytes", &self.pending_bytes())
            .field("finished", &self.finished)
            .finish()
    }
}
impl TextFragments {
    pub fn pending_bytes(&self) -> usize {
        self.tail.len() + self.utf8.len()
    }
    pub fn memory_usage(&self) -> usize {
        self.tail.capacity() + self.utf8.capacity()
    }
    pub fn push(
        &mut self,
        chunk: &str,
        mapping: &RestoreMap,
        max_output: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<FragmentOutput, StreamRestoreError> {
        let result = self.push_inner(chunk, mapping, max_output, cancelled);
        if result.is_err() {
            self.cancel();
        }
        result
    }
    fn push_inner(
        &mut self,
        chunk: &str,
        mapping: &RestoreMap,
        max_output: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<FragmentOutput, StreamRestoreError> {
        if self.finished || !self.utf8.is_empty() {
            return Err(StreamRestoreError::Inconsistent);
        }
        self.project(chunk, false, mapping, max_output, cancelled)
    }
    fn project(
        &mut self,
        chunk: &str,
        finished: bool,
        mapping: &RestoreMap,
        max_output: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<FragmentOutput, StreamRestoreError> {
        let input = if self.tail.is_empty() {
            None
        } else {
            Some(Zeroizing::new(format!("{}{chunk}", self.tail.as_str())))
        };
        let source = input.as_deref().map_or(chunk, |text| text.as_str());
        let result = mapping.restore_prefix(source, finished, max_output, &cancelled)?;
        let tail = &source[result.consumed_bytes..];
        if tail.len() > 255 || tail.len() > mapping.max_target_bytes().saturating_sub(1) {
            return Err(StreamRestoreError::Inconsistent);
        }
        let output = result
            .text
            .unwrap_or_else(|| SensitiveText::new(source[..result.consumed_bytes].to_owned()));
        self.tail = Zeroizing::new(tail.to_owned());
        self.finished = finished;
        Ok(FragmentOutput {
            text: output,
            restorations: result.restorations,
        })
    }
    /// Lower byte boundaries may split a UTF-8 scalar; retain only its incomplete
    /// bytes in addition to the marker suffix. SSE adapters normally pass str.
    pub fn push_bytes(
        &mut self,
        chunk: &[u8],
        mapping: &RestoreMap,
        max_output: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<FragmentOutput, StreamRestoreError> {
        let result = self.push_bytes_inner(chunk, mapping, max_output, cancelled);
        if result.is_err() {
            self.cancel();
        }
        result
    }
    fn push_bytes_inner(
        &mut self,
        chunk: &[u8],
        mapping: &RestoreMap,
        max_output: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<FragmentOutput, StreamRestoreError> {
        if self.finished {
            return Err(StreamRestoreError::Inconsistent);
        }
        let mut bytes = Zeroizing::new(Vec::with_capacity(
            self.utf8
                .len()
                .checked_add(chunk.len())
                .ok_or(StreamRestoreError::InvalidUtf8)?,
        ));
        bytes.extend_from_slice(&self.utf8);
        bytes.extend_from_slice(chunk);
        let valid = match std::str::from_utf8(&bytes) {
            Ok(_) => bytes.len(),
            Err(error) if error.error_len().is_none() => error.valid_up_to(),
            Err(_) => return Err(StreamRestoreError::InvalidUtf8),
        };
        if bytes.len() - valid > 3 {
            return Err(StreamRestoreError::InvalidUtf8);
        }
        self.utf8 = Zeroizing::new(bytes[valid..].to_vec());
        self.project(
            std::str::from_utf8(&bytes[..valid]).map_err(|_| StreamRestoreError::InvalidUtf8)?,
            false,
            mapping,
            max_output,
            cancelled,
        )
    }
    pub fn finish(
        &mut self,
        mapping: &RestoreMap,
        max_output: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<FragmentOutput, StreamRestoreError> {
        let result = self.finish_inner(mapping, max_output, cancelled);
        if result.is_err() {
            self.cancel();
        }
        result
    }
    fn finish_inner(
        &mut self,
        mapping: &RestoreMap,
        max_output: usize,
        cancelled: impl Fn() -> bool,
    ) -> Result<FragmentOutput, StreamRestoreError> {
        if self.failed {
            return Err(StreamRestoreError::Inconsistent);
        }
        if !self.utf8.is_empty() {
            return Err(StreamRestoreError::InvalidUtf8);
        }
        if self.finished {
            return Ok(FragmentOutput {
                text: "".into(),
                restorations: 0,
            });
        }
        self.project("", true, mapping, max_output, cancelled)
    }
    pub fn cancel(&mut self) {
        self.tail = Zeroizing::new(String::new());
        self.utf8 = Zeroizing::new(Vec::new());
        self.finished = true;
        self.failed = true;
    }
}

pub(super) fn append(output: &mut String, text: &str, limit: usize) -> Result<(), ProcessingError> {
    if output
        .len()
        .checked_add(text.len())
        .is_none_or(|n| n > limit)
    {
        return Err(ProcessingError::LimitExceeded(BudgetKind::OutputBytes));
    }
    if output.capacity() - output.len() < text.len() {
        output.reserve_exact(text.len());
    }
    output.push_str(text);
    Ok(())
}
