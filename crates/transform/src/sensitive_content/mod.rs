//! Explicit conversation text access. Unknown extensions and opaque wire data
//! remain in their original Value; diagnostics never carry business JSON keys.
use cyder_domain::sensitive_content::{ProcessingError, ProtectionStats, RestoreMap};
use serde::Serialize;
use thiserror::Error;

mod json_text;
mod request;
mod response;
mod response_bytes;
#[cfg(test)]
mod response_bytes_tests;
#[cfg(test)]
mod response_tests;
pub mod stream;
#[cfg(test)]
mod tests;

pub use request::protect_request;
pub use response::{JsonOutputMode, ResponseRestoration, json_output_mode, restore_response};
pub use response_bytes::{ResponseJsonRestoration, restore_response_json};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TextField {
    System,
    Message,
    Reasoning,
    Refusal,
    ToolArguments,
    ToolResult,
    ToolDescription,
    SchemaAnnotation,
    Code,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct SafeTextPath {
    pub field: TextField,
    pub item: Option<usize>,
    pub part: Option<usize>,
    pub tool: Option<usize>,
}
impl SafeTextPath {
    fn field(field: TextField) -> Self {
        Self {
            field,
            item: None,
            part: None,
            tool: None,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum TextAccessError {
    #[error("declared JSON text is invalid")]
    InvalidJson,
    #[error("business JSON exceeds the depth limit")]
    JsonDepth,
    #[error("supported text field has an invalid structure")]
    InvalidStructure,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum TextProtectionError {
    #[error(transparent)]
    Core(#[from] ProcessingError),
    #[error(transparent)]
    Access(#[from] TextAccessError),
}
#[derive(Debug, Error)]
#[error("{error}")]
pub struct TextProtectionFailure {
    pub error: TextProtectionError,
    pub path: Option<SafeTextPath>,
    pub stats: ProtectionStats,
}
impl From<ProcessingError> for TextProtectionFailure {
    fn from(error: ProcessingError) -> Self {
        Self {
            error: error.into(),
            path: None,
            stats: ProtectionStats::default(),
        }
    }
}
impl TextProtectionFailure {
    fn access(error: TextAccessError, path: SafeTextPath) -> Self {
        Self {
            error: error.into(),
            path: Some(path),
            stats: ProtectionStats::default(),
        }
    }
}
#[derive(Debug)]
pub struct RequestProtection {
    pub changed: bool,
    pub restore_map: RestoreMap,
    pub stats: ProtectionStats,
}
