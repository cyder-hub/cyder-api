use super::*;
use crate::{
    canonical::{CanonicalJsonCodec, MAX_CANONICAL_JSON_DEPTH},
    request_evidence::{
        terminal_core::TerminalCore,
        v22::{self, *},
    },
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalRecordInputV23 {
    pub record: RequestRecordV23,
    pub data: RequestRecordDataV23,
    pub tool: Option<RequestRecordToolV23>,
    pub artifacts: Vec<RequestArtifactV23>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalRecordV23(TerminalRecordInputV23, usize);

fn codec() -> CanonicalJsonCodec {
    CanonicalJsonCodec::try_new(MAX_TERMINAL_V22_BYTES, MAX_CANONICAL_JSON_DEPTH)
        .expect("fixed whole-request limits")
}
impl TerminalRecordV23 {
    pub fn try_new(mut input: TerminalRecordInputV23) -> Result<Self, EvidenceV23Error> {
        input.record.request_id =
            super::super::RequestRecordId::parse(input.record.request_id.as_str())
                .map_err(|_| v22::invalid("request_id", "invalid UUID"))?;
        input.data.validate_extensions()?;
        v22::terminal_core(&TerminalCore::from(&input))?;
        let bytes = codec()
            .encode(&input)
            .map_err(|_| v22::invalid("terminal", "JSON exceeds byte/depth bounds"))?;
        Ok(Self(input, bytes.len()))
    }
    pub fn input(&self) -> &TerminalRecordInputV23 {
        &self.0
    }
    pub fn into_input(self) -> TerminalRecordInputV23 {
        self.0
    }
    pub fn canonical_size_bytes(&self) -> usize {
        self.1
    }
    pub fn encode(&self) -> Result<Vec<u8>, EvidenceV23Error> {
        codec()
            .encode(&self.0)
            .map(|bytes| bytes.into_vec())
            .map_err(|_| v22::invalid("terminal", "JSON exceeds byte/depth bounds").into())
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, EvidenceV23Error> {
        let value = v22::decode_object_with_arrays(bytes, &["events"])?;
        let input = serde_json::from_value(value)
            .map_err(|_| v22::invalid("terminal", "invalid closed JSON field type"))?;
        Self::try_new(input)
    }
    pub fn owned_size_bytes(&self) -> Result<usize, EvidenceV23Error> {
        let mut size = v22::memory::OwnedBytesV22::new::<()>();
        size.add(v22::memory::terminal_owned_size::<Self>(
            &TerminalCore::from(&self.0),
        )?)?;
        if let Some(diagnostic) = &self.0.data.diagnostic_json {
            size.vec(&diagnostic.request.events)?;
            size.vec(&diagnostic.response.events)?;
        }
        Ok(size.finish())
    }
    pub fn historical_references(&self) -> HistoricalReferencesV22 {
        super::super::terminal_core::historical_references(&TerminalCore::from(&self.0))
    }
    pub fn diagnostic_json(&self) -> Option<String> {
        self.0.data.diagnostic_json.as_ref().map(|diagnostic| {
            String::from_utf8(
                codec()
                    .encode(diagnostic)
                    .expect("validated diagnostic")
                    .into_vec(),
            )
            .expect("JSON is UTF-8")
        })
    }
    pub fn detail_json(&self) -> String {
        String::from_utf8(
            codec()
                .encode(&self.0.data.detail_json)
                .expect("validated detail")
                .into_vec(),
        )
        .expect("JSON is UTF-8")
    }
    pub fn billing_json(&self) -> String {
        String::from_utf8(
            codec()
                .encode(&self.0.data.billing_json)
                .expect("validated billing")
                .into_vec(),
        )
        .expect("JSON is UTF-8")
    }
}
