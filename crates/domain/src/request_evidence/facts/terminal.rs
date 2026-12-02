use super::*;
use crate::canonical::{CanonicalJsonCodec, MAX_CANONICAL_JSON_DEPTH};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalRecordInput {
    pub record: RequestRecordFact,
    pub data: RequestDataFact,
    pub tools: Vec<RequestToolFact>,
    pub artifacts: Vec<RequestArtifactFact>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalRecord(TerminalRecordInput, usize);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolHistoricalReferences {
    pub tool_ordinal: u32,
    pub tool_kind: ToolKind,
    pub owner: crate::request_evidence::facts::OwnerHistoricalReferences,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoricalReferences {
    pub primary: crate::request_evidence::facts::OwnerHistoricalReferences,
    pub tools: Vec<ToolHistoricalReferences>,
    pub patch_version_ids: Vec<FactId>,
    pub fx_rate_fact_ids: Vec<FactId>,
}
fn codec() -> CanonicalJsonCodec {
    CanonicalJsonCodec::try_new(MAX_TERMINAL_BYTES, MAX_CANONICAL_JSON_DEPTH)
        .expect("fixed terminal limits")
}
impl TerminalRecord {
    pub fn try_new(mut input: TerminalRecordInput) -> Result<Self, EvidenceError> {
        input.record.request_id =
            super::super::RequestRecordId::parse(input.record.request_id.as_str())
                .map_err(|_| invalid("request_id", "invalid UUID"))?;
        input.tools.sort_by_key(|tool| tool.tool_ordinal);
        super::validate::terminal(&input)?;
        let bytes = codec()
            .encode(&input)
            .map_err(|_| invalid("terminal", "JSON exceeds byte/depth bounds"))?;
        Ok(Self(input, bytes.len()))
    }
    pub fn input(&self) -> &TerminalRecordInput {
        &self.0
    }
    pub fn into_input(self) -> TerminalRecordInput {
        self.0
    }
    pub fn canonical_size_bytes(&self) -> usize {
        self.1
    }
    pub fn encode(&self) -> Result<Vec<u8>, EvidenceError> {
        codec()
            .encode(&self.0)
            .map(|b| b.into_vec())
            .map_err(|_| invalid("terminal", "JSON exceeds byte/depth bounds"))
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, EvidenceError> {
        let value =
            crate::request_evidence::facts::decode_object_with_arrays(bytes, &["tools", "events"])?;
        let input = serde_json::from_value(value)
            .map_err(|_| invalid("terminal", "invalid closed JSON field type"))?;
        Self::try_new(input)
    }
    pub fn detail_json(&self) -> String {
        encode_json(&self.0.data.detail_json)
    }
    pub fn billing_json(&self) -> String {
        encode_json(&self.0.data.billing_json.stored_body())
    }
    pub fn diagnostic_json(&self) -> Option<String> {
        self.0.data.diagnostic_json.as_ref().map(encode_json)
    }
    pub fn cost_debit_picos(&self) -> Option<i64> {
        let total = self.0.tools.iter().fold(
            self.0.data.primary_wallet_amount_picos.get(),
            |sum, tool| sum + tool.wallet_amount_picos.get(),
        );
        (total > 0).then_some(-total)
    }
    pub fn historical_references(&self) -> HistoricalReferences {
        let input = &self.0;
        HistoricalReferences {
            primary: input
                .data
                .billing_json
                .historical_references(input.record.model_version_id),
            tools: input
                .tools
                .iter()
                .map(|t| ToolHistoricalReferences {
                    tool_ordinal: t.tool_ordinal,
                    tool_kind: t.tool_kind,
                    owner: t.billing_json.historical_references(t.model_version_id),
                })
                .collect(),
            patch_version_ids: input
                .data
                .detail_json
                .patch
                .as_ref()
                .map(|p| p.version_ids.clone())
                .unwrap_or_default(),
            fx_rate_fact_ids: input
                .data
                .billing_json
                .fx
                .iter()
                .map(|f| f.fx_rate_fact_id)
                .collect(),
        }
    }
    /// Queued payload accounting includes allocation capacity and every tool body.
    pub fn owned_size_bytes(&self) -> Result<usize, EvidenceError> {
        let mut size = crate::request_evidence::facts::memory::OwnedBytes::new::<Self>();
        let r = &self.0.record;
        let d = &self.0.data.detail_json;
        let b = &self.0.data.billing_json;
        size.text(r.request_id.as_str())?;
        for text in [
            &r.client_request_id,
            &r.requested_model_name,
            &r.resolved_patch_suffix,
            &r.upstream_reported_model,
            &d.client_ip,
            &d.error_summary,
            &d.actual_upstream_method,
        ]
        .into_iter()
        .flatten()
        {
            size.string(text)?;
        }
        for url in [&d.downstream_url, &d.actual_upstream_url]
            .into_iter()
            .flatten()
        {
            size.add(url.owned_capacity())?;
        }
        if let Some(patch) = &d.patch {
            size.vec(&patch.version_ids)?;
            if let Some(plan) = &patch.planned_rules {
                size.vec(plan)?;
            }
            size.vec(&patch.overrides)?;
            size.vec(&patch.conflicts)?;
        }
        b.owned_bytes(&mut size)?;
        size.vec(&b.fx)?;
        for fx in &b.fx {
            size.vec(&fx.uses)?;
            size.vec(&fx.issues)?;
        }
        size.vec(&self.0.tools)?;
        for tool in &self.0.tools {
            if let Some(text) = &tool.upstream_reported_model {
                size.string(text)?;
            }
            tool.billing_json.owned_bytes(&mut size)?;
        }
        if let Some(diagnostic) = &self.0.data.diagnostic_json {
            size.vec(&diagnostic.request.events)?;
            size.vec(&diagnostic.response.events)?;
        }
        size.vec(&self.0.artifacts)?;
        for artifact in &self.0.artifacts {
            for hash in [&artifact.content_sha256, &artifact.object_sha256]
                .into_iter()
                .flatten()
            {
                size.string(hash)?;
            }
        }
        Ok(size.finish())
    }
}
fn encode_json(value: &impl Serialize) -> String {
    String::from_utf8(
        codec()
            .encode(value)
            .expect("validated terminal JSON")
            .into_vec(),
    )
    .expect("JSON is UTF-8")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerHistoricalReferences {
    pub model_version_id: Option<FactId>,
    pub billing_profile_version_id: Option<FactId>,
    pub rate_card_version_id: Option<FactId>,
    pub schedule_version_id: Option<FactId>,
    pub pricing_adjustment_id: Option<FactId>,
}
