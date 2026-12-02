//! OpenCode Zen conversation usage: the platform's own field ownership.
//!
//! Zen reuses the shared codecs, so the four entries follow the same
//! prompt/completion, input/output and `usageMetadata` shapes as their wires.
//! The platform `cost` string frame and the `cost` field are metadata: they are
//! never read here and never change a token fact.
use super::*;

pub(in crate::transform) fn observe_bytes(
    profile: WireUsageProfile,
    body: &[u8],
    required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    super::observe_declared_usage_bytes(profile, body, required)
}

pub(in crate::transform) fn observe_value(
    profile: WireUsageProfile,
    body: &Value,
    required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    super::observe_declared_usage(profile, body, required)
}
