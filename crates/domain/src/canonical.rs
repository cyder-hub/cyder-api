//! Canonical JSON and domain-separated content digests for new schema payloads.

use std::{collections::BTreeMap, fmt, str::FromStr};

use serde::{
    Deserializer, Serialize, Serializer,
    de::{DeserializeOwned, DeserializeSeed, Error as DeError, MapAccess, SeqAccess, Visitor},
    ser::{
        Error as SerError, SerializeMap, SerializeSeq, SerializeStruct, SerializeStructVariant,
        SerializeTuple, SerializeTupleStruct, SerializeTupleVariant,
    },
};
use sha2::{Digest, Sha256};
use thiserror::Error;

pub const MAX_CANONICAL_JSON_DEPTH: usize = 32;
pub const MAX_DIGEST_DOMAIN_BYTES: usize = 64;
const CONTENT_DIGEST_PREFIX: &[u8] = b"CYDER-CONTENT-SHA256-V1\0";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum CanonicalJsonError {
    #[error("canonical JSON byte limit must be positive")]
    InvalidByteLimit,
    #[error("canonical JSON depth limit must be positive")]
    InvalidDepthLimit,
    #[error("canonical JSON input exceeds its byte limit")]
    InputTooLarge,
    #[error("canonical JSON output exceeds its byte limit")]
    OutputTooLarge,
    #[error("canonical JSON exceeds its structural depth limit")]
    DepthExceeded,
    #[error("canonical JSON contains a duplicate object key")]
    DuplicateKey,
    #[error("canonical JSON contains a non-finite number")]
    NonFiniteNumber,
    #[error("canonical JSON integer is outside the i64/u64 storage range")]
    IntegerOutOfRange,
    #[error("canonical JSON syntax is invalid")]
    InvalidSyntax,
    #[error("canonical JSON serialization failed")]
    SerializationFailed,
    #[error("canonical JSON does not match the closed target type")]
    ClosedTypeMismatch,
    #[error("canonical unordered collection contains a duplicate stable key")]
    DuplicateStableKey,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalJsonBytes(Vec<u8>);

impl CanonicalJsonBytes {
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    pub const fn len(&self) -> usize {
        self.0.len()
    }

    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanonicalJsonCodec {
    max_bytes: usize,
    max_depth: usize,
}

impl CanonicalJsonCodec {
    pub const fn try_new(max_bytes: usize, max_depth: usize) -> Result<Self, CanonicalJsonError> {
        if max_bytes == 0 {
            return Err(CanonicalJsonError::InvalidByteLimit);
        }
        if max_depth == 0 {
            return Err(CanonicalJsonError::InvalidDepthLimit);
        }
        Ok(Self {
            max_bytes,
            max_depth,
        })
    }

    pub const fn max_bytes(self) -> usize {
        self.max_bytes
    }

    pub const fn max_depth(self) -> usize {
        self.max_depth
    }

    pub fn encode<T: Serialize + ?Sized>(
        self,
        value: &T,
    ) -> Result<CanonicalJsonBytes, CanonicalJsonError> {
        value
            .serialize(FiniteValidator)
            .map_err(|error| match error {
                ValidationSerializerError::NonFinite => CanonicalJsonError::NonFiniteNumber,
                ValidationSerializerError::Custom => CanonicalJsonError::SerializationFailed,
            })?;
        let value =
            serde_json::to_value(value).map_err(|_| CanonicalJsonError::SerializationFailed)?;
        let node = CanonicalNode::from_serde_value(value, 0, self.max_depth)?;
        self.finish(node)
    }

    pub fn canonicalize(self, input: &[u8]) -> Result<CanonicalJsonBytes, CanonicalJsonError> {
        if input.len() > self.max_bytes {
            return Err(CanonicalJsonError::InputTooLarge);
        }
        let node = JsonParser::new(input, self.max_depth).parse()?;
        self.finish(node)
    }

    pub fn decode<T: DeserializeOwned>(self, input: &[u8]) -> Result<T, CanonicalJsonError> {
        if input.len() > self.max_bytes {
            return Err(CanonicalJsonError::InputTooLarge);
        }
        let node = JsonParser::new(input, self.max_depth).parse()?;
        T::deserialize(node.into_serde_value()?).map_err(|_| CanonicalJsonError::ClosedTypeMismatch)
    }

    fn finish(self, node: CanonicalNode) -> Result<CanonicalJsonBytes, CanonicalJsonError> {
        let mut output = Vec::new();
        node.write_canonical(&mut output)?;
        if output.len() > self.max_bytes {
            return Err(CanonicalJsonError::OutputTooLarge);
        }
        Ok(CanonicalJsonBytes(output))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum CanonicalNode {
    Null,
    Bool(bool),
    I64(i64),
    U64(u64),
    Decimal(String),
    String(String),
    Array(Vec<Self>),
    Object(BTreeMap<String, Self>),
}

impl CanonicalNode {
    fn from_serde_value(
        value: serde_json::Value,
        depth: usize,
        max_depth: usize,
    ) -> Result<Self, CanonicalJsonError> {
        Ok(match value {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(value) => Self::Bool(value),
            serde_json::Value::Number(value) => {
                if let Some(value) = value.as_i64() {
                    Self::I64(value)
                } else if let Some(value) = value.as_u64() {
                    Self::U64(value)
                } else {
                    let value = value
                        .as_f64()
                        .filter(|value| value.is_finite())
                        .ok_or(CanonicalJsonError::NonFiniteNumber)?;
                    Self::Decimal(canonical_decimal(value)?)
                }
            }
            serde_json::Value::String(value) => Self::String(value),
            serde_json::Value::Array(values) => {
                check_container_depth(depth, max_depth)?;
                Self::Array(
                    values
                        .into_iter()
                        .map(|value| Self::from_serde_value(value, depth + 1, max_depth))
                        .collect::<Result<_, _>>()?,
                )
            }
            serde_json::Value::Object(values) => {
                check_container_depth(depth, max_depth)?;
                Self::Object(
                    values
                        .into_iter()
                        .map(|(key, value)| {
                            Self::from_serde_value(value, depth + 1, max_depth)
                                .map(|value| (key, value))
                        })
                        .collect::<Result<_, _>>()?,
                )
            }
        })
    }

    fn into_serde_value(self) -> Result<serde_json::Value, CanonicalJsonError> {
        Ok(match self {
            Self::Null => serde_json::Value::Null,
            Self::Bool(value) => serde_json::Value::Bool(value),
            Self::I64(value) => serde_json::Value::Number(value.into()),
            Self::U64(value) => serde_json::Value::Number(value.into()),
            Self::Decimal(value) => serde_json::Value::Number(
                serde_json::Number::from_str(&value)
                    .map_err(|_| CanonicalJsonError::InvalidSyntax)?,
            ),
            Self::String(value) => serde_json::Value::String(value),
            Self::Array(values) => serde_json::Value::Array(
                values
                    .into_iter()
                    .map(Self::into_serde_value)
                    .collect::<Result<_, _>>()?,
            ),
            Self::Object(values) => serde_json::Value::Object(
                values
                    .into_iter()
                    .map(|(key, value)| value.into_serde_value().map(|value| (key, value)))
                    .collect::<Result<_, _>>()?,
            ),
        })
    }

    fn write_canonical(&self, output: &mut Vec<u8>) -> Result<(), CanonicalJsonError> {
        match self {
            Self::Null => output.extend_from_slice(b"null"),
            Self::Bool(true) => output.extend_from_slice(b"true"),
            Self::Bool(false) => output.extend_from_slice(b"false"),
            Self::I64(value) => output.extend_from_slice(value.to_string().as_bytes()),
            Self::U64(value) => output.extend_from_slice(value.to_string().as_bytes()),
            Self::Decimal(value) => output.extend_from_slice(value.as_bytes()),
            Self::String(value) => serde_json::to_writer(output, value)
                .map_err(|_| CanonicalJsonError::SerializationFailed)?,
            Self::Array(values) => {
                output.push(b'[');
                for (index, value) in values.iter().enumerate() {
                    if index != 0 {
                        output.push(b',');
                    }
                    value.write_canonical(output)?;
                }
                output.push(b']');
            }
            Self::Object(values) => {
                output.push(b'{');
                for (index, (key, value)) in values.iter().enumerate() {
                    if index != 0 {
                        output.push(b',');
                    }
                    serde_json::to_writer(&mut *output, key)
                        .map_err(|_| CanonicalJsonError::SerializationFailed)?;
                    output.push(b':');
                    value.write_canonical(output)?;
                }
                output.push(b'}');
            }
        }
        Ok(())
    }
}

impl Serialize for CanonicalNode {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Null => serializer.serialize_unit(),
            Self::Bool(value) => serializer.serialize_bool(*value),
            Self::I64(value) => serializer.serialize_i64(*value),
            Self::U64(value) => serializer.serialize_u64(*value),
            Self::Decimal(value) => serde_json::Number::from_str(value)
                .map_err(S::Error::custom)?
                .serialize(serializer),
            Self::String(value) => serializer.serialize_str(value),
            Self::Array(values) => values.serialize(serializer),
            Self::Object(values) => values.serialize(serializer),
        }
    }
}

fn check_container_depth(depth: usize, max_depth: usize) -> Result<(), CanonicalJsonError> {
    if depth >= max_depth {
        Err(CanonicalJsonError::DepthExceeded)
    } else {
        Ok(())
    }
}

fn canonical_decimal(value: f64) -> Result<String, CanonicalJsonError> {
    if !value.is_finite() {
        return Err(CanonicalJsonError::NonFiniteNumber);
    }
    if value.fract() == 0.0 && value.abs() > 9_007_199_254_740_991.0 {
        return Err(CanonicalJsonError::IntegerOutOfRange);
    }
    if value == 0.0 {
        return Ok("0.0".to_string());
    }
    Ok(serde_json::Number::from_f64(value)
        .ok_or(CanonicalJsonError::NonFiniteNumber)?
        .to_string())
}

struct JsonParser<'a> {
    input: &'a [u8],
    position: usize,
    max_depth: usize,
}

impl<'a> JsonParser<'a> {
    const fn new(input: &'a [u8], max_depth: usize) -> Self {
        Self {
            input,
            position: 0,
            max_depth,
        }
    }

    fn parse(mut self) -> Result<CanonicalNode, CanonicalJsonError> {
        self.skip_whitespace();
        let value = self.parse_value(0)?;
        self.skip_whitespace();
        if self.position != self.input.len() {
            return Err(CanonicalJsonError::InvalidSyntax);
        }
        Ok(value)
    }

    fn parse_value(&mut self, depth: usize) -> Result<CanonicalNode, CanonicalJsonError> {
        match self.peek().ok_or(CanonicalJsonError::InvalidSyntax)? {
            b'n' => {
                self.literal(b"null")?;
                Ok(CanonicalNode::Null)
            }
            b't' => {
                self.literal(b"true")?;
                Ok(CanonicalNode::Bool(true))
            }
            b'f' => {
                self.literal(b"false")?;
                Ok(CanonicalNode::Bool(false))
            }
            b'"' => self.parse_string().map(CanonicalNode::String),
            b'[' => self.parse_array(depth),
            b'{' => self.parse_object(depth),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(CanonicalJsonError::InvalidSyntax),
        }
    }

    fn parse_array(&mut self, depth: usize) -> Result<CanonicalNode, CanonicalJsonError> {
        check_container_depth(depth, self.max_depth)?;
        self.position += 1;
        self.skip_whitespace();
        let mut values = Vec::new();
        if self.consume(b']') {
            return Ok(CanonicalNode::Array(values));
        }
        loop {
            values.push(self.parse_value(depth + 1)?);
            self.skip_whitespace();
            if self.consume(b']') {
                break;
            }
            self.expect(b',')?;
            self.skip_whitespace();
        }
        Ok(CanonicalNode::Array(values))
    }

    fn parse_object(&mut self, depth: usize) -> Result<CanonicalNode, CanonicalJsonError> {
        check_container_depth(depth, self.max_depth)?;
        self.position += 1;
        self.skip_whitespace();
        let mut values = BTreeMap::new();
        if self.consume(b'}') {
            return Ok(CanonicalNode::Object(values));
        }
        loop {
            if self.peek() != Some(b'"') {
                return Err(CanonicalJsonError::InvalidSyntax);
            }
            let key = self.parse_string()?;
            self.skip_whitespace();
            self.expect(b':')?;
            self.skip_whitespace();
            let value = self.parse_value(depth + 1)?;
            if values.insert(key, value).is_some() {
                return Err(CanonicalJsonError::DuplicateKey);
            }
            self.skip_whitespace();
            if self.consume(b'}') {
                break;
            }
            self.expect(b',')?;
            self.skip_whitespace();
        }
        Ok(CanonicalNode::Object(values))
    }

    fn parse_string(&mut self) -> Result<String, CanonicalJsonError> {
        let start = self.position;
        self.expect(b'"')?;
        let mut escaped = false;
        while let Some(byte) = self.peek() {
            self.position += 1;
            if escaped {
                escaped = false;
                if byte == b'u' {
                    for _ in 0..4 {
                        let value = self.peek().ok_or(CanonicalJsonError::InvalidSyntax)?;
                        if !value.is_ascii_hexdigit() {
                            return Err(CanonicalJsonError::InvalidSyntax);
                        }
                        self.position += 1;
                    }
                } else if !matches!(byte, b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') {
                    return Err(CanonicalJsonError::InvalidSyntax);
                }
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                return serde_json::from_slice(&self.input[start..self.position])
                    .map_err(|_| CanonicalJsonError::InvalidSyntax);
            } else if byte < 0x20 {
                return Err(CanonicalJsonError::InvalidSyntax);
            }
        }
        Err(CanonicalJsonError::InvalidSyntax)
    }

    fn parse_number(&mut self) -> Result<CanonicalNode, CanonicalJsonError> {
        let start = self.position;
        let negative = self.consume(b'-');
        match self.peek() {
            Some(b'0') => {
                self.position += 1;
                if self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                    return Err(CanonicalJsonError::InvalidSyntax);
                }
            }
            Some(b'1'..=b'9') => self.consume_digits(),
            _ => return Err(CanonicalJsonError::InvalidSyntax),
        }
        let mut decimal = false;
        if self.consume(b'.') {
            decimal = true;
            if !self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                return Err(CanonicalJsonError::InvalidSyntax);
            }
            self.consume_digits();
        }
        if self.peek().is_some_and(|byte| matches!(byte, b'e' | b'E')) {
            decimal = true;
            self.position += 1;
            if self.peek().is_some_and(|byte| matches!(byte, b'+' | b'-')) {
                self.position += 1;
            }
            if !self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
                return Err(CanonicalJsonError::InvalidSyntax);
            }
            self.consume_digits();
        }
        let text = std::str::from_utf8(&self.input[start..self.position])
            .map_err(|_| CanonicalJsonError::InvalidSyntax)?;
        if decimal {
            let value = text
                .parse::<f64>()
                .map_err(|_| CanonicalJsonError::InvalidSyntax)?;
            Ok(CanonicalNode::Decimal(canonical_decimal(value)?))
        } else if negative {
            text.parse::<i64>()
                .map(CanonicalNode::I64)
                .map_err(|_| CanonicalJsonError::IntegerOutOfRange)
        } else {
            text.parse::<u64>()
                .map(CanonicalNode::U64)
                .map_err(|_| CanonicalJsonError::IntegerOutOfRange)
        }
    }

    fn consume_digits(&mut self) {
        while self.peek().is_some_and(|byte| byte.is_ascii_digit()) {
            self.position += 1;
        }
    }

    fn literal(&mut self, expected: &[u8]) -> Result<(), CanonicalJsonError> {
        if self
            .input
            .get(self.position..self.position + expected.len())
            == Some(expected)
        {
            self.position += expected.len();
            Ok(())
        } else {
            Err(CanonicalJsonError::InvalidSyntax)
        }
    }

    fn skip_whitespace(&mut self) {
        while self
            .peek()
            .is_some_and(|byte| matches!(byte, b' ' | b'\n' | b'\r' | b'\t'))
        {
            self.position += 1;
        }
    }

    fn expect(&mut self, expected: u8) -> Result<(), CanonicalJsonError> {
        if self.consume(expected) {
            Ok(())
        } else {
            Err(CanonicalJsonError::InvalidSyntax)
        }
    }

    fn consume(&mut self, expected: u8) -> bool {
        if self.peek() == Some(expected) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.position).copied()
    }
}

