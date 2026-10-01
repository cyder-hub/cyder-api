use std::{fmt, io, sync::Arc};

use cyder_domain::sensitive_content::{BudgetKind, ProcessingError, SensitiveText, limits::*};
use serde::Serialize;
use serde_json::{Value, value::RawValue};
use zeroize::{Zeroize, Zeroizing};

use super::{SafeTextPath, TextAccessError, TextProtectionFailure};

#[derive(Clone)]
enum Step {
    Key(Arc<Zeroizing<String>>),
    Index(usize),
}
#[derive(Clone, Default)]
pub(super) struct Path(Vec<Step>);
impl fmt::Debug for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JsonPath([REDACTED])")
    }
}
impl Path {
    pub fn key(&self, key: &str) -> Self {
        let mut p = self.clone();
        p.0.push(Step::Key(Arc::new(Zeroizing::new(key.into()))));
        p
    }
    pub fn index(&self, i: usize) -> Self {
        let mut p = self.clone();
        p.0.push(Step::Index(i));
        p
    }
    pub fn get<'a>(&self, mut value: &'a Value) -> Option<&'a Value> {
        for step in &self.0 {
            value = match step {
                Step::Key(key) => value.get(key.as_str())?,
                Step::Index(i) => value.get(*i)?,
            };
        }
        Some(value)
    }
    fn get_mut<'a>(&self, mut value: &'a mut Value) -> Option<&'a mut Value> {
        for step in &self.0 {
            value = match step {
                Step::Key(key) => value.get_mut(key.as_str())?,
                Step::Index(i) => value.get_mut(*i)?,
            };
        }
        Some(value)
    }
    pub(super) fn pointer(&self) -> Zeroizing<String> {
        let mut result = Zeroizing::new(String::new());
        for step in &self.0 {
            result.push('/');
            match step {
                Step::Key(key) => {
                    for character in key.chars() {
                        match character {
                            '~' => result.push_str("~0"),
                            '/' => result.push_str("~1"),
                            character => result.push(character),
                        }
                    }
                }
                Step::Index(index) => result.push_str(&index.to_string()),
            }
        }
        result
    }
}
enum Destination {
    Direct(Path),
    Native(usize, Path),
    Encoded(usize, usize, usize),
}
#[derive(Clone, Copy)]
pub(super) enum JsonTextKind {
    ToolArguments,
    DeclaredOutput,
    ResultProbe,
}
struct Unit {
    destination: Destination,
    text: SensitiveText,
}
struct Native {
    path: Path,
    value: Value,
    changed: bool,
}
impl Drop for Native {
    fn drop(&mut self) {
        wipe(&mut self.value);
    }
}
struct Encoded {
    path: Path,
    source: SensitiveText,
    arguments: bool,
    changes: Vec<(usize, usize, SensitiveText)>,
    output_bytes: usize,
}
pub(super) fn wipe(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(values) => {
            for value in values {
                wipe(value);
            }
        }
        Value::Object(map) => {
            for (mut key, mut value) in std::mem::take(map) {
                key.zeroize();
                wipe(&mut value);
            }
        }
        _ => {}
    }
}
pub(super) struct TextPlan<'a> {
    units: Vec<Unit>,
    native: Vec<Native>,
    encoded: Vec<Encoded>,
    input_bytes: usize,
    max_input: usize,
    cancelled: &'a dyn Fn() -> bool,
}
impl<'a> TextPlan<'a> {
    pub fn new(max_input: usize, cancelled: &'a dyn Fn() -> bool) -> Self {
        Self {
            units: Vec::new(),
            native: Vec::new(),
            encoded: Vec::new(),
            input_bytes: 0,
            max_input,
            cancelled,
        }
    }
    pub fn texts(&self) -> Vec<&str> {
        self.units.iter().map(|unit| unit.text.expose()).collect()
    }
    fn check(&self) -> Result<(), TextProtectionFailure> {
        if (self.cancelled)() {
            Err(ProcessingError::Cancelled.into())
        } else {
            Ok(())
        }
    }
    fn add(
        &mut self,
        text: SensitiveText,
        destination: Destination,
    ) -> Result<(), TextProtectionFailure> {
        self.check()?;
        if text.expose().is_empty() {
            return Ok(());
        }
        self.input_bytes = self
            .input_bytes
            .checked_add(text.expose().len())
            .filter(|b| *b <= self.max_input)
            .ok_or_else(|| {
                TextProtectionFailure::from(ProcessingError::LimitExceeded(BudgetKind::InputBytes))
            })?;
        self.units.push(Unit { destination, text });
        Ok(())
    }
    fn add_borrowed(
        &mut self,
        text: &str,
        destination: Destination,
    ) -> Result<(), TextProtectionFailure> {
        if text.is_empty() {
            return Ok(());
        }
        if self
            .input_bytes
            .checked_add(text.len())
            .is_none_or(|b| b > self.max_input)
        {
            return Err(ProcessingError::LimitExceeded(BudgetKind::InputBytes).into());
        }
        self.add(text.into(), destination)
    }
    pub fn text(&mut self, root: &Value, path: Path) -> Result<(), TextProtectionFailure> {
        if let Some(text) = path.get(root).and_then(Value::as_str) {
            self.add_borrowed(text, Destination::Direct(path))?;
        }
        Ok(())
    }
    pub fn native_json(
        &mut self,
        root: &Value,
        path: Path,
        safe: SafeTextPath,
        arguments: bool,
    ) -> Result<(), TextProtectionFailure> {
        if let Some(value) = path.get(root) {
            if arguments {
                validate_depth(value, 0, safe, self.cancelled)?;
                json_size(value, MAX_TOOL_ARGUMENT_BYTES).map_err(|_| {
                    TextProtectionFailure::from(ProcessingError::LimitExceeded(
                        BudgetKind::InputBytes,
                    ))
                })?;
                let index = self.native.len();
                let native = Native {
                    path,
                    value: value.clone(),
                    changed: false,
                };
                self.walk_json(&native.value, Path::default(), Some(index), 0, safe)?;
                self.native.push(native);
            } else {
                self.walk_json(value, path, None, 0, safe)?;
            }
        }
        Ok(())
    }
    /// Validate JSON without building a Value tree, then decode only string
    /// value tokens. This preserves whitespace, keys, numeric precision and
    /// primitive lexemes even when adjacent text changes.
    pub fn encoded_json(
        &mut self,
        root: &Value,
        path: Path,
        safe: SafeTextPath,
        kind: JsonTextKind,
    ) -> Result<(), TextProtectionFailure> {
        self.check()?;
        let declared = !matches!(kind, JsonTextKind::ResultProbe);
        let arguments = matches!(kind, JsonTextKind::ToolArguments);
        let Some(value) = path.get(root) else {
            return Ok(());
        };
        let Some(text) = value.as_str() else {
            return Err(TextProtectionFailure::access(
                TextAccessError::InvalidStructure,
                safe,
            ));
        };
        if text.len() > self.max_input || (arguments && text.len() > MAX_TOOL_ARGUMENT_BYTES) {
            return Err(ProcessingError::LimitExceeded(BudgetKind::InputBytes).into());
        }
        let first = text.trim_start().as_bytes().first().copied();
        if !declared && !matches!(first, Some(b'{') | Some(b'[')) {
            return self.text(root, path);
        }
        if serde_json::from_str::<&RawValue>(text).is_err() {
            return if declared {
                Err(TextProtectionFailure::access(
                    TextAccessError::InvalidJson,
                    safe,
                ))
            } else {
                self.text(root, path)
            };
        }
        if exceeds_json_depth(text) {
            return Err(TextProtectionFailure::access(
                TextAccessError::JsonDepth,
                safe,
            ));
        }
        let index = self.encoded.len();
        let bytes = text.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            self.check()?;
            if bytes[i] != b'"' {
                i += 1;
                continue;
            }
            let start = i;
            i += 1;
            while bytes[i] != b'"' {
                if bytes[i] == b'\\' {
                    i += 1;
                }
                i += 1;
            }
            i += 1;
            let end = i;
            let mut next = i;
            while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                next += 1;
            }
            if bytes.get(next) == Some(&b':') {
                continue;
            } // object key
            // Escaped JSON bytes bound the decoded UTF-8 string allocation.
            if self
                .input_bytes
                .checked_add(end - start - 2)
                .is_none_or(|n| n > self.max_input)
            {
                // Exact decoded length may be shorter, so count it without
                // allocation rather than rejecting a legal escaped value.
                let decoded = decoded_string_size(&text[start..end]).map_err(|_| {
                    TextProtectionFailure::access(TextAccessError::InvalidJson, safe)
                })?;
                if self
                    .input_bytes
                    .checked_add(decoded)
                    .is_none_or(|n| n > self.max_input)
                {
                    return Err(ProcessingError::LimitExceeded(BudgetKind::InputBytes).into());
                }
            }
            let decoded: String = serde_json::from_str(&text[start..end])
                .map_err(|_| TextProtectionFailure::access(TextAccessError::InvalidJson, safe))?;
            self.add(
                SensitiveText::new(decoded),
                Destination::Encoded(index, start, end),
            )?;
        }
        self.encoded.push(Encoded {
            path,
            source: text.into(),
            arguments,
            changes: Vec::new(),
            output_bytes: 0,
        });
        Ok(())
    }
    fn walk_json(
        &mut self,
        value: &Value,
        path: Path,
        native: Option<usize>,
        depth: usize,
        safe: SafeTextPath,
    ) -> Result<(), TextProtectionFailure> {
        self.check()?;
        check_depth(value, depth, safe)?;
        match value {
            Value::String(text) => self.add_borrowed(
                text,
                match native {
                    Some(i) => Destination::Native(i, path),
                    None => Destination::Direct(path),
                },
            )?,
            Value::Array(values) => {
                for (i, value) in values.iter().enumerate() {
                    self.walk_json(value, path.index(i), native, depth + 1, safe)?;
                }
            }
            Value::Object(map) => {
                for (key, value) in map {
                    self.walk_json(value, path.key(key), native, depth + 1, safe)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    pub fn apply(
        self,
        root: &mut Value,
        texts: Vec<Option<SensitiveText>>,
        max_output: usize,
    ) -> Result<bool, TextProtectionFailure> {
        self.apply_inner(root, texts, max_output, true, &mut |_| {})
    }
    /// Byte projection preserves untouched raw JSON. Its caller checks the
    /// actual wire size before allocating the final body; a normalized Value
    /// size cannot stand in for the original numeric/whitespace lexemes.
    pub(super) fn apply_for_wire(
        self,
        root: &mut Value,
        texts: Vec<Option<SensitiveText>>,
        max_output: usize,
        changed: &mut dyn FnMut(&Path),
    ) -> Result<bool, TextProtectionFailure> {
        self.apply_inner(root, texts, max_output, false, changed)
    }
    fn apply_inner(
        mut self,
        root: &mut Value,
        texts: Vec<Option<SensitiveText>>,
        max_output: usize,
        normalized_root: bool,
        changed: &mut dyn FnMut(&Path),
    ) -> Result<bool, TextProtectionFailure> {
        self.check()?;
        if texts.len() != self.units.len() {
            return Err(ProcessingError::Internal.into());
        }
        if texts.iter().all(Option::is_none) {
            return Ok(false);
        }
        let original_size = if normalized_root {
            json_size(root, usize::MAX)?
        } else {
            0
        };
        let (mut removed, mut added) = (0_usize, 0_usize);
        let mut patches = Vec::new();
        for (unit, text) in self.units.into_iter().zip(texts) {
            let Some(text) = text else {
                continue;
            };
            match unit.destination {
                Destination::Direct(path) => {
                    let old = path.get(root).ok_or(ProcessingError::Internal)?;
                    add_sizes(
                        &mut removed,
                        &mut added,
                        json_size(old, usize::MAX)?,
                        json_size(text.expose(), max_output)?,
                    )?;
                    patches.push(PreparedPatch {
                        path,
                        value: Value::String(text.expose().to_owned()),
                    });
                }
                Destination::Native(index, path) => {
                    let native = self
                        .native
                        .get_mut(index)
                        .ok_or(ProcessingError::Internal)?;
                    *path
                        .get_mut(&mut native.value)
                        .ok_or(ProcessingError::Internal)? =
                        Value::String(text.expose().to_owned());
                    native.changed = true;
                }
                Destination::Encoded(index, start, end) => self
                    .encoded
                    .get_mut(index)
                    .ok_or(ProcessingError::Internal)?
                    .changes
                    .push((start, end, text)),
            }
        }
        for native in self.native.iter().filter(|v| v.changed) {
            let new_size = json_size(&native.value, max_output.min(MAX_TOOL_ARGUMENT_BYTES))?;
            let old = native.path.get(root).ok_or(ProcessingError::Internal)?;
            add_sizes(
                &mut removed,
                &mut added,
                json_size(old, usize::MAX)?,
                new_size,
            )?;
        }
        for encoded in self.encoded.iter_mut().filter(|v| !v.changes.is_empty()) {
            let source = encoded.source.expose();
            let (mut raw_removed, mut raw_added, mut escaped_removed, mut escaped_added) =
                (0_usize, 0_usize, 0_usize, 0_usize);
            for (start, end, text) in &encoded.changes {
                add_sizes(
                    &mut raw_removed,
                    &mut raw_added,
                    end - start,
                    json_size(text.expose(), max_output)?,
                )?;
                let mut escaped = EscapeCounter {
                    bytes: 0,
                    max: max_output,
                };
                serde_json::to_writer(&mut escaped, text.expose()).map_err(|_| output_limit())?;
                add_sizes(
                    &mut escaped_removed,
                    &mut escaped_added,
                    escaped_bytes(&source.as_bytes()[*start..*end])?,
                    escaped.bytes,
                )?;
            }
            let inner_limit = if encoded.arguments {
                max_output.min(MAX_TOOL_ARGUMENT_BYTES)
            } else {
                max_output
            };
            encoded.output_bytes = replace_size(source.len(), raw_removed, raw_added, inner_limit)?;
            let old_size = json_size(source, usize::MAX)?;
            let new_size = replace_size(old_size, escaped_removed, escaped_added, max_output)?;
            add_sizes(&mut removed, &mut added, old_size, new_size)?;
        }
        if normalized_root {
            replace_size(original_size, removed, added, max_output)?;
        }
        // Root and argument expansions have passed before allocating JSON output.
        for native in self.native.iter_mut().filter(|v| v.changed) {
            patches.push(PreparedPatch {
                path: native.path.clone(),
                value: std::mem::take(&mut native.value),
            });
        }
        for encoded in self.encoded.iter_mut().filter(|v| !v.changes.is_empty()) {
            encoded.changes.sort_by_key(|(start, _, _)| *start);
            let mut result = Zeroizing::new(String::with_capacity(encoded.output_bytes));
            let mut cursor = 0;
            for (start, end, text) in &encoded.changes {
                result.push_str(&encoded.source.expose()[cursor..*start]);
                let token = Zeroizing::new(
                    serde_json::to_string(text.expose())
                        .map_err(|_| TextProtectionFailure::from(ProcessingError::Internal))?,
                );
                result.push_str(&token);
                cursor = *end;
            }
            result.push_str(&encoded.source.expose()[cursor..]);
            if result.len() != encoded.output_bytes {
                return Err(ProcessingError::Internal.into());
            }
            patches.push(PreparedPatch {
                path: encoded.path.clone(),
                value: Value::String(std::mem::take(&mut *result)),
            });
        }
        for patch in &patches {
            if patch.path.get(root).is_none() {
                return Err(ProcessingError::Internal.into());
            }
        }
        if (self.cancelled)() {
            return Err(ProcessingError::Cancelled.into());
        }
        for mut patch in patches {
            changed(&patch.path);
            *patch
                .path
                .get_mut(root)
                .expect("validated disjoint text path") = std::mem::take(&mut patch.value);
        }
        Ok(true)
    }
}
pub(super) fn is_signed(value: &Value) -> bool {
    ["signature", "thoughtSignature"].iter().any(|field| {
        value
            .get(*field)
            .and_then(Value::as_str)
            .is_some_and(|signature| !signature.is_empty())
    })
}
struct PreparedPatch {
    path: Path,
    value: Value,
}
impl Drop for PreparedPatch {
    fn drop(&mut self) {
        wipe(&mut self.value);
    }
}
fn check_depth(
    value: &Value,
    depth: usize,
    safe: SafeTextPath,
) -> Result<(), TextProtectionFailure> {
    if depth > MAX_JSON_DEPTH
        || (depth == MAX_JSON_DEPTH && (value.is_array() || value.is_object()))
    {
        Err(TextProtectionFailure::access(
            TextAccessError::JsonDepth,
            safe,
        ))
    } else {
        Ok(())
    }
}
fn validate_depth(
    value: &Value,
    depth: usize,
    safe: SafeTextPath,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), TextProtectionFailure> {
    if cancelled() {
        return Err(ProcessingError::Cancelled.into());
    }
    check_depth(value, depth, safe)?;
    match value {
        Value::Array(values) => {
            for value in values {
                validate_depth(value, depth + 1, safe, cancelled)?;
            }
        }
        Value::Object(map) => {
            for value in map.values() {
                validate_depth(value, depth + 1, safe, cancelled)?;
            }
        }
        _ => {}
    }
    Ok(())
}
fn exceeds_json_depth(text: &str) -> bool {
    let (mut depth, mut quoted, mut escape) = (0_usize, false, false);
    for byte in text.bytes() {
        if quoted {
            if escape {
                escape = false;
            } else if byte == b'\\' {
                escape = true;
            } else if byte == b'"' {
                quoted = false;
            }
        } else {
            match byte {
                b'"' => quoted = true,
                b'{' | b'[' => {
                    depth += 1;
                    if depth > MAX_JSON_DEPTH {
                        return true;
                    }
                }
                b'}' | b']' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    false
}
// Decode length without constructing a string; only needed when conservative
// escaped-byte accounting would reject the aggregate input bound.
fn decoded_string_size(token: &str) -> Result<usize, TextProtectionFailure> {
    let bytes = token.as_bytes();
    let (mut i, mut size) = (1, 0_usize);
    while i < bytes.len() - 1 {
        if bytes[i] != b'\\' {
            size += 1;
            i += 1;
            continue;
        }
        i += 1;
        if bytes[i] != b'u' {
            size += 1;
            i += 1;
            continue;
        }
        let scalar = u16::from_str_radix(&token[i + 1..i + 5], 16)
            .map_err(|_| TextProtectionFailure::from(ProcessingError::Internal))?;
        i += 5;
        if (0xd800..=0xdbff).contains(&scalar) {
            size += 4;
            i += 6;
        } else {
            size += char::from_u32(u32::from(scalar))
                .ok_or(ProcessingError::Internal)?
                .len_utf8();
        }
    }
    Ok(size)
}
fn add_sizes(
    removed: &mut usize,
    added: &mut usize,
    old: usize,
    new: usize,
) -> Result<(), TextProtectionFailure> {
    *removed = removed.checked_add(old).ok_or_else(output_limit)?;
    *added = added.checked_add(new).ok_or_else(output_limit)?;
    Ok(())
}
fn replace_size(
    total: usize,
    old: usize,
    new: usize,
    max: usize,
) -> Result<usize, TextProtectionFailure> {
    total
        .checked_sub(old)
        .and_then(|n| n.checked_add(new))
        .filter(|n| *n <= max)
        .ok_or_else(output_limit)
}
fn output_limit() -> TextProtectionFailure {
    ProcessingError::LimitExceeded(BudgetKind::OutputBytes).into()
}
pub(super) fn json_size<T: Serialize + ?Sized>(
    value: &T,
    max: usize,
) -> Result<usize, TextProtectionFailure> {
    let mut writer = Counter { bytes: 0, max };
    serde_json::to_writer(&mut writer, value).map_err(|_| output_limit())?;
    Ok(writer.bytes)
}
struct Counter {
    bytes: usize,
    max: usize,
}
impl io::Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bytes = self
            .bytes
            .checked_add(bytes.len())
            .filter(|n| *n <= self.max)
            .ok_or_else(|| io::Error::other("JSON byte limit"))?;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn escape_size(byte: u8) -> usize {
    match byte {
        b'"' | b'\\' | 8 | 9 | 10 | 12 | 13 => 2,
        0..=31 => 6,
        _ => 1,
    }
}
fn escaped_bytes(bytes: &[u8]) -> Result<usize, TextProtectionFailure> {
    bytes.iter().try_fold(0_usize, |n, b| {
        n.checked_add(escape_size(*b)).ok_or_else(output_limit)
    })
}
struct EscapeCounter {
    bytes: usize,
    max: usize,
}
impl io::Write for EscapeCounter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for byte in bytes {
            self.bytes = self
                .bytes
                .checked_add(escape_size(*byte))
                .filter(|n| *n <= self.max)
                .ok_or_else(|| io::Error::other("escaped JSON byte limit"))?;
        }
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
