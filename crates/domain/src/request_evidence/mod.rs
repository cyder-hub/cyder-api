//! Immutable request evidence contracts shared by gateway, application, and persistence.

mod artifact;
mod channel_patch;
mod channel_snapshot;
mod diagnostic;
mod generation_selection;
pub(crate) mod normalization;
mod record;
mod shared;
mod status;
mod transform;
pub mod v17;
pub mod v18;
pub mod v19;
pub mod v20;
pub mod v21;
pub mod v22;
pub mod v23;
pub mod v24;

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

pub(crate) mod terminal_core;
