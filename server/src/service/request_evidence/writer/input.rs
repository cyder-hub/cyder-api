#[cfg(test)]
use cyder_database::terminal_v19::TerminalRequestInputV19;
#[cfg(test)]
use cyder_database::terminal_v20::TerminalRequestInputV20;
#[cfg(test)]
use cyder_database::terminal_v21::TerminalRequestInputV21;
#[cfg(test)]
use cyder_database::{
    terminal_v17::TerminalRequestInputV17, terminal_v18::TerminalRequestInputV18,
};
use cyder_domain::request_evidence::RequestRecordId;
#[cfg(test)]
use cyder_domain::request_evidence::v17::RequestRecordV17;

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
    #[cfg(test)]
    V21(TerminalRequestInputV21),
    V22(Box<super::super::terminal_v22::NativeTerminalInputV22>),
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

#[cfg(test)]
impl From<TerminalRequestInputV21> for TerminalRequestInput {
    fn from(input: TerminalRequestInputV21) -> Self {
        Self::V21(input)
    }
}

impl From<super::super::terminal_v22::NativeTerminalInputV22> for TerminalRequestInput {
    fn from(input: super::super::terminal_v22::NativeTerminalInputV22) -> Self {
        Self::V22(Box::new(input))
    }
}

impl TerminalRequestInput {
    pub(super) fn user_id(&self) -> Option<i64> {
        match self {
            Self::V22(input) => Some(input.terminal().input().record.user_id.get()),
            #[cfg(test)]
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
            Self::V22(input) => &input.terminal().input().record.request_id,
            #[cfg(test)]
            Self::V21(input) => input.envelope.request_id(),
        }
    }
    pub(super) fn api_key_id(&self) -> i64 {
        match self {
            Self::V22(input) => input.terminal().input().record.api_key_id.get(),
            #[cfg(test)]
            Self::V21(input) => input.envelope.request_record().api_key_id,
            #[cfg(test)]
            Self::V17(input) => input.envelope.request_record().api_key_id,
            #[cfg(test)]
            Self::V18(input) => input.envelope.request_record().api_key_id,
            #[cfg(test)]
            Self::V19(input) => input.envelope.request_record().api_key_id,
            #[cfg(test)]
            Self::V20(input) => input.envelope.request_record().api_key_id,
        }
    }
    #[cfg(test)]
    pub(super) fn request_record(&self) -> Option<&RequestRecordV17> {
        match self {
            Self::V22(_) => None,
            Self::V17(input) => Some(input.envelope.request_record()),
            Self::V18(input) => Some(input.envelope.request_record()),
            Self::V19(input) => Some(input.envelope.request_record()),
            Self::V20(input) => Some(input.envelope.request_record()),
            #[cfg(test)]
            Self::V21(input) => Some(input.envelope.request_record()),
        }
    }
    pub(super) fn record_id(&self) -> i64 {
        match self {
            Self::V22(input) => input.terminal().input().record.record_id.get(),
            #[cfg(test)]
            Self::V17(input) => input.record_id,
            #[cfg(test)]
            Self::V18(input) => input.record_id,
            #[cfg(test)]
            Self::V19(input) => input.record_id,
            #[cfg(test)]
            Self::V20(input) => input.graph.record_id,
            #[cfg(test)]
            Self::V21(input) => input.record_id,
        }
    }
    pub(super) fn received_at(&self) -> i64 {
        match self {
            Self::V22(input) => input.terminal().input().record.received_at,
            #[cfg(test)]
            Self::V17(input) => input.received_at,
            #[cfg(test)]
            Self::V18(input) => input.received_at,
            #[cfg(test)]
            Self::V19(input) => input.received_at,
            #[cfg(test)]
            Self::V20(input) => input.graph.received_at,
            #[cfg(test)]
            Self::V21(input) => input.received_at,
        }
    }
    pub(super) fn total_duration_ms(&self) -> i64 {
        match self {
            Self::V22(input) => input.terminal().input().record.total_duration_ms,
            #[cfg(test)]
            Self::V17(input) => input.total_duration_ms,
            #[cfg(test)]
            Self::V18(input) => input.total_duration_ms,
            #[cfg(test)]
            Self::V19(input) => input.total_duration_ms,
            #[cfg(test)]
            Self::V20(input) => input.graph.total_duration_ms,
            #[cfg(test)]
            Self::V21(input) => input.total_duration_ms,
        }
    }
    pub(super) fn canonical_size_bytes(&self) -> usize {
        match self {
            Self::V22(input) => input.canonical_size_bytes(),
            #[cfg(test)]
            Self::V17(input) => input.canonical_size_bytes(),
            #[cfg(test)]
            Self::V18(input) => input.canonical_size_bytes(),
            #[cfg(test)]
            Self::V19(input) => input.canonical_size_bytes(),
            #[cfg(test)]
            Self::V20(input) => input.canonical_size_bytes(),
            #[cfg(test)]
            Self::V21(input) => input.canonical_size_bytes(),
        }
    }
    pub(super) fn buffered_size_bytes(&self) -> Result<usize, super::EvidenceGapReason> {
        match self {
            Self::V22(input) => input
                .buffered_size_bytes()
                .map_err(|_| super::EvidenceGapReason::EnvelopeExceedsBufferBudget),
            #[cfg(test)]
            _ => Ok(self.canonical_size_bytes()),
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
            #[cfg(test)]
            Self::V21(_) => 21,
            Self::V22(_) => 22,
        }
    }
}
