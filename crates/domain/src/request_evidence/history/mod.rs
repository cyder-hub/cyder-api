//! Frozen Evidence V11–V14 contracts. Never re-exported as current writer DTOs.
//! History validation uses frozen rating V2, not the current channel rating engine.

mod billing;
mod diagnostic;
mod envelope;
mod profiles;
mod record;

pub use billing::*;
pub use diagnostic::*;
pub use envelope::*;
pub use profiles::UpstreamProfileType;
pub use record::*;

pub use super::artifact::*;
pub use super::billing_facts::*;

pub(crate) use super::shared::NormalizedText;
pub use super::transform::*;
pub use super::{
    ApiKeySnapshot, ArtifactInitialManifestV4, ErrorFacts, LogicalModelSnapshot, ModelSnapshot,
    ProviderSnapshot, RequestRecordId, RequestRecordValidationError, RequestTiming,
    RequestTimingInput, RequestedModelNamespace, RequestedModelVariant, TerminalOutcome,
    UpstreamSnapshot, UrlSnapshot, validate_actual_response,
};

pub mod channel_v15;
pub use channel_v15::{EvidenceEnvelopeV15, EvidenceEnvelopeV15ReadError};
