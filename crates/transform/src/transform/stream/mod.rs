//! Stream transform owner module.
//!
//! Owns transformer orchestration, session state, usage fallback, legacy
//! bridges, and controlled stream error helpers.

pub(crate) mod error;
mod output_images;
pub(crate) mod session;
pub(crate) mod transformer;
pub(crate) mod usage;

pub(crate) use session::AnthropicActiveBlockKind;
pub(crate) use session::StreamTransformContext;
pub use session::{AnthropicActiveBlockState, AnthropicSessionState};
pub use transformer::StreamTransformer;

#[cfg(test)]
mod tests;

mod deepseek;
