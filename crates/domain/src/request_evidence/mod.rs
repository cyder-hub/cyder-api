//! Immutable request evidence contracts shared by gateway, application, and persistence.

mod artifact;
mod channel_patch;
mod channel_snapshot;
mod diagnostic;
pub mod facts;
mod generation_selection;
pub(crate) mod normalization;
mod record;
mod shared;
mod status;
mod transform;

pub use artifact::*;
pub use channel_patch::*;
pub use channel_snapshot::*;
pub use diagnostic::*;
pub use generation_selection::*;
pub use normalization::normalize_url;
pub use record::*;
pub use shared::*;
pub use status::*;
pub use transform::*;
