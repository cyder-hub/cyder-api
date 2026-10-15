#[cfg(test)]
use cyder_database::terminal_v19::TerminalRequestInputV19;
#[cfg(test)]
use cyder_database::terminal_v20::TerminalRequestInputV20;
use cyder_database::terminal_v21::TerminalRequestInputV21;
#[cfg(test)]
use cyder_database::{
    terminal_v17::TerminalRequestInputV17, terminal_v18::TerminalRequestInputV18,
};
use cyder_domain::request_evidence::{RequestRecordId, v17::RequestRecordV17};

#[derive(Clone, Debug)]
pub(crate) enum TerminalRequestInput {
    #[cfg(test)]
    V17(TerminalRequestInputV17),
    #[cfg(test)]
    V18(TerminalRequestInputV18),
    #[cfg(test)]
    V19(TerminalRequestInputV19),
    #[cfg(test)]
    V20(TerminalRequestInputV20),
    V21(TerminalRequestInputV21),
}

#[cfg(test)]
impl From<TerminalRequestInputV17> for TerminalRequestInput {
    fn from(input: TerminalRequestInputV17) -> Self {
        Self::V17(input)
    }
}

#[cfg(test)]
impl From<TerminalRequestInputV18> for TerminalRequestInput {
    fn from(input: TerminalRequestInputV18) -> Self {
        Self::V18(input)
    }
}

#[cfg(test)]
impl From<TerminalRequestInputV19> for TerminalRequestInput {
    fn from(input: TerminalRequestInputV19) -> Self {
        Self::V19(input)
    }
}

#[cfg(test)]
impl From<TerminalRequestInputV20> for TerminalRequestInput {
    fn from(input: TerminalRequestInputV20) -> Self {
        Self::V20(input)
    }
}

impl From<TerminalRequestInputV21> for TerminalRequestInput {
    fn from(input: TerminalRequestInputV21) -> Self {
        Self::V21(input)
    }
}

impl TerminalRequestInput {
    pub(super) fn user_id(&self) -> Option<i64> {
        match self {
            Self::V21(input) => Some(input.envelope.user_identity().user_id()),
            #[cfg(test)]
            Self::V20(input) => Some(input.envelope.user_identity().user_id()),
            #[cfg(test)]
            _ => None,
        }
    }

    pub(super) fn request_id(&self) -> &RequestRecordId {
        match self {
            #[cfg(test)]
            Self::V17(input) => input.envelope.request_id(),
            #[cfg(test)]
            Self::V18(input) => input.envelope.request_id(),
            #[cfg(test)]
            Self::V19(input) => input.envelope.request_id(),
            #[cfg(test)]
            Self::V20(input) => input.envelope.request_id(),
            Self::V21(input) => input.envelope.request_id(),
        }
    }
    pub(super) fn request_record(&self) -> &RequestRecordV17 {
        match self {
            #[cfg(test)]
            Self::V17(input) => input.envelope.request_record(),
            #[cfg(test)]
            Self::V18(input) => input.envelope.request_record(),
            #[cfg(test)]
            Self::V19(input) => input.envelope.request_record(),
            #[cfg(test)]
            Self::V20(input) => input.envelope.request_record(),
            Self::V21(input) => input.envelope.request_record(),
        }
    }
    pub(super) fn record_id(&self) -> i64 {
        match self {
            #[cfg(test)]
            Self::V17(input) => input.record_id,
            #[cfg(test)]
            Self::V18(input) => input.record_id,
            #[cfg(test)]
            Self::V19(input) => input.record_id,
            #[cfg(test)]
            Self::V20(input) => input.graph.record_id,
            Self::V21(input) => input.record_id,
        }
    }
    pub(super) fn received_at(&self) -> i64 {
        match self {
            #[cfg(test)]
            Self::V17(input) => input.received_at,
            #[cfg(test)]
            Self::V18(input) => input.received_at,
            #[cfg(test)]
            Self::V19(input) => input.received_at,
            #[cfg(test)]
            Self::V20(input) => input.graph.received_at,
            Self::V21(input) => input.received_at,
        }
    }
    pub(super) fn total_duration_ms(&self) -> i64 {
        match self {
            #[cfg(test)]
            Self::V17(input) => input.total_duration_ms,
            #[cfg(test)]
            Self::V18(input) => input.total_duration_ms,
            #[cfg(test)]
            Self::V19(input) => input.total_duration_ms,
            #[cfg(test)]
            Self::V20(input) => input.graph.total_duration_ms,
            Self::V21(input) => input.total_duration_ms,
        }
    }
    pub(super) fn canonical_size_bytes(&self) -> usize {
        match self {
            #[cfg(test)]
            Self::V17(input) => input.canonical_size_bytes(),
            #[cfg(test)]
            Self::V18(input) => input.canonical_size_bytes(),
            #[cfg(test)]
            Self::V19(input) => input.canonical_size_bytes(),
            #[cfg(test)]
            Self::V20(input) => input.canonical_size_bytes(),
            Self::V21(input) => input.canonical_size_bytes(),
        }
    }
    pub(super) fn content_digest(&self) -> &str {
        match self {
            #[cfg(test)]
            Self::V17(input) => input.envelope.content_digest(),
            #[cfg(test)]
            Self::V18(input) => input.envelope.content_digest(),
            #[cfg(test)]
            Self::V19(input) => input.envelope.content_digest(),
            #[cfg(test)]
            Self::V20(input) => input.envelope.content_digest(),
            Self::V21(input) => input.envelope.content_digest(),
        }
    }
    pub(super) fn schema_version(&self) -> u32 {
        match self {
            #[cfg(test)]
            Self::V17(input) => input.envelope.schema_version(),
            #[cfg(test)]
            Self::V18(_) => 18,
            #[cfg(test)]
            Self::V19(_) => 19,
            #[cfg(test)]
            Self::V20(_) => 20,
            Self::V21(_) => 21,
        }
    }
}
