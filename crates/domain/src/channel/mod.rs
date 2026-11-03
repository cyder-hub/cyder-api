//! Code-owned channel definitions. APIs are not editable persistence resources.

mod config;
mod constraints;
mod definition;
mod generation_policy;
mod identity;
mod rules;

pub use config::*;
pub use constraints::*;
pub use definition::*;
pub use generation_policy::*;
pub use identity::*;
pub use rules::*;

#[cfg(test)]
mod go_command_tests;
#[cfg(test)]
mod tests;