#[derive(Debug)]
enum ValidationSerializerError {
    NonFinite,
    Custom,
}

impl fmt::Display for ValidationSerializerError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("canonical serialization validation failed")
    }
}

impl std::error::Error for ValidationSerializerError {}

impl SerError for ValidationSerializerError {
    fn custom<T: fmt::Display>(_message: T) -> Self {
        Self::Custom
    }
}

#[derive(Clone, Copy)]
struct FiniteValidator;

struct ValidationCompound;

impl Serializer for FiniteValidator {
    type Ok = ();
    type Error = ValidationSerializerError;
    type SerializeSeq = ValidationCompound;
    type SerializeTuple = ValidationCompound;
    type SerializeTupleStruct = ValidationCompound;
    type SerializeTupleVariant = ValidationCompound;
    type SerializeMap = ValidationCompound;
    type SerializeStruct = ValidationCompound;
    type SerializeStructVariant = ValidationCompound;

    fn serialize_bool(self, _value: bool) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_i8(self, _value: i8) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_i16(self, _value: i16) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_i32(self, _value: i32) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_i64(self, _value: i64) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_i128(self, _value: i128) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_u8(self, _value: u8) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_u16(self, _value: u16) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_u32(self, _value: u32) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_u64(self, _value: u64) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_u128(self, _value: u128) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_f32(self, value: f32) -> Result<(), Self::Error> {
        if value.is_finite() {
            Ok(())
        } else {
            Err(ValidationSerializerError::NonFinite)
        }
    }
    fn serialize_f64(self, value: f64) -> Result<(), Self::Error> {
        if value.is_finite() {
            Ok(())
        } else {
            Err(ValidationSerializerError::NonFinite)
        }
    }
    fn serialize_char(self, _value: char) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_str(self, _value: &str) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_bytes(self, _value: &[u8]) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_none(self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<(), Self::Error> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        value.serialize(self)
    }
    fn serialize_seq(self, _len: Option<usize>) -> Result<Self::SerializeSeq, Self::Error> {
        Ok(ValidationCompound)
    }
    fn serialize_tuple(self, _len: usize) -> Result<Self::SerializeTuple, Self::Error> {
        Ok(ValidationCompound)
    }
    fn serialize_tuple_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleStruct, Self::Error> {
        Ok(ValidationCompound)
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeTupleVariant, Self::Error> {
        Ok(ValidationCompound)
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<Self::SerializeMap, Self::Error> {
        Ok(ValidationCompound)
    }
    fn serialize_struct(
        self,
        _name: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStruct, Self::Error> {
        Ok(ValidationCompound)
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        _variant: &'static str,
        _len: usize,
    ) -> Result<Self::SerializeStructVariant, Self::Error> {
        Ok(ValidationCompound)
    }
    fn collect_str<T: fmt::Display + ?Sized>(self, _value: &T) -> Result<(), Self::Error> {
        Ok(())
    }
}

macro_rules! compound_element {
    ($trait_name:ident, $method:ident) => {
        impl $trait_name for ValidationCompound {
            type Ok = ();
            type Error = ValidationSerializerError;
            fn $method<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
                value.serialize(FiniteValidator)
            }
            fn end(self) -> Result<(), Self::Error> {
                Ok(())
            }
        }
    };
}

compound_element!(SerializeSeq, serialize_element);
compound_element!(SerializeTuple, serialize_element);
compound_element!(SerializeTupleStruct, serialize_field);

impl SerializeTupleVariant for ValidationCompound {
    type Ok = ();
    type Error = ValidationSerializerError;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        value.serialize(FiniteValidator)
    }
    fn end(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl SerializeMap for ValidationCompound {
    type Ok = ();
    type Error = ValidationSerializerError;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Self::Error> {
        key.serialize(FiniteValidator)
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Self::Error> {
        value.serialize(FiniteValidator)
    }
    fn end(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl SerializeStruct for ValidationCompound {
    type Ok = ();
    type Error = ValidationSerializerError;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        _key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        value.serialize(FiniteValidator)
    }
    fn end(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl SerializeStructVariant for ValidationCompound {
    type Ok = ();
    type Error = ValidationSerializerError;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        _key: &'static str,
        value: &T,
    ) -> Result<(), Self::Error> {
        value.serialize(FiniteValidator)
    }
    fn end(self) -> Result<(), Self::Error> {
        Ok(())
    }
}

pub fn sort_unordered_by_stable_key<T, K: Ord>(
    values: &mut [T],
    stable_key: impl Fn(&T) -> K,
) -> Result<(), CanonicalJsonError> {
    values.sort_by(|left, right| stable_key(left).cmp(&stable_key(right)));
    if values
        .windows(2)
        .any(|pair| stable_key(&pair[0]) == stable_key(&pair[1]))
    {
        return Err(CanonicalJsonError::DuplicateStableKey);
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ContentDigest([u8; 32]);

impl ContentDigest {
    pub fn compute(
        domain: &str,
        schema_version: u32,
        canonical: &CanonicalJsonBytes,
    ) -> Result<Self, ContentDigestError> {
        validate_digest_domain(domain)?;
        if schema_version == 0 {
            return Err(ContentDigestError::InvalidSchemaVersion);
        }
        let domain_len =
            u32::try_from(domain.len()).map_err(|_| ContentDigestError::InvalidDomain)?;
        let payload_len = u64::try_from(canonical.len())
            .map_err(|_| ContentDigestError::PayloadLengthOverflow)?;
        let mut digest = Sha256::new();
        digest.update(CONTENT_DIGEST_PREFIX);
        digest.update(domain_len.to_be_bytes());
        digest.update(domain.as_bytes());
        digest.update(schema_version.to_be_bytes());
        digest.update(payload_len.to_be_bytes());
        digest.update(canonical.as_slice());
        Ok(Self(digest.finalize().into()))
    }

    pub fn try_from_slice(value: &[u8]) -> Result<Self, ContentDigestError> {
        let bytes: [u8; 32] = value
            .try_into()
            .map_err(|_| ContentDigestError::InvalidDigestLength)?;
        Ok(Self(bytes))
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_hex(self) -> String {
        let mut output = String::with_capacity(64);
        for byte in self.0 {
            use fmt::Write;
            write!(&mut output, "{byte:02x}").expect("writing to String cannot fail");
        }
        output
    }
}

impl fmt::Debug for ContentDigest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("ContentDigest")
            .field(&self.to_hex())
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ContentDigestError {
    #[error("content digest domain must be 1..=64 lowercase ASCII identifier bytes")]
    InvalidDomain,
    #[error("content digest schema version must be positive")]
    InvalidSchemaVersion,
    #[error("content digest input length does not fit u64")]
    PayloadLengthOverflow,
    #[error("content digest must contain exactly 32 bytes")]
    InvalidDigestLength,
}

fn validate_digest_domain(domain: &str) -> Result<(), ContentDigestError> {
    if domain.is_empty()
        || domain.len() > MAX_DIGEST_DOMAIN_BYTES
        || !domain.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
        })
    {
        return Err(ContentDigestError::InvalidDomain);
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundedJsonValue {
    node: CanonicalNode,
    canonical: CanonicalJsonBytes,
}

impl BoundedJsonValue {
    pub fn try_from_json(
        input: &[u8],
        max_bytes: usize,
        max_depth: usize,
    ) -> Result<Self, CanonicalJsonError> {
        let codec = CanonicalJsonCodec::try_new(max_bytes, max_depth)?;
        if input.len() > max_bytes {
            return Err(CanonicalJsonError::InputTooLarge);
        }
        let node = JsonParser::new(input, max_depth).parse()?;
        let canonical = codec.finish(node.clone())?;
        Ok(Self { node, canonical })
    }

    pub fn try_from_value(
        value: serde_json::Value,
        max_bytes: usize,
        max_depth: usize,
    ) -> Result<Self, CanonicalJsonError> {
        let codec = CanonicalJsonCodec::try_new(max_bytes, max_depth)?;
        let node = CanonicalNode::from_serde_value(value, 0, max_depth)?;
        let canonical = codec.finish(node.clone())?;
        Ok(Self { node, canonical })
    }

    pub fn canonical_bytes(&self) -> &[u8] {
        self.canonical.as_slice()
    }

    pub fn into_value(self) -> Result<serde_json::Value, CanonicalJsonError> {
        self.node.into_serde_value()
    }

    pub fn deserialize_with_limits<'de, D>(
        deserializer: D,
        max_bytes: usize,
        max_depth: usize,
    ) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let codec = CanonicalJsonCodec::try_new(max_bytes, max_depth).map_err(D::Error::custom)?;
        let node = BoundedNodeSeed {
            depth: 0,
            max_depth,
        }
        .deserialize(deserializer)?;
        let canonical = codec.finish(node.clone()).map_err(D::Error::custom)?;
        Ok(Self { node, canonical })
    }
}

impl Serialize for BoundedJsonValue {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        self.node.serialize(serializer)
    }
}

struct BoundedNodeSeed {
    depth: usize,
    max_depth: usize,
}

impl<'de> DeserializeSeed<'de> for BoundedNodeSeed {
    type Value = CanonicalNode;

    fn deserialize<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(BoundedNodeVisitor {
            depth: self.depth,
            max_depth: self.max_depth,
        })
    }
}

struct BoundedNodeVisitor {
    depth: usize,
    max_depth: usize,
}

impl<'de> Visitor<'de> for BoundedNodeVisitor {
    type Value = CanonicalNode;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("bounded canonical JSON")
    }

    fn visit_unit<E: DeError>(self) -> Result<Self::Value, E> {
        Ok(CanonicalNode::Null)
    }

    fn visit_none<E: DeError>(self) -> Result<Self::Value, E> {
        Ok(CanonicalNode::Null)
    }

    fn visit_bool<E: DeError>(self, value: bool) -> Result<Self::Value, E> {
        Ok(CanonicalNode::Bool(value))
    }

    fn visit_i64<E: DeError>(self, value: i64) -> Result<Self::Value, E> {
        Ok(CanonicalNode::I64(value))
    }

    fn visit_u64<E: DeError>(self, value: u64) -> Result<Self::Value, E> {
        Ok(CanonicalNode::U64(value))
    }

    fn visit_f64<E: DeError>(self, value: f64) -> Result<Self::Value, E> {
        canonical_decimal(value)
            .map(CanonicalNode::Decimal)
            .map_err(E::custom)
    }

    fn visit_str<E: DeError>(self, value: &str) -> Result<Self::Value, E> {
        Ok(CanonicalNode::String(value.to_string()))
    }

    fn visit_string<E: DeError>(self, value: String) -> Result<Self::Value, E> {
        Ok(CanonicalNode::String(value))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Self::Value, A::Error> {
        check_container_depth(self.depth, self.max_depth).map_err(A::Error::custom)?;
        let mut values = Vec::with_capacity(sequence.size_hint().unwrap_or(0));
        while let Some(value) = sequence.next_element_seed(BoundedNodeSeed {
            depth: self.depth + 1,
            max_depth: self.max_depth,
        })? {
            values.push(value);
        }
        Ok(CanonicalNode::Array(values))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        check_container_depth(self.depth, self.max_depth).map_err(A::Error::custom)?;
        let mut values = BTreeMap::new();
        while let Some(key) = map.next_key::<String>()? {
            let value = map.next_value_seed(BoundedNodeSeed {
                depth: self.depth + 1,
                max_depth: self.max_depth,
            })?;
            if values.insert(key, value).is_some() {
                return Err(A::Error::custom(CanonicalJsonError::DuplicateKey));
            }
        }
        Ok(CanonicalNode::Object(values))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Deserialize, PartialEq, Eq)]
    #[serde(deny_unknown_fields)]
    struct ClosedInput {
        mode: ClosedMode,
        required: Option<i64>,
        #[serde(default, with = "::serde_with::rust::double_option")]
        optional: Option<Option<i64>>,
    }

    #[derive(Debug, Deserialize, PartialEq, Eq)]
    #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
    enum ClosedMode {
        Enabled,
    }

    #[test]
    fn recursive_keys_are_stable_and_arrays_keep_semantic_order() {
        let codec = CanonicalJsonCodec::try_new(1_024, 8).unwrap();
        let first = codec
            .canonicalize(br#"{"z":{"b":2,"a":1},"items":[3,2,1]}"#)
            .unwrap();
        let second = codec
            .canonicalize(br#" { "items" : [3,2,1], "z" : {"a":1,"b":2} } "#)
            .unwrap();
        assert_eq!(first, second);
        assert_eq!(first.as_slice(), br#"{"items":[3,2,1],"z":{"a":1,"b":2}}"#);
    }

    #[test]
    fn decimal_spellings_have_one_finite_canonical_form() {
        let codec = CanonicalJsonCodec::try_new(128, 4).unwrap();
        let first = codec.canonicalize(br#"{"n":1.00,"z":-0.0}"#).unwrap();
        let second = codec.canonicalize(br#"{"z":0e12,"n":1e0}"#).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.as_slice(), br#"{"n":1.0,"z":0.0}"#);
        assert_eq!(
            codec.canonicalize(b"9007199254740993.0"),
            Err(CanonicalJsonError::IntegerOutOfRange)
        );
    }

    #[test]
    fn decoder_rejects_duplicate_unknown_enum_depth_size_and_bad_numbers() {
        let codec = CanonicalJsonCodec::try_new(128, 2).unwrap();
        assert_eq!(
            codec.canonicalize(br#"{"a":1,"a":2}"#),
            Err(CanonicalJsonError::DuplicateKey)
        );
        assert_eq!(
            codec.decode::<ClosedInput>(br#"{"mode":"ENABLED","required":null,"extra":1}"#),
            Err(CanonicalJsonError::ClosedTypeMismatch)
        );
        assert_eq!(
            codec.decode::<ClosedInput>(br#"{"mode":"UNKNOWN","required":null}"#),
            Err(CanonicalJsonError::ClosedTypeMismatch)
        );
        assert_eq!(
            codec.canonicalize(br#"[[[]]]"#),
            Err(CanonicalJsonError::DepthExceeded)
        );
        assert_eq!(
            codec.canonicalize(&vec![b' '; 129]),
            Err(CanonicalJsonError::InputTooLarge)
        );
        assert_eq!(
            codec.canonicalize(b"18446744073709551616"),
            Err(CanonicalJsonError::IntegerOutOfRange)
        );
        assert_eq!(
            codec.canonicalize(b"1e999"),
            Err(CanonicalJsonError::NonFiniteNumber)
        );
        assert_eq!(
            codec.encode(&f64::NAN),
            Err(CanonicalJsonError::NonFiniteNumber)
        );
    }

    #[test]
    fn missing_null_and_full_width_integers_remain_distinct() {
        let codec = CanonicalJsonCodec::try_new(512, 8).unwrap();
        let missing = codec
            .decode::<ClosedInput>(br#"{"mode":"ENABLED","required":null}"#)
            .unwrap();
        let null = codec
            .decode::<ClosedInput>(br#"{"mode":"ENABLED","required":null,"optional":null}"#)
            .unwrap();
        let integer = codec
            .decode::<ClosedInput>(
                br#"{"mode":"ENABLED","required":9223372036854775807,"optional":-9223372036854775808}"#,
            )
            .unwrap();
        assert_eq!(missing.optional, None);
        assert_eq!(null.optional, Some(None));
        assert_eq!(integer.required, Some(i64::MAX));
        assert_eq!(integer.optional, Some(Some(i64::MIN)));
    }

    #[test]
    fn unordered_values_use_explicit_stable_keys_and_reject_duplicates() {
        let mut values = vec![("b", 2), ("a", 1), ("c", 3)];
        sort_unordered_by_stable_key(&mut values, |value| value.0).unwrap();
        assert_eq!(values, vec![("a", 1), ("b", 2), ("c", 3)]);
        let mut duplicate = vec![("a", 1), ("a", 2)];
        assert_eq!(
            sort_unordered_by_stable_key(&mut duplicate, |value| value.0),
            Err(CanonicalJsonError::DuplicateStableKey)
        );
    }

    #[test]
    fn digest_is_fixed_width_domain_and_schema_separated() {
        let canonical = CanonicalJsonCodec::try_new(128, 4)
            .unwrap()
            .canonicalize(br#"{"a":1}"#)
            .unwrap();
        let digest = ContentDigest::compute("cost_fact.detail", 1, &canonical).unwrap();
        assert_eq!(digest.as_bytes().len(), 32);
        assert_eq!(digest.to_hex().len(), 64);
        assert_eq!(
            digest.to_hex(),
            "e30297571b0db7abb6536d330d5ce619d6dd915dc9d5039d41111c35cb3b702e"
        );
        assert_ne!(
            digest,
            ContentDigest::compute("analysis.measure", 1, &canonical).unwrap()
        );
        assert_ne!(
            digest,
            ContentDigest::compute("cost_fact.detail", 2, &canonical).unwrap()
        );
        assert_eq!(
            ContentDigest::try_from_slice(digest.as_bytes()).unwrap(),
            digest
        );
        assert_eq!(
            ContentDigest::try_from_slice(&[0; 31]),
            Err(ContentDigestError::InvalidDigestLength)
        );
        assert_eq!(
            ContentDigest::compute("Cost Fact", 1, &canonical),
            Err(ContentDigestError::InvalidDomain)
        );
        assert_eq!(
            ContentDigest::compute("cost_fact.detail", 0, &canonical),
            Err(ContentDigestError::InvalidSchemaVersion)
        );
    }
}
