use cyder_database::{
    terminal_v17::TerminalRequestInputV17, terminal_v18::TerminalRequestInputV18,
};
use cyder_domain::request_evidence::{RequestRecordId, v17::RequestRecordV17};

#[derive(Clone, Debug)]
pub(super) enum TerminalRequestInput {
    V17(TerminalRequestInputV17),
    V18(TerminalRequestInputV18),
}

impl From<TerminalRequestInputV17> for TerminalRequestInput {
    fn from(input: TerminalRequestInputV17) -> Self {
        Self::V17(input)
    }
}

impl From<TerminalRequestInputV18> for TerminalRequestInput {
    fn from(input: TerminalRequestInputV18) -> Self {
        Self::V18(input)
    }
}

impl TerminalRequestInput {
    pub(super) fn request_id(&self) -> &RequestRecordId {
        match self {
            Self::V17(input) => input.envelope.request_id(),
            Self::V18(input) => input.envelope.request_id(),
        }
    }
    pub(super) fn request_record(&self) -> &RequestRecordV17 {
        match self {
            Self::V17(input) => input.envelope.request_record(),
            Self::V18(input) => input.envelope.request_record(),
        }
    }
    pub(super) fn record_id(&self) -> i64 {
        match self {
            Self::V17(input) => input.record_id,
            Self::V18(input) => input.record_id,
        }
    }
    pub(super) fn received_at(&self) -> i64 {
        match self {
            Self::V17(input) => input.received_at,
            Self::V18(input) => input.received_at,
        }
    }
    pub(super) fn total_duration_ms(&self) -> i64 {
        match self {
            Self::V17(input) => input.total_duration_ms,
            Self::V18(input) => input.total_duration_ms,
        }
    }
    pub(super) fn canonical_size_bytes(&self) -> usize {
        match self {
            Self::V17(input) => input.canonical_size_bytes(),
            Self::V18(input) => input.canonical_size_bytes(),
        }
    }
    pub(super) fn content_digest(&self) -> &str {
        match self {
            Self::V17(input) => input.envelope.content_digest(),
            Self::V18(input) => input.envelope.content_digest(),
        }
    }
    pub(super) fn schema_version(&self) -> u32 {
        match self {
            Self::V17(input) => input.envelope.schema_version(),
            Self::V18(_) => 18,
        }
    }
}
