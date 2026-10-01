//! Patch only eligible wire values. Untouched JSON subtrees keep their original
//! lexemes, including large numbers, escaped strings, and signed/media parts.
use super::{StreamRestoreError, events::StreamLimits};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    io::{self, Write},
};
use zeroize::Zeroizing;

/// Reuse field-scoped token projection for a non-SSE final JSON body. The
/// explicit change set comes from TextPlan, never from arbitrary tree diffing.
pub(in crate::sensitive_content) fn project_json(
    raw: &str,
    value: &Value,
    changed: &HashSet<String>,
    limit: usize,
    cancel: &dyn Fn() -> bool,
) -> Result<Zeroizing<Vec<u8>>, StreamRestoreError> {
    struct Count<'a> {
        bytes: usize,
        limit: usize,
        cancel: &'a dyn Fn() -> bool,
    }
    impl Write for Count<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if (self.cancel)() {
                return Err(io::Error::other("cancelled"));
            }
            self.bytes = self
                .bytes
                .checked_add(bytes.len())
                .filter(|n| *n <= self.limit)
                .ok_or_else(|| io::Error::other("body bound"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let removed = HashMap::new();
    let mut count = Count {
        bytes: 0,
        limit,
        cancel,
    };
    rewrite(raw, value, "", changed, &removed, &mut count, cancel)?;
    if cancel() {
        return Err(cyder_domain::sensitive_content::ProcessingError::Cancelled.into());
    }
    let mut result = Zeroizing::new(Vec::with_capacity(count.bytes));
    rewrite(raw, value, "", changed, &removed, &mut *result, cancel)?;
    if result.len() != count.bytes {
        return Err(StreamRestoreError::Inconsistent);
    }
    Ok(result)
}

pub(super) fn project(
    raw: &str,
    value: &Value,
    changed: &HashSet<String>,
    removed: &HashMap<String, HashSet<usize>>,
    limits: StreamLimits,
    max_data: usize,
    cancel: &dyn Fn() -> bool,
) -> Result<String, StreamRestoreError> {
    let mut count = Counter {
        bytes: 0,
        wire_bytes: 7,
        line: 6,
        max_data,
        line_limit: limits.line_limit_bytes,
        cancel,
    };
    rewrite(raw, value, "", changed, removed, &mut count, cancel)?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(count.bytes));
    rewrite(raw, value, "", changed, removed, &mut *bytes, cancel)?;
    String::from_utf8(std::mem::take(&mut *bytes)).map_err(|error| {
        let _bytes = Zeroizing::new(error.into_bytes());
        StreamRestoreError::InvalidUtf8
    })
}
pub(super) fn encode(
    value: &impl serde::Serialize,
    limits: StreamLimits,
    max_wire: usize,
) -> Result<String, StreamRestoreError> {
    let mut counter = Counter {
        bytes: 0,
        wire_bytes: 7,
        line: 6,
        max_data: max_wire,
        line_limit: limits.line_limit_bytes,
        cancel: &|| false,
    };
    serde_json::to_writer(&mut counter, value).map_err(|_| StreamRestoreError::TransportBytes)?;
    let mut bytes = Zeroizing::new(Vec::with_capacity(counter.bytes));
    serde_json::to_writer(&mut *bytes, value).map_err(|_| StreamRestoreError::InvalidJson)?;
    String::from_utf8(std::mem::take(&mut *bytes)).map_err(|error| {
        let _bytes = Zeroizing::new(error.into_bytes());
        StreamRestoreError::InvalidUtf8
    })
}
struct Counter<'a> {
    bytes: usize,
    wire_bytes: usize,
    line: usize,
    max_data: usize,
    line_limit: usize,
    cancel: &'a dyn Fn() -> bool,
}
impl Write for Counter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if (self.cancel)() {
            return Err(io::Error::other("cancelled"));
        }
        self.bytes = self
            .bytes
            .checked_add(bytes.len())
            .ok_or_else(|| io::Error::other("output bound"))?;
        self.wire_bytes = self
            .wire_bytes
            .checked_add(bytes.len())
            .and_then(|n| n.checked_add(bytes.iter().filter(|b| **b == b'\n').count() * 6))
            .filter(|n| *n <= self.max_data)
            .ok_or_else(|| io::Error::other("event bound"))?;
        for segment in bytes.split_inclusive(|b| *b == b'\n') {
            let newline = segment.last() == Some(&b'\n');
            self.line = self
                .line
                .checked_add(segment.len() - usize::from(newline))
                .filter(|n| *n <= self.line_limit)
                .ok_or_else(|| io::Error::other("line bound"))?;
            if newline {
                self.line = 6;
            }
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn rewrite(
    raw: &str,
    value: &Value,
    path: &str,
    changes: &HashSet<String>,
    removals: &HashMap<String, HashSet<usize>>,
    out: &mut impl Write,
    cancel: &dyn Fn() -> bool,
) -> Result<(), StreamRestoreError> {
    if cancel() {
        return Err(cyder_domain::sensitive_content::ProcessingError::Cancelled.into());
    }
    if changes.contains(path) {
        if path == "/sequence_number" {
            return serde_json::to_writer(out, value)
                .map_err(|_| StreamRestoreError::TransportBytes);
        }
        return native(raw, value, out, cancel);
    }
    if !changes.iter().any(|p| {
        p.strip_prefix(path)
            .is_some_and(|tail| tail.starts_with('/'))
    }) && !removals.keys().any(|p| {
        p == path
            || p.strip_prefix(path)
                .is_some_and(|tail| tail.starts_with('/'))
    }) {
        return write(out, raw);
    }
    let bytes = raw.as_bytes();
    let mut cursor = 0;
    whitespace(bytes, &mut cursor);
    match bytes.get(cursor) {
        Some(b'{') => {
            let map = value.as_object().ok_or(StreamRestoreError::Inconsistent)?;
            let mut seen = HashSet::new();
            let mut copied = 0;
            cursor += 1;
            loop {
                whitespace(bytes, &mut cursor);
                if bytes.get(cursor) == Some(&b'}') {
                    // The only new field is the coordinated Responses sequence.
                    let missing = map
                        .iter()
                        .filter(|(key, _)| !seen.contains(key.as_str()))
                        .collect::<Vec<_>>();
                    for (key, new_value) in missing {
                        if cursor > 1 && !seen.is_empty() {
                            write(out, ",")?;
                        }
                        serde_json::to_writer(&mut *out, key)
                            .map_err(|_| StreamRestoreError::TransportBytes)?;
                        write(out, ":")?;
                        serde_json::to_writer(&mut *out, new_value)
                            .map_err(|_| StreamRestoreError::TransportBytes)?;
                        seen.insert(key.as_str());
                    }
                    return write(out, &raw[copied..]);
                }
                let start = cursor;
                let end = string_end(bytes, start)?;
                cursor = end;
                let key = Zeroizing::new(
                    serde_json::from_str::<String>(&raw[start..end])
                        .map_err(|_| StreamRestoreError::InvalidJson)?,
                );
                let new_value = map
                    .get(key.as_str())
                    .ok_or(StreamRestoreError::Inconsistent)?;
                // Map keys are borrowed only from the projected object, never
                // from an allocated decoded source key.
                seen.insert(
                    map.get_key_value(key.as_str())
                        .ok_or(StreamRestoreError::Inconsistent)?
                        .0
                        .as_str(),
                );
                whitespace(bytes, &mut cursor);
                cursor += 1;
                whitespace(bytes, &mut cursor);
                let value_start = cursor;
                let value_end = value_end(bytes, value_start)?;
                write(out, &raw[copied..value_start])?;
                let next = format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"));
                rewrite(
                    &raw[value_start..value_end],
                    new_value,
                    &next,
                    changes,
                    removals,
                    out,
                    cancel,
                )?;
                copied = value_end;
                cursor = value_end;
                whitespace(bytes, &mut cursor);
                if bytes.get(cursor) == Some(&b',') {
                    cursor += 1;
                }
            }
        }
        Some(b'[') => {
            let values = value.as_array().ok_or(StreamRestoreError::Inconsistent)?;
            let removed = removals.get(path);
            let mut input_index = 0;
            let mut output_index = 0;
            write(out, &raw[..cursor + 1])?;
            cursor += 1;
            loop {
                whitespace(bytes, &mut cursor);
                if bytes.get(cursor) == Some(&b']') {
                    return write(out, &raw[cursor..]);
                }
                let start = cursor;
                let end = value_end(bytes, start)?;
                if !removed.is_some_and(|r| r.contains(&input_index)) {
                    if output_index > 0 {
                        write(out, ",")?;
                    }
                    rewrite(
                        &raw[start..end],
                        values
                            .get(output_index)
                            .ok_or(StreamRestoreError::Inconsistent)?,
                        &format!("{path}/{input_index}"),
                        changes,
                        removals,
                        out,
                        cancel,
                    )?;
                    output_index += 1;
                }
                input_index += 1;
                cursor = end;
                whitespace(bytes, &mut cursor);
                if bytes.get(cursor) == Some(&b',') {
                    cursor += 1;
                }
            }
        }
        _ => Err(StreamRestoreError::Inconsistent),
    }
}
/// Native business JSON changes only strings. Scalar number/boolean/null
/// lexemes and object keys are copied directly from the original wire slice.
fn native(
    raw: &str,
    value: &Value,
    out: &mut impl Write,
    cancel: &dyn Fn() -> bool,
) -> Result<(), StreamRestoreError> {
    if cancel() {
        return Err(cyder_domain::sensitive_content::ProcessingError::Cancelled.into());
    }
    let bytes = raw.as_bytes();
    let mut cursor = 0;
    whitespace(bytes, &mut cursor);
    match bytes.get(cursor) {
        Some(b'"') => {
            let text = value.as_str().ok_or(StreamRestoreError::Inconsistent)?;
            let unchanged = if let Ok(original) = serde_json::from_str::<&str>(raw) {
                original == text
            } else {
                let original = Zeroizing::new(
                    serde_json::from_str::<String>(raw)
                        .map_err(|_| StreamRestoreError::InvalidJson)?,
                );
                original.as_str() == text
            };
            if unchanged {
                write(out, raw)
            } else {
                serde_json::to_writer(out, text).map_err(|_| StreamRestoreError::TransportBytes)
            }
        }
        Some(b'{') => {
            let map = value.as_object().ok_or(StreamRestoreError::Inconsistent)?;
            let mut copied = 0;
            cursor += 1;
            loop {
                whitespace(bytes, &mut cursor);
                if bytes.get(cursor) == Some(&b'}') {
                    return write(out, &raw[copied..]);
                }
                let start = cursor;
                let end = string_end(bytes, start)?;
                cursor = end;
                let key = Zeroizing::new(
                    serde_json::from_str::<String>(&raw[start..end])
                        .map_err(|_| StreamRestoreError::InvalidJson)?,
                );
                whitespace(bytes, &mut cursor);
                cursor += 1;
                whitespace(bytes, &mut cursor);
                let start = cursor;
                let end = value_end(bytes, start)?;
                write(out, &raw[copied..start])?;
                native(
                    &raw[start..end],
                    map.get(key.as_str())
                        .ok_or(StreamRestoreError::Inconsistent)?,
                    out,
                    cancel,
                )?;
                copied = end;
                cursor = end;
                whitespace(bytes, &mut cursor);
                if bytes.get(cursor) == Some(&b',') {
                    cursor += 1;
                }
            }
        }
        Some(b'[') => {
            let values = value.as_array().ok_or(StreamRestoreError::Inconsistent)?;
            let mut index = 0;
            let mut copied = 0;
            cursor += 1;
            loop {
                whitespace(bytes, &mut cursor);
                if bytes.get(cursor) == Some(&b']') {
                    return write(out, &raw[copied..]);
                }
                let start = cursor;
                let end = value_end(bytes, start)?;
                write(out, &raw[copied..start])?;
                native(
                    &raw[start..end],
                    values.get(index).ok_or(StreamRestoreError::Inconsistent)?,
                    out,
                    cancel,
                )?;
                copied = end;
                cursor = end;
                index += 1;
                whitespace(bytes, &mut cursor);
                if bytes.get(cursor) == Some(&b',') {
                    cursor += 1;
                }
            }
        }
        _ => write(out, raw),
    }
}
fn write(out: &mut impl Write, text: &str) -> Result<(), StreamRestoreError> {
    out.write_all(text.as_bytes())
        .map_err(|_| StreamRestoreError::TransportBytes)
}
fn whitespace(bytes: &[u8], cursor: &mut usize) {
    while bytes.get(*cursor).is_some_and(u8::is_ascii_whitespace) {
        *cursor += 1;
    }
}
fn string_end(bytes: &[u8], start: usize) -> Result<usize, StreamRestoreError> {
    let mut cursor = start + 1;
    while let Some(byte) = bytes.get(cursor) {
        if *byte == b'"' {
            return Ok(cursor + 1);
        }
        if *byte == b'\\' {
            cursor += 1;
        }
        cursor += 1;
    }
    Err(StreamRestoreError::InvalidJson)
}
/// Input was validated by serde_json before this token-range scan.
fn value_end(bytes: &[u8], start: usize) -> Result<usize, StreamRestoreError> {
    if bytes.get(start) == Some(&b'"') {
        return string_end(bytes, start);
    }
    if matches!(bytes.get(start), Some(b'{' | b'[')) {
        let mut depth = 0;
        let mut cursor = start;
        while let Some(byte) = bytes.get(cursor) {
            match byte {
                b'"' => {
                    cursor = string_end(bytes, cursor)?;
                    continue;
                }
                b'{' | b'[' => depth += 1,
                b'}' | b']' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(cursor + 1);
                    }
                }
                _ => {}
            }
            cursor += 1;
        }
        return Err(StreamRestoreError::InvalidJson);
    }
    let mut cursor = start;
    while bytes
        .get(cursor)
        .is_some_and(|b| !b.is_ascii_whitespace() && !matches!(b, b',' | b'}' | b']'))
    {
        cursor += 1;
    }
    if cursor == start {
        Err(StreamRestoreError::InvalidJson)
    } else {
        Ok(cursor)
    }
}
pub(super) fn pointer<'a>(raw: &'a str, path: &str) -> Result<&'a str, StreamRestoreError> {
    let mut current = raw;
    for token in path
        .strip_prefix('/')
        .ok_or(StreamRestoreError::Inconsistent)?
        .split('/')
    {
        let bytes = current.as_bytes();
        let mut cursor = 0;
        whitespace(bytes, &mut cursor);
        match bytes.get(cursor) {
            Some(b'{') => {
                cursor += 1;
                let mut found = None;
                loop {
                    whitespace(bytes, &mut cursor);
                    if bytes.get(cursor) == Some(&b'}') {
                        break;
                    }
                    let start = cursor;
                    let end = string_end(bytes, start)?;
                    let key = Zeroizing::new(
                        serde_json::from_str::<String>(&current[start..end])
                            .map_err(|_| StreamRestoreError::InvalidJson)?,
                    );
                    cursor = end;
                    whitespace(bytes, &mut cursor);
                    cursor += 1;
                    whitespace(bytes, &mut cursor);
                    let start = cursor;
                    let end = value_end(bytes, start)?;
                    if key.as_str() == token.replace("~1", "/").replace("~0", "~") {
                        found = Some(&current[start..end]);
                    }
                    cursor = end;
                    whitespace(bytes, &mut cursor);
                    if bytes.get(cursor) == Some(&b',') {
                        cursor += 1;
                    }
                }
                current = found.ok_or(StreamRestoreError::Inconsistent)?;
            }
            Some(b'[') => {
                let requested = token
                    .parse::<usize>()
                    .map_err(|_| StreamRestoreError::Inconsistent)?;
                cursor += 1;
                let mut index = 0;
                loop {
                    whitespace(bytes, &mut cursor);
                    if bytes.get(cursor) == Some(&b']') {
                        return Err(StreamRestoreError::Inconsistent);
                    }
                    let end = value_end(bytes, cursor)?;
                    if index == requested {
                        current = &current[cursor..end];
                        break;
                    }
                    cursor = end;
                    whitespace(bytes, &mut cursor);
                    if bytes.get(cursor) == Some(&b',') {
                        cursor += 1;
                    }
                    index += 1;
                }
            }
            _ => return Err(StreamRestoreError::Inconsistent),
        }
    }
    Ok(current)
}
pub(super) fn native_bytes(
    raw: &str,
    value: &Value,
    max: usize,
    sse: bool,
    cancel: &dyn Fn() -> bool,
) -> Result<usize, StreamRestoreError> {
    struct Size {
        bytes: usize,
        max: usize,
        sse: bool,
    }
    impl Write for Size {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let extra = if self.sse {
                bytes.iter().filter(|b| **b == b'\n').count() * 6
            } else {
                0
            };
            self.bytes = self
                .bytes
                .checked_add(bytes.len())
                .and_then(|n| n.checked_add(extra))
                .filter(|n| *n <= self.max)
                .ok_or_else(|| io::Error::other("output bound"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Size { bytes: 0, max, sse };
    native(raw, value, &mut counter, cancel)?;
    Ok(counter.bytes)
}
