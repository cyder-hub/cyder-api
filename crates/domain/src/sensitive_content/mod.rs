//! User-owned sensitive content contracts. Text remains secret in Debug and errors;
//! replacement digests deliberately use plain, unsalted SHA-256.

pub mod limits;
pub mod matcher;
pub mod policy;
pub mod presets;
pub mod replacement;
pub mod restore;
pub mod summary;

pub use matcher::{
    CompiledPolicy, ProtectionFailure, ProtectionResult, ProtectionStats, TextLimits,
};
pub use policy::*;
pub use presets::{CATALOG_VERSION, PresetId, preset_catalog};
pub use replacement::{BudgetKind, ProcessingError};
pub use restore::{PrefixRestoration, PrefixVisit, RestorationResult, RestoreMap};
pub use summary::*;

#[cfg(test)]
mod core_tests;
#[cfg(test)]
mod tests;
