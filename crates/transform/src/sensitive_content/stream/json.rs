use std::collections::VecDeque;

use cyder_domain::sensitive_content::{ProcessingError, RestoreMap, SensitiveText, limits::*};
use zeroize::Zeroizing;

use super::{FragmentOutput, StreamRestoreError, text::append};

#[derive(Clone, Copy)]
enum ObjectState {
    KeyOrEnd,
    Key,
    Colon,
    Value,
    CommaOrEnd,
}
#[derive(Clone, Copy)]
enum ArrayState {
    ValueOrEnd,
    Value,
    CommaOrEnd,
}
enum Frame {
    Object(ObjectState),
    Array(ArrayState),
}
#[derive(Clone, Copy)]
enum Number {
    Minus,
    Zero,
    Integer,
    Point,
    Fraction,
    Exponent,
    ExpSign,
    ExpDigits,
}
impl Number {
    fn complete(self) -> bool {
        matches!(
            self,
            Self::Zero | Self::Integer | Self::Fraction | Self::ExpDigits
        )
    }
    fn next(self, c: char) -> Option<Self> {
        use Number::*;
        match (self, c) {
            (Minus, '0') => Some(Zero),
            (Minus, '1'..='9') => Some(Integer),
            (Integer, '0'..='9') => Some(Integer),
            (Zero | Integer, '.') => Some(Point),
            (Point | Fraction, '0'..='9') => Some(Fraction),
            (Zero | Integer | Fraction, 'e' | 'E') => Some(Exponent),
            (Exponent, '+' | '-') => Some(ExpSign),
            (Exponent | ExpSign | ExpDigits, '0'..='9') => Some(ExpDigits),
            _ => None,
        }
    }
}
enum Token {
    String { key: bool },
    Literal { word: &'static [u8], pos: usize },
    Number(Number),
}
#[derive(Clone, Copy)]
enum Escape {
    Normal,
    Start,
    Unicode {
        digits: u8,
        value: u16,
        high: Option<u16>,
    },
    LowSlash(u16),
    LowU(u16),
}
struct Atom {
    decoded: char,
    raw: SensitiveText,
}

/// Incremental JSON grammar and string-value projection. Keys, whitespace,
/// numbers and unmodified escape lexemes are emitted from their original input.
pub struct JsonFragments {
    frames: Vec<Frame>,
    token: Option<Token>,
    root_done: bool,
    escape: Escape,
    raw_escape: Zeroizing<String>,
    atoms: VecDeque<Atom>,
    raw_bytes: usize,
    atom_capacity_bytes: usize,
    decoded_bytes: usize,
    input_bytes: usize,
    output_bytes: usize,
    arguments: bool,
    temporary_limit: usize,
    memory_limit: usize,
    finished: bool,
    failed: bool,
}
impl std::fmt::Debug for JsonFragments {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JsonFragments")
            .field("buffered_bytes", &self.buffered_bytes())
            .field("finished", &self.finished)
            .finish()
    }
}
impl JsonFragments {
    pub fn new(arguments: bool, temporary_limit: usize) -> Self {
        Self {
            frames: Vec::new(),
            token: None,
            root_done: false,
            escape: Escape::Normal,
            raw_escape: Zeroizing::new(String::new()),
            atoms: VecDeque::new(),
            raw_bytes: 0,
            atom_capacity_bytes: 0,
            decoded_bytes: 0,
            input_bytes: 0,
            output_bytes: 0,
            arguments,
            temporary_limit,
            memory_limit: usize::MAX,
            finished: false,
            failed: false,
        }
    }
    pub fn buffered_bytes(&self) -> usize {
        self.raw_escape.len() + self.raw_bytes
    }
    pub fn pending_text_bytes(&self) -> usize {
        self.decoded_bytes
    }
    pub fn memory_usage(&self) -> usize {
        self.frames.capacity() * std::mem::size_of::<Frame>()
            + self.raw_escape.capacity()
            + self.atoms.capacity() * std::mem::size_of::<Atom>()
            + self.atom_capacity_bytes
    }
    pub(super) fn set_memory_limit(&mut self, limit: usize) -> Result<(), StreamRestoreError> {
        self.memory_limit = limit;
        self.check_memory(0)
    }
    fn check_memory(&self, added: usize) -> Result<(), StreamRestoreError> {
        if self
            .memory_usage()
            .checked_add(self.decoded_bytes)
            .and_then(|n| n.checked_add(added))
            .is_none_or(|n| n > self.memory_limit)
        {
            Err(StreamRestoreError::TemporaryBytes)
        } else {
            Ok(())
        }
    }
    pub fn input_bytes(&self) -> usize {
        self.input_bytes
    }
    pub fn output_bytes(&self) -> usize {
        self.output_bytes
    }
    fn emit(&self, out: &mut String, text: &str, limit: usize) -> Result<(), StreamRestoreError> {
        if self.arguments
            && self
                .output_bytes
                .checked_add(out.len())
                .and_then(|n| n.checked_add(text.len()))
                .is_none_or(|n| n > MAX_TOOL_ARGUMENT_BYTES)
        {
            return Err(StreamRestoreError::ToolBytes);
        }
        append(out, text, limit)?;
        Ok(())
    }
    fn value_expected(&self) -> bool {
        match self.frames.last() {
            None => !self.root_done,
            Some(Frame::Object(ObjectState::Value)) => true,
            Some(Frame::Array(ArrayState::ValueOrEnd | ArrayState::Value)) => true,
            _ => false,
        }
    }
    fn complete_value(&mut self) -> Result<(), StreamRestoreError> {
        match self.frames.last_mut() {
            None if !self.root_done => self.root_done = true,
            Some(Frame::Object(state)) if matches!(state, ObjectState::Value) => {
                *state = ObjectState::CommaOrEnd
            }
            Some(Frame::Array(state))
                if matches!(state, ArrayState::ValueOrEnd | ArrayState::Value) =>
            {
                *state = ArrayState::CommaOrEnd
            }
            _ => return Err(StreamRestoreError::InvalidJson),
        }
        Ok(())
    }
    fn decode(&mut self, c: char) -> Result<Option<char>, StreamRestoreError> {
        use Escape::*;
        self.escape = match self.escape {
            Normal => {
                return match c {
                    '\\' => {
                        self.escape = Start;
                        Ok(None)
                    }
                    c if c < ' ' => Err(StreamRestoreError::InvalidJson),
                    _ => Ok(Some(c)),
                };
            }
            Start => match c {
                '"' | '\\' | '/' => {
                    self.escape = Normal;
                    return Ok(Some(c));
                }
                'b' => {
                    self.escape = Normal;
                    return Ok(Some('\u{8}'));
                }
                'f' => {
                    self.escape = Normal;
                    return Ok(Some('\u{c}'));
                }
                'n' => {
                    self.escape = Normal;
                    return Ok(Some('\n'));
                }
                'r' => {
                    self.escape = Normal;
                    return Ok(Some('\r'));
                }
                't' => {
                    self.escape = Normal;
                    return Ok(Some('\t'));
                }
                'u' => Unicode {
                    digits: 0,
                    value: 0,
                    high: None,
                },
                _ => return Err(StreamRestoreError::InvalidJson),
            },
            Unicode {
                digits,
                value,
                high,
            } => {
                let digit = c.to_digit(16).ok_or(StreamRestoreError::InvalidJson)? as u16;
                let value = (value << 4) | digit;
                if digits < 3 {
                    Unicode {
                        digits: digits + 1,
                        value,
                        high,
                    }
                } else if let Some(high) = high {
                    if !(0xdc00..=0xdfff).contains(&value) {
                        return Err(StreamRestoreError::InvalidJson);
                    }
                    let scalar =
                        0x10000 + ((u32::from(high) - 0xd800) << 10) + (u32::from(value) - 0xdc00);
                    self.escape = Normal;
                    return Ok(Some(
                        char::from_u32(scalar).ok_or(StreamRestoreError::InvalidJson)?,
                    ));
                } else if (0xd800..=0xdbff).contains(&value) {
                    LowSlash(value)
                } else {
                    self.escape = Normal;
                    return Ok(Some(
                        char::from_u32(u32::from(value)).ok_or(StreamRestoreError::InvalidJson)?,
                    ));
                }
            }
            LowSlash(high) => {
                if c == '\\' {
                    LowU(high)
                } else {
                    return Err(StreamRestoreError::InvalidJson);
                }
            }
            LowU(high) => {
                if c == 'u' {
                    Unicode {
                        digits: 0,
                        value: 0,
                        high: Some(high),
                    }
                } else {
                    return Err(StreamRestoreError::InvalidJson);
                }
            }
        };
        Ok(None)
    }
    fn project(
        &mut self,
        mapping: &RestoreMap,
        finished: bool,
        out: &mut String,
        limit: usize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<u64, StreamRestoreError> {
        if self.atoms.is_empty() {
            return Ok(0);
        }
        self.check_memory(0)?;
        let mut decoded = Zeroizing::new(String::with_capacity(self.decoded_bytes));
        for atom in &self.atoms {
            decoded.push(atom.decoded);
        }
        let arguments = self.arguments;
        let prior_output = self.output_bytes;
        let limit = if arguments {
            limit.min(MAX_TOOL_ARGUMENT_BYTES.saturating_sub(prior_output))
        } else {
            limit
        };
        let result = mapping.visit_prefix(&decoded, finished, cancelled, |range, recovered| {
            let mut remaining = range.len();
            while remaining > 0 {
                let atom = self.atoms.pop_front().ok_or(ProcessingError::Internal)?;
                self.raw_bytes -= atom.raw.expose().len();
                self.atom_capacity_bytes -= atom.raw.capacity();
                remaining = remaining
                    .checked_sub(atom.decoded.len_utf8())
                    .ok_or(ProcessingError::Internal)?;
                if recovered.is_none() {
                    append(out, atom.raw.expose(), limit)?;
                }
            }
            if let Some(original) = recovered {
                escape_content(out, original, limit)?;
            }
            if arguments
                && prior_output
                    .checked_add(out.len())
                    .is_none_or(|n| n > MAX_TOOL_ARGUMENT_BYTES)
            {
                return Err(ProcessingError::LimitExceeded(
                    cyder_domain::sensitive_content::BudgetKind::OutputBytes,
                ));
            }
            Ok(())
        })?;
        self.decoded_bytes = decoded.len() - result.consumed_bytes;
        if self.decoded_bytes > 255 {
            return Err(StreamRestoreError::Inconsistent);
        }
        self.atoms.shrink_to_fit();
        Ok(result.restorations)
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
        if self.finished {
            return Err(StreamRestoreError::Inconsistent);
        }
        let new_input = self
            .input_bytes
            .checked_add(chunk.len())
            .ok_or(StreamRestoreError::ToolBytes)?;
        if self.arguments && new_input > MAX_TOOL_ARGUMENT_BYTES {
            return Err(StreamRestoreError::ToolBytes);
        }
        self.input_bytes = new_input;
        let mut out = Zeroizing::new(String::new());
        let mut restorations = 0_u64;
        for c in chunk.chars() {
            if cancelled() {
                return Err(ProcessingError::Cancelled.into());
            }
            let mut again = true;
            while again {
                again = false;
                match self.token.take() {
                    Some(Token::String { key }) => {
                        if c == '"' && matches!(self.escape, Escape::Normal) {
                            if !key {
                                restorations +=
                                    self.project(mapping, true, &mut out, max_output, &cancelled)?;
                            }
                            self.emit(&mut out, "\"", max_output)?;
                            if key {
                                match self.frames.last_mut() {
                                    Some(Frame::Object(state))
                                        if matches!(
                                            state,
                                            ObjectState::Key | ObjectState::KeyOrEnd
                                        ) =>
                                    {
                                        *state = ObjectState::Colon
                                    }
                                    _ => return Err(StreamRestoreError::InvalidJson),
                                }
                            } else {
                                self.complete_value()?;
                            }
                        } else {
                            let added = c.len_utf8() * 2
                                + if self.atoms.len() == self.atoms.capacity() {
                                    std::mem::size_of::<Atom>()
                                } else {
                                    0
                                };
                            if !key && self.check_memory(added).is_err() {
                                restorations +=
                                    self.project(mapping, false, &mut out, max_output, &cancelled)?;
                                self.check_memory(added)?;
                            }
                            if !key
                                && self
                                    .buffered_bytes()
                                    .checked_add(c.len_utf8())
                                    .is_none_or(|n| n > self.temporary_limit)
                            {
                                restorations +=
                                    self.project(mapping, false, &mut out, max_output, &cancelled)?;
                                if self
                                    .buffered_bytes()
                                    .checked_add(c.len_utf8())
                                    .is_none_or(|n| n > self.temporary_limit)
                                {
                                    return Err(StreamRestoreError::TemporaryBytes);
                                }
                            }
                            if !key {
                                if self.raw_escape.capacity() - self.raw_escape.len() < c.len_utf8()
                                {
                                    self.raw_escape.reserve_exact(c.len_utf8());
                                }
                                self.raw_escape.push(c);
                            }
                            if key {
                                self.emit(&mut out, c.encode_utf8(&mut [0; 4]), max_output)?;
                            }
                            if let Some(decoded) = self.decode(c)? {
                                if !key {
                                    if self.atoms.len() == self.atoms.capacity() {
                                        self.atoms.reserve_exact(1);
                                    }
                                    self.decoded_bytes += decoded.len_utf8();
                                    self.raw_bytes += self.raw_escape.len();
                                    self.atom_capacity_bytes += self.raw_escape.capacity();
                                    self.atoms.push_back(Atom {
                                        decoded,
                                        raw: SensitiveText::new(std::mem::take(
                                            &mut *self.raw_escape,
                                        )),
                                    });
                                    if self.decoded_bytes >= 1024 {
                                        restorations += self.project(
                                            mapping, false, &mut out, max_output, &cancelled,
                                        )?;
                                    }
                                } else {
                                    self.raw_escape = Zeroizing::new(String::new());
                                }
                            }
                            self.token = Some(Token::String { key });
                        }
                    }
                    Some(Token::Literal { word, pos }) => {
                        if pos < word.len() {
                            if c as u32 != u32::from(word[pos]) {
                                return Err(StreamRestoreError::InvalidJson);
                            }
                            self.emit(&mut out, c.encode_utf8(&mut [0; 4]), max_output)?;
                            self.token = Some(Token::Literal { word, pos: pos + 1 });
                        } else {
                            self.complete_value()?;
                            again = true;
                        }
                    }
                    Some(Token::Number(number)) => {
                        if let Some(next) = number.next(c) {
                            self.emit(&mut out, c.encode_utf8(&mut [0; 4]), max_output)?;
                            self.token = Some(Token::Number(next));
                        } else if number.complete()
                            && matches!(c, ',' | '}' | ']' | ' ' | '\r' | '\n' | '\t')
                        {
                            self.complete_value()?;
                            again = true;
                        } else {
                            return Err(StreamRestoreError::InvalidJson);
                        }
                    }
                    None => {
                        if matches!(c, ' ' | '\r' | '\n' | '\t') {
                            self.emit(&mut out, c.encode_utf8(&mut [0; 4]), max_output)?;
                            continue;
                        }
                        match c {
                            '"' => {
                                let key = matches!(
                                    self.frames.last(),
                                    Some(Frame::Object(ObjectState::Key | ObjectState::KeyOrEnd))
                                );
                                if !key && !self.value_expected() {
                                    return Err(StreamRestoreError::InvalidJson);
                                }
                                self.escape = Escape::Normal;
                                self.token = Some(Token::String { key });
                                self.emit(&mut out, "\"", max_output)?;
                            }
                            '{' | '[' if self.value_expected() => {
                                if self.frames.len() == MAX_JSON_DEPTH {
                                    return Err(StreamRestoreError::JsonDepth);
                                }
                                if self.frames.len() == self.frames.capacity() {
                                    self.check_memory(std::mem::size_of::<Frame>())?;
                                    self.frames.reserve_exact(1);
                                }
                                self.frames.push(if c == '{' {
                                    Frame::Object(ObjectState::KeyOrEnd)
                                } else {
                                    Frame::Array(ArrayState::ValueOrEnd)
                                });
                                self.emit(&mut out, c.encode_utf8(&mut [0; 4]), max_output)?;
                            }
                            '}' | ']' => {
                                let valid = matches!(
                                    (self.frames.last(), c),
                                    (
                                        Some(Frame::Object(
                                            ObjectState::KeyOrEnd | ObjectState::CommaOrEnd
                                        )),
                                        '}'
                                    ) | (
                                        Some(Frame::Array(
                                            ArrayState::ValueOrEnd | ArrayState::CommaOrEnd
                                        )),
                                        ']'
                                    )
                                );
                                if !valid {
                                    return Err(StreamRestoreError::InvalidJson);
                                }
                                self.frames.pop();
                                self.complete_value()?;
                                self.emit(&mut out, c.encode_utf8(&mut [0; 4]), max_output)?;
                            }
                            ':' => {
                                match self.frames.last_mut() {
                                    Some(Frame::Object(state))
                                        if matches!(state, ObjectState::Colon) =>
                                    {
                                        *state = ObjectState::Value
                                    }
                                    _ => return Err(StreamRestoreError::InvalidJson),
                                }
                                self.emit(&mut out, ":", max_output)?;
                            }
                            ',' => {
                                match self.frames.last_mut() {
                                    Some(Frame::Object(state))
                                        if matches!(state, ObjectState::CommaOrEnd) =>
                                    {
                                        *state = ObjectState::Key
                                    }
                                    Some(Frame::Array(state))
                                        if matches!(state, ArrayState::CommaOrEnd) =>
                                    {
                                        *state = ArrayState::Value
                                    }
                                    _ => return Err(StreamRestoreError::InvalidJson),
                                }
                                self.emit(&mut out, ",", max_output)?;
                            }
                            't' | 'f' | 'n' if self.value_expected() => {
                                self.token = Some(Token::Literal {
                                    word: match c {
                                        't' => b"true",
                                        'f' => b"false",
                                        _ => b"null",
                                    },
                                    pos: 1,
                                });
                                self.emit(&mut out, c.encode_utf8(&mut [0; 4]), max_output)?;
                            }
                            '-' | '0'..='9' if self.value_expected() => {
                                self.token = Some(Token::Number(match c {
                                    '-' => Number::Minus,
                                    '0' => Number::Zero,
                                    _ => Number::Integer,
                                }));
                                self.emit(&mut out, c.encode_utf8(&mut [0; 4]), max_output)?;
                            }
                            _ => return Err(StreamRestoreError::InvalidJson),
                        }
                    }
                }
            }
        }
        if matches!(self.token, Some(Token::String { key: false })) {
            restorations += self.project(mapping, false, &mut out, max_output, &cancelled)?;
        }
        self.output_bytes = self
            .output_bytes
            .checked_add(out.len())
            .ok_or(StreamRestoreError::ToolBytes)?;
        if self.arguments && self.output_bytes > MAX_TOOL_ARGUMENT_BYTES {
            return Err(StreamRestoreError::ToolBytes);
        }
        Ok(FragmentOutput {
            text: SensitiveText::new(std::mem::take(&mut *out)),
            restorations,
        })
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
        if self.finished {
            return Ok(FragmentOutput {
                text: "".into(),
                restorations: 0,
            });
        }
        if cancelled() {
            return Err(ProcessingError::Cancelled.into());
        }
        match self.token.take() {
            Some(Token::Literal { word, pos }) if pos == word.len() => self.complete_value()?,
            Some(Token::Number(number)) if number.complete() => self.complete_value()?,
            None => {}
            _ => return Err(StreamRestoreError::InvalidJson),
        }
        if !self.frames.is_empty()
            || !self.root_done
            || !self.raw_escape.is_empty()
            || !self.atoms.is_empty()
        {
            return Err(StreamRestoreError::InvalidJson);
        }
        let _ = (mapping, max_output);
        self.finished = true;
        Ok(FragmentOutput {
            text: "".into(),
            restorations: 0,
        })
    }
    pub fn cancel(&mut self) {
        self.raw_escape = Zeroizing::new(String::new());
        self.atoms = VecDeque::new();
        self.decoded_bytes = 0;
        self.raw_bytes = 0;
        self.atom_capacity_bytes = 0;
        self.frames = Vec::new();
        self.token = None;
        self.finished = true;
        self.failed = true;
    }
}
fn escape_content(output: &mut String, text: &str, limit: usize) -> Result<(), ProcessingError> {
    let bytes = text
        .bytes()
        .map(|b| match b {
            b'"' | b'\\' | 8 | 9 | 10 | 12 | 13 => 2,
            0..=31 => 6,
            _ => 1,
        })
        .sum::<usize>();
    if output.len().checked_add(bytes).is_none_or(|n| n > limit) {
        return Err(ProcessingError::LimitExceeded(
            cyder_domain::sensitive_content::BudgetKind::OutputBytes,
        ));
    }
    for c in text.chars() {
        match c {
            '"' => append(output, "\\\"", limit)?,
            '\\' => append(output, "\\\\", limit)?,
            '\u{8}' => append(output, "\\b", limit)?,
            '\u{c}' => append(output, "\\f", limit)?,
            '\n' => append(output, "\\n", limit)?,
            '\r' => append(output, "\\r", limit)?,
            '\t' => append(output, "\\t", limit)?,
            c if c < ' ' => append(output, &format!("\\u{:04x}", c as u32), limit)?,
            _ => append(output, c.encode_utf8(&mut [0; 4]), limit)?,
        }
    }
    Ok(())
}
