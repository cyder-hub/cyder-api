//! Code-owned channel definitions. APIs are not editable persistence resources.

mod config;
mod constraints;
mod definition;
mod identity;

pub use config::*;
pub use constraints::*;
pub use definition::*;
pub use identity::*;

#[cfg(test)]
mod tests;
