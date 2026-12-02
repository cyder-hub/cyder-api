//! Complete native request facts and strict storage bodies.
mod artifact;
mod billing;
mod body;
pub(crate) mod body_validation;
mod diagnostic;
mod events;
mod flags;
pub(crate) mod memory;
mod patch;
mod projection;
mod rows;
mod scalar;
mod status;
mod stored_billing;
mod terminal;
mod validate;

pub use billing::*;
pub use diagnostic::*;
pub use flags::*;
pub use rows::*;
pub use stored_billing::*;
pub use terminal::*;
use thiserror::Error;

pub const MAX_TERMINAL_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("invalid {field}: {reason}")]
pub struct EvidenceError {
    pub field: &'static str,
    pub reason: &'static str,
}
pub(crate) fn invalid(field: &'static str, reason: &'static str) -> EvidenceError {
    EvidenceError { field, reason }
}

#[cfg(test)]
mod contracts_tests;
#[cfg(test)]
mod tests;

pub use artifact::*;
pub use body::*;
pub use events::*;
pub use patch::*;
pub use projection::*;
pub use scalar::*;
pub use status::*;

pub const MAX_PRICING_ISSUES: usize = 128;

fn codec() -> crate::canonical::CanonicalJsonCodec {
    crate::canonical::CanonicalJsonCodec::try_new(
        MAX_TERMINAL_BYTES,
        crate::canonical::MAX_CANONICAL_JSON_DEPTH,
    )
    .expect("fixed terminal bounds")
}
pub(crate) fn decode_object_with_arrays(
    input: &[u8],
    extra_arrays: &[&str],
) -> Result<serde_json::Value, EvidenceError> {
    let value: serde_json::Value = codec()
        .decode(input)
        .map_err(|_| invalid("terminal", "invalid closed JSON, duplicate key or bounds"))?;
    // Serde struct visitors also accept positional arrays. Stored bodies
    // and references are objects; arrays are only the named collections.
    fn arrays(value: &serde_json::Value, field: Option<&str>, extra_arrays: &[&str]) -> bool {
        match value {
            serde_json::Value::Array(items) => {
                (field.is_some_and(|name| extra_arrays.contains(&name))
                    || matches!(
                        field,
                        Some(
                            "usage"
                                | "images"
                                | "issues"
                                | "fx"
                                | "uses"
                                | "version_ids"
                                | "planned_rules"
                                | "overrides"
                                | "conflicts"
                                | "artifacts"
                        )
                    ))
                    && items.iter().all(|item| arrays(item, None, extra_arrays))
            }
            serde_json::Value::Object(fields) => fields
                .iter()
                .all(|(name, value)| arrays(value, Some(name), extra_arrays)),
            _ => true,
        }
    }
    if !value.is_object() || !arrays(&value, None, extra_arrays) {
        return Err(invalid(
            "terminal",
            "bodies and historical references require object shapes",
        ));
    }
    Ok(value)
}

pub(crate) use memory::OwnedBytes;

#[cfg(test)]
mod events_tests;
