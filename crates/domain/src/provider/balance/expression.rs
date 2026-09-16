use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use rhai::{
    AST, Engine, EvalAltResult, ImmutableString, OptimizationLevel, ParseErrorType, Position,
};
use rust_decimal::Decimal;
use serde_json::value::RawValue;
use thiserror::Error;

use super::ProviderBalanceAmount;
use super::amount::parse_decimal;

pub const BALANCE_EXPRESSION_MAX_BYTES: usize = 2_048;
pub const BALANCE_EXPRESSION_MAX_DEPTH: usize = 32;
pub const BALANCE_EXPRESSION_MAX_OPERATIONS: u64 = 256;
pub const BALANCE_EXPRESSION_MAX_NUM_CALLS: usize = 32;
pub const BALANCE_RESPONSE_MAX_JSON_DEPTH: usize = 64;

#[derive(Clone)]
pub struct CompiledBalanceExpression {
    ast: AST,
}

impl std::fmt::Debug for CompiledBalanceExpression {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CompiledBalanceExpression")
            .finish_non_exhaustive()
    }
}

impl CompiledBalanceExpression {
    pub fn compile(expression: &str) -> Result<Self, ProviderBalanceExpressionError> {
        let normalized = validate_and_normalize(expression)?;
        let engine = build_engine(|_| Ok(Decimal::ZERO));
        let ast = engine.compile_expression(normalized).map_err(|error| {
            if matches!(error.err_type(), ParseErrorType::ExprTooDeep) {
                ProviderBalanceExpressionError::DepthLimitExceeded
            } else {
                ProviderBalanceExpressionError::InvalidSyntax
            }
        })?;
        Ok(Self { ast })
    }

    pub fn evaluate(
        &self,
        response_json: &str,
    ) -> Result<ProviderBalanceAmount, ProviderBalanceExpressionError> {
        let document = Arc::new(PreciseJsonNode::parse(response_json)?);
        let evaluation_error = Arc::new(Mutex::new(None));
        let captured_error = Arc::clone(&evaluation_error);
        let engine = build_engine(move |pointer| match document.number_at(pointer.as_str()) {
            Ok(value) => Ok(value),
            Err(error) => {
                *captured_error
                    .lock()
                    .expect("balance evaluation error lock") = Some(error);
                Err(runtime_error("balance value is unavailable"))
            }
        });
        match engine.eval_ast::<Decimal>(&self.ast) {
            Ok(value) => Ok(ProviderBalanceAmount::from_decimal(value)),
            Err(error) => {
                if let Some(error) = evaluation_error
                    .lock()
                    .expect("balance evaluation error lock")
                    .take()
                {
                    return Err(error);
                }
                if matches!(*error, EvalAltResult::ErrorTooManyOperations(..)) {
                    Err(ProviderBalanceExpressionError::OperationLimitExceeded)
                } else if matches!(*error, EvalAltResult::ErrorArithmetic(..)) {
                    Err(ProviderBalanceExpressionError::ArithmeticError)
                } else {
                    Err(ProviderBalanceExpressionError::EvaluationFailed)
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum ProviderBalanceExpressionError {
    #[error("balance expression must not be empty")]
    Empty,
    #[error("balance expression exceeds the byte limit")]
    TooLong,
    #[error("balance expression contains syntax outside the allowed numeric subset")]
    DisallowedSyntax,
    #[error("balance expression is invalid")]
    InvalidSyntax,
    #[error("balance expression exceeds the nesting limit")]
    DepthLimitExceeded,
    #[error("balance expression exceeds the num call limit")]
    NumCallLimitExceeded,
    #[error("balance expression exceeded its operation budget")]
    OperationLimitExceeded,
    #[error("balance response is not valid JSON")]
    InvalidJson,
    #[error("balance response exceeds the JSON nesting limit")]
    JsonDepthLimitExceeded,
    #[error("balance expression JSON Pointer is invalid")]
    InvalidJsonPointer,
    #[error("balance expression JSON Pointer did not resolve")]
    JsonPointerNotFound,
    #[error("balance expression selected a non-numeric JSON value")]
    NonNumericValue,
    #[error("balance expression selected an unsupported decimal value")]
    InvalidDecimal,
    #[error("balance expression arithmetic failed")]
    ArithmeticError,
    #[error("balance expression evaluation failed")]
    EvaluationFailed,
}

fn build_engine(
    num: impl Fn(ImmutableString) -> Result<Decimal, Box<EvalAltResult>> + Send + Sync + 'static,
) -> Engine {
    let mut engine = Engine::new_raw();
    engine
        .set_optimization_level(OptimizationLevel::None)
        .set_max_operations(BALANCE_EXPRESSION_MAX_OPERATIONS)
        .set_max_expr_depths(BALANCE_EXPRESSION_MAX_DEPTH, BALANCE_EXPRESSION_MAX_DEPTH)
        .register_fn("num", num)
        .register_fn("+", decimal_add)
        .register_fn("-", decimal_subtract)
        .register_fn("*", decimal_multiply)
        .register_fn("/", decimal_divide)
        .register_fn("+", decimal_positive)
        .register_fn("-", decimal_negative);
    engine
}

fn decimal_add(left: Decimal, right: Decimal) -> Result<Decimal, Box<EvalAltResult>> {
    left.checked_add(right)
        .ok_or_else(|| arithmetic_error("balance addition failed"))
}

fn decimal_subtract(left: Decimal, right: Decimal) -> Result<Decimal, Box<EvalAltResult>> {
    left.checked_sub(right)
        .ok_or_else(|| arithmetic_error("balance subtraction failed"))
}

fn decimal_multiply(left: Decimal, right: Decimal) -> Result<Decimal, Box<EvalAltResult>> {
    left.checked_mul(right)
        .ok_or_else(|| arithmetic_error("balance multiplication failed"))
}

fn decimal_divide(left: Decimal, right: Decimal) -> Result<Decimal, Box<EvalAltResult>> {
    if right.is_zero() {
        return Err(arithmetic_error("balance division failed"));
    }
    left.checked_div(right)
        .ok_or_else(|| arithmetic_error("balance division failed"))
}

fn decimal_positive(value: Decimal) -> Decimal {
    value
}

fn decimal_negative(value: Decimal) -> Decimal {
    -value
}

fn arithmetic_error(message: &str) -> Box<EvalAltResult> {
    EvalAltResult::ErrorArithmetic(message.to_string(), Position::NONE).into()
}

fn runtime_error(message: &str) -> Box<EvalAltResult> {
    EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into()
}

fn validate_and_normalize(expression: &str) -> Result<String, ProviderBalanceExpressionError> {
    if expression.trim().is_empty() {
        return Err(ProviderBalanceExpressionError::Empty);
    }
    if expression.len() > BALANCE_EXPRESSION_MAX_BYTES {
        return Err(ProviderBalanceExpressionError::TooLong);
    }

    let bytes = expression.as_bytes();
    let mut index = 0;
    let mut normalized = String::with_capacity(expression.len() + 16);
    let mut num_calls = 0;
    while index < bytes.len() {
        match bytes[index] {
            byte if byte.is_ascii_whitespace() => {
                normalized.push(byte as char);
                index += 1;
            }
            b'*' if matches!(bytes.get(index + 1), Some(b'*' | b'/')) => {
                return Err(ProviderBalanceExpressionError::DisallowedSyntax);
            }
            b'/' if matches!(bytes.get(index + 1), Some(b'/' | b'*')) => {
                return Err(ProviderBalanceExpressionError::DisallowedSyntax);
            }
            b'+' | b'-' | b'*' | b'/' | b'(' | b')' => {
                normalized.push(bytes[index] as char);
                index += 1;
            }
            b'0'..=b'9' => {
                let start = index;
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    index += 1;
                }
                let mut has_fraction = false;
                if index < bytes.len() && bytes[index] == b'.' {
                    has_fraction = true;
                    index += 1;
                    let fraction_start = index;
                    while index < bytes.len() && bytes[index].is_ascii_digit() {
                        index += 1;
                    }
                    if fraction_start == index {
                        return Err(ProviderBalanceExpressionError::DisallowedSyntax);
                    }
                }
                let literal = &expression[start..index];
                if parse_decimal(literal).is_none() {
                    return Err(ProviderBalanceExpressionError::InvalidDecimal);
                }
                normalized.push_str(literal);
                if !has_fraction {
                    normalized.push_str(".0");
                }
            }
            b'n' if expression[index..].starts_with("num") => {
                let after = index + 3;
                if expression[after..]
                    .chars()
                    .next()
                    .is_some_and(|character| character == '_' || character.is_alphanumeric())
                {
                    return Err(ProviderBalanceExpressionError::DisallowedSyntax);
                }
                let end = consume_num_call(expression, index)?;
                normalized.push_str(&expression[index..end]);
                num_calls += 1;
                if num_calls > BALANCE_EXPRESSION_MAX_NUM_CALLS {
                    return Err(ProviderBalanceExpressionError::NumCallLimitExceeded);
                }
                index = end;
            }
            _ => return Err(ProviderBalanceExpressionError::DisallowedSyntax),
        }
    }
    Ok(normalized)
}

fn consume_num_call(
    expression: &str,
    start: usize,
) -> Result<usize, ProviderBalanceExpressionError> {
    let bytes = expression.as_bytes();
    let mut index = start + 3;
    skip_ascii_whitespace(bytes, &mut index);
    if bytes.get(index) != Some(&b'(') {
        return Err(ProviderBalanceExpressionError::DisallowedSyntax);
    }
    index += 1;
    skip_ascii_whitespace(bytes, &mut index);
    if bytes.get(index) != Some(&b'"') {
        return Err(ProviderBalanceExpressionError::DisallowedSyntax);
    }
    let literal_start = index;
    index += 1;
    let mut escaped = false;
    let mut closed = false;
    while index < bytes.len() {
        let byte = bytes[index];
        index += 1;
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            closed = true;
            break;
        } else if byte.is_ascii_control() {
            return Err(ProviderBalanceExpressionError::DisallowedSyntax);
        }
    }
    if !closed {
        return Err(ProviderBalanceExpressionError::InvalidSyntax);
    }
    let pointer = serde_json::from_str::<String>(&expression[literal_start..index])
        .map_err(|_| ProviderBalanceExpressionError::InvalidSyntax)?;
    validate_pointer_syntax(&pointer)?;
    skip_ascii_whitespace(bytes, &mut index);
    if bytes.get(index) != Some(&b')') {
        return Err(ProviderBalanceExpressionError::DisallowedSyntax);
    }
    Ok(index + 1)
}

fn skip_ascii_whitespace(bytes: &[u8], index: &mut usize) {
    while bytes.get(*index).is_some_and(u8::is_ascii_whitespace) {
        *index += 1;
    }
}

fn validate_pointer_syntax(pointer: &str) -> Result<(), ProviderBalanceExpressionError> {
    if !pointer.is_empty() && !pointer.starts_with('/') {
        return Err(ProviderBalanceExpressionError::InvalidJsonPointer);
    }
    for token in pointer.split('/').skip(1) {
        decode_pointer_token(token)?;
    }
    Ok(())
}

#[derive(Debug)]
enum PreciseJsonNode {
    Null,
    Bool,
    String(String),
    Number(String),
    Array(Vec<Self>),
    Object(BTreeMap<String, Self>),
}

impl PreciseJsonNode {
    fn parse(input: &str) -> Result<Self, ProviderBalanceExpressionError> {
        let raw = serde_json::from_str::<Box<RawValue>>(input)
            .map_err(|_| ProviderBalanceExpressionError::InvalidJson)?;
        Self::from_raw(&raw, 0)
    }

    fn from_raw(raw: &RawValue, depth: usize) -> Result<Self, ProviderBalanceExpressionError> {
        let text = raw.get();
        match text.as_bytes().first().copied() {
            Some(b'{') => {
                if depth >= BALANCE_RESPONSE_MAX_JSON_DEPTH {
                    return Err(ProviderBalanceExpressionError::JsonDepthLimitExceeded);
                }
                let values = serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(text)
                    .map_err(|_| ProviderBalanceExpressionError::InvalidJson)?;
                values
                    .into_iter()
                    .map(|(key, value)| Ok((key, Self::from_raw(&value, depth + 1)?)))
                    .collect::<Result<_, _>>()
                    .map(Self::Object)
            }
            Some(b'[') => {
                if depth >= BALANCE_RESPONSE_MAX_JSON_DEPTH {
                    return Err(ProviderBalanceExpressionError::JsonDepthLimitExceeded);
                }
                let values = serde_json::from_str::<Vec<Box<RawValue>>>(text)
                    .map_err(|_| ProviderBalanceExpressionError::InvalidJson)?;
                values
                    .into_iter()
                    .map(|value| Self::from_raw(&value, depth + 1))
                    .collect::<Result<_, _>>()
                    .map(Self::Array)
            }
            Some(b'"') => serde_json::from_str(text)
                .map(Self::String)
                .map_err(|_| ProviderBalanceExpressionError::InvalidJson),
            Some(b't') | Some(b'f') => Ok(Self::Bool),
            Some(b'n') => Ok(Self::Null),
            Some(b'-' | b'0'..=b'9') => Ok(Self::Number(text.to_string())),
            _ => Err(ProviderBalanceExpressionError::InvalidJson),
        }
    }

    fn number_at(&self, pointer: &str) -> Result<Decimal, ProviderBalanceExpressionError> {
        let mut current = self;
        if !pointer.is_empty() {
            if !pointer.starts_with('/') {
                return Err(ProviderBalanceExpressionError::InvalidJsonPointer);
            }
            for raw_token in pointer.split('/').skip(1) {
                let token = decode_pointer_token(raw_token)?;
                current = match current {
                    Self::Object(values) => values
                        .get(&token)
                        .ok_or(ProviderBalanceExpressionError::JsonPointerNotFound)?,
                    Self::Array(values) => {
                        let index = parse_array_index(&token)
                            .ok_or(ProviderBalanceExpressionError::JsonPointerNotFound)?;
                        values
                            .get(index)
                            .ok_or(ProviderBalanceExpressionError::JsonPointerNotFound)?
                    }
                    _ => return Err(ProviderBalanceExpressionError::JsonPointerNotFound),
                };
            }
        }
        match current {
            Self::Number(value) | Self::String(value) => {
                parse_decimal(value).ok_or(ProviderBalanceExpressionError::InvalidDecimal)
            }
            Self::Null | Self::Bool | Self::Array(_) | Self::Object(_) => {
                Err(ProviderBalanceExpressionError::NonNumericValue)
            }
        }
    }
}

fn decode_pointer_token(token: &str) -> Result<String, ProviderBalanceExpressionError> {
    let mut decoded = String::with_capacity(token.len());
    let mut chars = token.chars();
    while let Some(character) = chars.next() {
        if character != '~' {
            decoded.push(character);
            continue;
        }
        match chars.next() {
            Some('0') => decoded.push('~'),
            Some('1') => decoded.push('/'),
            _ => return Err(ProviderBalanceExpressionError::InvalidJsonPointer),
        }
    }
    Ok(decoded)
}

fn parse_array_index(token: &str) -> Option<usize> {
    if token.is_empty() || token.starts_with('+') || (token.starts_with('0') && token.len() != 1) {
        return None;
    }
    token.parse().ok()
}
