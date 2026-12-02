use serde::{
    Deserialize, Deserializer,
    de::{IgnoredAny, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Value};

use crate::wire_usage::{
    WireEvidenceSource, WireField, WireIssueReason, WireMeter, WireUsageError,
    WireUsageObservation, WireUsageProfile,
};

const TOKEN_FIELDS: [WireField; 4] = [
    WireField::Meter(WireMeter::TokenUncachedInput),
    WireField::Meter(WireMeter::TokenCacheWrite),
    WireField::Meter(WireMeter::TokenCacheRead),
    WireField::Meter(WireMeter::TokenOutput),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WireQuantity {
    Known(i64),
    Missing,
    Malformed,
    Overflow,
}

impl Default for WireQuantity {
    fn default() -> Self {
        Self::Missing
    }
}

struct WireQuantityVisitor;

impl<'de> Visitor<'de> for WireQuantityVisitor {
    type Value = WireQuantity;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a non-negative integer token quantity")
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(if value < 0 {
            WireQuantity::Malformed
        } else {
            WireQuantity::Known(value)
        })
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(i64::try_from(value).map_or(WireQuantity::Overflow, WireQuantity::Known))
    }

    fn visit_f64<E>(self, _value: f64) -> Result<Self::Value, E> {
        Ok(WireQuantity::Malformed)
    }

    fn visit_bool<E>(self, _value: bool) -> Result<Self::Value, E> {
        Ok(WireQuantity::Malformed)
    }

    fn visit_str<E>(self, _value: &str) -> Result<Self::Value, E> {
        Ok(WireQuantity::Malformed)
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(WireQuantity::Malformed)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(WireQuantity::Malformed)
    }

    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        while sequence.next_element::<IgnoredAny>()?.is_some() {}
        Ok(WireQuantity::Malformed)
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(WireQuantity::Malformed)
    }
}

impl<'de> Deserialize<'de> for WireQuantity {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(WireQuantityVisitor)
    }
}

#[derive(Debug, Deserialize)]
struct AnthropicStreamUsageEvent<'a> {
    #[serde(rename = "type", borrow)]
    event_type: Option<&'a str>,
    message: Option<AnthropicStreamMessage>,
    usage: Option<AnthropicWireUsage>,
    delta: Option<AnthropicStreamDelta>,
}

#[derive(Debug, Deserialize)]
struct AnthropicStreamMessage {
    usage: Option<AnthropicWireUsage>,
}

#[derive(Debug, Deserialize)]
struct AnthropicStreamDelta {
    usage: Option<AnthropicWireUsage>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
struct AnthropicWireUsage {
    #[serde(default)]
    input_tokens: WireQuantity,
    #[serde(default)]
    cache_creation_input_tokens: WireQuantity,
    #[serde(default)]
    cache_read_input_tokens: WireQuantity,
    #[serde(default)]
    output_tokens: WireQuantity,
}

#[derive(Debug, Deserialize)]
struct AnthropicStreamEventKind<'a> {
    #[serde(rename = "type", borrow)]
    event_type: Option<&'a str>,
}

impl WireQuantity {
    const fn issue_reason(self) -> Option<WireIssueReason> {
        match self {
            Self::Known(_) => None,
            Self::Missing => Some(WireIssueReason::ExpectedFieldMissing),
            Self::Malformed => Some(WireIssueReason::MalformedValue),
            Self::Overflow => Some(WireIssueReason::ArithmeticOverflow),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ReducedField {
    quantity: Option<i64>,
    issue: Option<WireIssueReason>,
}

impl ReducedField {
    fn observe_fixed(&mut self, quantity: WireQuantity) {
        match quantity {
            WireQuantity::Known(quantity) => match self.quantity {
                None => self.quantity = Some(quantity),
                Some(existing) if existing == quantity => {}
                Some(existing) => {
                    self.quantity = None;
                    self.issue = Some(if quantity < existing {
                        WireIssueReason::SnapshotRegression
                    } else {
                        WireIssueReason::ComponentConflict
                    });
                }
            },
            WireQuantity::Missing => {}
            other => {
                self.quantity = None;
                self.issue = other.issue_reason();
            }
        }
    }

    fn observe_cumulative(&mut self, quantity: WireQuantity) {
        match quantity {
            WireQuantity::Known(quantity) => match self.quantity {
                None => self.quantity = Some(quantity),
                Some(existing) if quantity >= existing => self.quantity = Some(quantity),
                Some(_) => {
                    self.quantity = None;
                    self.issue = Some(WireIssueReason::SnapshotRegression);
                }
            },
            WireQuantity::Missing => {}
            other => {
                self.quantity = None;
                self.issue = other.issue_reason();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct AnthropicUsageReducer {
    profile: Option<WireUsageProfile>,
    uncached_input: ReducedField,
    cache_write: ReducedField,
    cache_read: ReducedField,
    output: ReducedField,
    saw_usage: bool,
}

impl AnthropicUsageReducer {
    pub(crate) fn opencode_go_messages() -> Self {
        Self {
            profile: Some(WireUsageProfile::OpencodeGoMessagesConversation),
            ..Self::default()
        }
    }
    pub(crate) fn command_code_messages() -> Self {
        Self {
            profile: Some(WireUsageProfile::CommandCodeMessagesConversation),
            ..Self::default()
        }
    }
    pub(crate) fn deepseek_messages() -> Self {
        Self {
            profile: Some(WireUsageProfile::DeepseekMessagesConversation),
            ..Self::default()
        }
    }
    pub(crate) fn cliproxyapi_messages() -> Self {
        Self {
            profile: Some(WireUsageProfile::CliproxyapiMessagesConversation),
            ..Self::default()
        }
    }
    pub(crate) fn siliconflow_messages() -> Self {
        Self {
            profile: Some(WireUsageProfile::SiliconflowMessagesConversation),
            ..Self::default()
        }
    }
    pub(crate) fn openrouter_messages() -> Self {
        Self {
            profile: Some(WireUsageProfile::OpenrouterMessagesConversation),
            ..Self::default()
        }
    }
    pub(crate) fn opencode_zen_messages() -> Self {
        Self {
            profile: Some(WireUsageProfile::OpencodeZenMessagesConversation),
            ..Self::default()
        }
    }
    pub(crate) fn newapi_messages() -> Self {
        Self {
            profile: Some(WireUsageProfile::NewApiMessagesConversation),
            ..Self::default()
        }
    }
    pub(crate) fn observe_event_bytes(&mut self, event: &str) -> bool {
        if matches!(
            self.profile,
            Some(
                WireUsageProfile::DeepseekMessagesConversation
                    | WireUsageProfile::CliproxyapiMessagesConversation
                    | WireUsageProfile::SiliconflowMessagesConversation
                    | WireUsageProfile::OpenrouterMessagesConversation
                    | WireUsageProfile::OpencodeZenMessagesConversation
                    | WireUsageProfile::NewApiMessagesConversation
                    | WireUsageProfile::OpencodeGoMessagesConversation
                    | WireUsageProfile::CommandCodeMessagesConversation
            )
        ) {
            let conflicts = crate::transform::channel_usage::duplicate_fields(
                self.profile.expect("declared Messages profile"),
                event.as_bytes(),
            );
            if !conflicts.is_empty()
                && let Ok(value) = serde_json::from_str::<Value>(event)
            {
                // Preserve independent fields while making every ambiguous
                // quantity unavailable before this reducer can be observed.
                let normalized = serde_json::to_string(&value).expect("JSON Value serialization");
                let observed = self.observe_wire_event_bytes(&normalized);
                for field in conflicts {
                    let reduced = match field {
                        WireField::Meter(WireMeter::TokenUncachedInput) => &mut self.uncached_input,
                        WireField::Meter(WireMeter::TokenCacheWrite) => &mut self.cache_write,
                        WireField::Meter(WireMeter::TokenCacheRead) => &mut self.cache_read,
                        WireField::Meter(WireMeter::TokenOutput) => &mut self.output,
                        _ => continue,
                    };
                    reduced.quantity = None;
                    reduced.issue = Some(WireIssueReason::ComponentConflict);
                }
                return observed;
            }
        }
        self.observe_wire_event_bytes(event)
    }

    fn observe_wire_event_bytes(&mut self, event: &str) -> bool {
        let parsed = match serde_json::from_str::<AnthropicStreamUsageEvent<'_>>(event) {
            Ok(parsed) => parsed,
            Err(_) => {
                let event_type = serde_json::from_str::<AnthropicStreamEventKind<'_>>(event)
                    .ok()
                    .and_then(|event| event.event_type);
                return match event_type {
                    Some("message_start") => {
                        self.saw_usage = true;
                        self.degrade_input_fields(WireIssueReason::MalformedValue);
                        true
                    }
                    Some("message_delta") => {
                        self.saw_usage = true;
                        self.output.quantity = None;
                        self.output.issue = Some(WireIssueReason::MalformedValue);
                        true
                    }
                    _ => false,
                };
            }
        };

        match parsed.event_type {
            Some("message_start") => {
                self.observe_wire_start(parsed.message.and_then(|message| message.usage))
            }
            Some("message_delta") => self.observe_wire_delta(
                parsed
                    .usage
                    .or_else(|| parsed.delta.and_then(|delta| delta.usage)),
            ),
            _ => false,
        }
    }

    #[cfg(test)]
    pub(crate) fn observe_event(&mut self, event: &Value) -> bool {
        match event.get("type").and_then(Value::as_str) {
            Some("message_start") => {
                let usage = event
                    .get("message")
                    .and_then(|message| message.get("usage"));
                self.observe_start(usage)
            }
            Some("message_delta") => {
                let usage = event
                    .get("usage")
                    .or_else(|| event.get("delta").and_then(|delta| delta.get("usage")));
                self.observe_delta(usage)
            }
            _ => false,
        }
    }

    fn observe_wire_start(&mut self, usage: Option<AnthropicWireUsage>) -> bool {
        let Some(usage) = usage else {
            return false;
        };
        self.saw_usage = true;
        self.uncached_input.observe_fixed(usage.input_tokens);
        if self.profile != Some(WireUsageProfile::DeepseekMessagesConversation) {
            self.cache_write
                .observe_fixed(usage.cache_creation_input_tokens);
        }
        self.cache_read.observe_fixed(usage.cache_read_input_tokens);
        if self.profile == Some(WireUsageProfile::DeepseekMessagesConversation) {
            self.output.observe_cumulative(usage.output_tokens);
        }
        true
    }

    fn observe_wire_delta(&mut self, usage: Option<AnthropicWireUsage>) -> bool {
        let Some(usage) = usage else {
            return false;
        };
        self.saw_usage = true;
        self.output.observe_cumulative(usage.output_tokens);
        true
    }

    #[cfg(test)]
    fn observe_start(&mut self, usage: Option<&Value>) -> bool {
        let Some(usage) = usage.filter(|usage| !usage.is_null()) else {
            return false;
        };
        self.saw_usage = true;
        let Some(usage) = usage.as_object() else {
            self.degrade_input_fields(WireIssueReason::MalformedValue);
            return true;
        };
        self.uncached_input
            .observe_fixed(read_quantity(usage, "input_tokens"));
        if self.profile != Some(WireUsageProfile::DeepseekMessagesConversation) {
            self.cache_write
                .observe_fixed(read_quantity(usage, "cache_creation_input_tokens"));
        }
        self.cache_read
            .observe_fixed(read_quantity(usage, "cache_read_input_tokens"));
        true
    }

    #[cfg(test)]
    fn observe_delta(&mut self, usage: Option<&Value>) -> bool {
        let Some(usage) = usage.filter(|usage| !usage.is_null()) else {
            return false;
        };
        self.saw_usage = true;
        let Some(usage) = usage.as_object() else {
            self.output.issue = Some(WireIssueReason::MalformedValue);
            self.output.quantity = None;
            return true;
        };
        self.output
            .observe_cumulative(read_quantity(usage, "output_tokens"));
        true
    }

    fn degrade_input_fields(&mut self, reason: WireIssueReason) {
        for field in [
            &mut self.uncached_input,
            &mut self.cache_write,
            &mut self.cache_read,
        ] {
            field.quantity = None;
            field.issue = Some(reason);
        }
    }

    pub(crate) fn snapshot_regression_observed(&self) -> bool {
        [
            self.uncached_input,
            self.cache_write,
            self.cache_read,
            self.output,
        ]
        .into_iter()
        .any(|field| field.issue == Some(WireIssueReason::SnapshotRegression))
    }

    pub(crate) fn finish(
        &self,
        usage_required: bool,
    ) -> Result<Option<WireUsageObservation>, WireUsageError> {
        if !self.saw_usage && !usage_required {
            return Ok(None);
        }
        let profile = self
            .profile
            .unwrap_or(WireUsageProfile::AnthropicConversation);
        let mut observation = WireUsageObservation::dispatched(profile);
        for (meter, field) in [
            (WireMeter::TokenUncachedInput, self.uncached_input),
            (WireMeter::TokenCacheWrite, self.cache_write),
            (WireMeter::TokenCacheRead, self.cache_read),
            (WireMeter::TokenOutput, self.output),
        ] {
            if !profile.is_meter_applicable(meter) {
                continue;
            }
            match (field.quantity, field.issue) {
                (_, Some(reason)) => observation.degrade(WireField::Meter(meter), reason)?,
                (Some(quantity), None) => observation.observe_meter(
                    meter,
                    quantity,
                    WireEvidenceSource::ProviderReported,
                )?,
                (None, None) if usage_required => observation.degrade(
                    WireField::Meter(meter),
                    WireIssueReason::ExpectedFieldMissing,
                )?,
                (None, None) => {}
            }
        }
        if profile == WireUsageProfile::DeepseekMessagesConversation {
            let known = |meter| match observation.meters().get(meter) {
                crate::wire_usage::WireValue::Known { quantity, .. } => Some(quantity.get()),
                _ => None,
            };
            if let (Some(input), Some(cached)) = (
                known(WireMeter::TokenUncachedInput),
                known(WireMeter::TokenCacheRead),
            ) {
                if let Some(total_input) = input.checked_add(cached) {
                    if known(WireMeter::TokenOutput)
                        .is_some_and(|output| total_input.checked_add(output).is_none())
                    {
                        for meter in [
                            WireMeter::TokenUncachedInput,
                            WireMeter::TokenCacheRead,
                            WireMeter::TokenOutput,
                        ] {
                            observation.degrade(
                                WireField::Meter(meter),
                                WireIssueReason::ArithmeticOverflow,
                            )?;
                        }
                    }
                } else {
                    for meter in [WireMeter::TokenUncachedInput, WireMeter::TokenCacheRead] {
                        observation.degrade(
                            WireField::Meter(meter),
                            WireIssueReason::ArithmeticOverflow,
                        )?;
                    }
                }
            }
        }
        Ok(Some(observation))
    }
}

#[cfg(test)]
fn observe_anthropic_stream_usage<'a>(
    events: impl IntoIterator<Item = &'a Value>,
    usage_required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    let mut reducer = AnthropicUsageReducer::default();
    for event in events {
        reducer.observe_event(event);
    }
    reducer.finish(usage_required)
}

pub fn observe_anthropic_response_usage_bytes(
    body: &[u8],
    usage_required: bool,
) -> Result<Option<WireUsageObservation>, WireUsageError> {
    let body = match serde_json::from_slice::<Value>(body) {
        Ok(body) => body,
        Err(_) if usage_required => {
            let mut observation = anthropic_observation();
            degrade_fields(
                &mut observation,
                TOKEN_FIELDS,
                WireIssueReason::MalformedValue,
            )?;
            return Ok(Some(observation));
        }
        Err(_) => return Ok(None),
    };
    let Some(usage) = body.get("usage").filter(|usage| !usage.is_null()) else {
        return if usage_required {
            let mut observation = anthropic_observation();
            degrade_fields(
                &mut observation,
                TOKEN_FIELDS,
                WireIssueReason::ExpectedFieldMissing,
            )?;
            Ok(Some(observation))
        } else {
            Ok(None)
        };
    };
    let Some(usage) = usage.as_object() else {
        let mut observation = anthropic_observation();
        degrade_fields(
            &mut observation,
            TOKEN_FIELDS,
            WireIssueReason::MalformedValue,
        )?;
        return Ok(Some(observation));
    };

    let mut observation = anthropic_observation();
    for (meter, quantity) in [
        (
            WireMeter::TokenUncachedInput,
            read_quantity(usage, "input_tokens"),
        ),
        (
            WireMeter::TokenCacheWrite,
            read_quantity(usage, "cache_creation_input_tokens"),
        ),
        (
            WireMeter::TokenCacheRead,
            read_quantity(usage, "cache_read_input_tokens"),
        ),
        (
            WireMeter::TokenOutput,
            read_quantity(usage, "output_tokens"),
        ),
    ] {
        match quantity {
            WireQuantity::Known(quantity) => {
                observation.observe_meter(meter, quantity, WireEvidenceSource::ProviderReported)?
            }
            other => observation.degrade(
                WireField::Meter(meter),
                other
                    .issue_reason()
                    .expect("non-known Anthropic quantity must carry a controlled reason"),
            )?,
        }
    }
    Ok(Some(observation))
}

fn anthropic_observation() -> WireUsageObservation {
    WireUsageObservation::dispatched(WireUsageProfile::AnthropicConversation)
}

fn read_quantity(object: &Map<String, Value>, field: &str) -> WireQuantity {
    let Some(value) = object.get(field) else {
        return WireQuantity::Missing;
    };
    if let Some(value) = value.as_i64() {
        return if value < 0 {
            WireQuantity::Malformed
        } else {
            WireQuantity::Known(value)
        };
    }
    if value.as_u64().is_some() {
        WireQuantity::Overflow
    } else {
        WireQuantity::Malformed
    }
}

fn degrade_fields(
    observation: &mut WireUsageObservation,
    fields: impl IntoIterator<Item = WireField>,
    reason: WireIssueReason,
) -> Result<(), WireUsageError> {
    for field in fields {
        observation.degrade(field, reason)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::wire_usage::WireValue;

    #[test]
    fn non_stream_preserves_four_mutually_exclusive_components_and_zero() {
        for body in [
            json!({"usage": {
                "input_tokens": 11,
                "cache_creation_input_tokens": 2,
                "cache_read_input_tokens": 3,
                "output_tokens": 7
            }}),
            json!({"usage": {
                "input_tokens": 0,
                "cache_creation_input_tokens": 0,
                "cache_read_input_tokens": 0,
                "output_tokens": 0
            }}),
        ] {
            let bytes = serde_json::to_vec(&body).unwrap();
            let observed = observe_anthropic_response_usage_bytes(&bytes, true)
                .unwrap()
                .unwrap();
            assert!(observed.issues().is_empty());
        }
    }

    #[test]
    fn missing_malformed_and_overflow_fields_never_default_to_zero() {
        let missing = observe_anthropic_response_usage_bytes(
            br#"{"usage":{"input_tokens":11,"output_tokens":7}}"#,
            true,
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            missing.meters().get(WireMeter::TokenCacheWrite),
            WireValue::Unavailable,
        );
        for bytes in [
            br#"{"usage":{"input_tokens":-1,"cache_creation_input_tokens":0,"cache_read_input_tokens":"three","output_tokens":7}}"#.as_slice(),
            br#"{"usage":{"input_tokens":9223372036854775808,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":7}}"#.as_slice(),
        ] {
            let observed = observe_anthropic_response_usage_bytes(bytes, true)
                .unwrap()
                .unwrap();
            assert!(!observed.issues().is_empty());
        }
    }

    #[test]
    fn stream_reducer_merges_start_inputs_with_cumulative_delta_output() {
        let events = [
            json!({"type":"message_start","message":{"usage":{
                "input_tokens":11,
                "cache_creation_input_tokens":2,
                "cache_read_input_tokens":3,
                "output_tokens":0
            }}}),
            json!({"type":"message_delta","usage":{"output_tokens":4}}),
            json!({"type":"message_delta","usage":{"output_tokens":7}}),
            json!({"type":"message_stop"}),
        ];
        let observed = observe_anthropic_stream_usage(events.iter(), true)
            .unwrap()
            .unwrap();
        assert_eq!(
            observed.meters().get(WireMeter::TokenUncachedInput),
            WireValue::known(11, WireEvidenceSource::ProviderReported).unwrap(),
        );
        assert_eq!(
            observed.meters().get(WireMeter::TokenCacheWrite),
            WireValue::known(2, WireEvidenceSource::ProviderReported).unwrap(),
        );
        assert_eq!(
            observed.meters().get(WireMeter::TokenCacheRead),
            WireValue::known(3, WireEvidenceSource::ProviderReported).unwrap(),
        );
        assert_eq!(
            observed.meters().get(WireMeter::TokenOutput),
            WireValue::known(7, WireEvidenceSource::ProviderReported).unwrap(),
        );
    }

    #[test]
    fn stream_reducer_marks_regression_and_terminal_missing_output() {
        let regressed = [
            json!({"type":"message_start","message":{"usage":{
                "input_tokens":11,
                "cache_creation_input_tokens":2,
                "cache_read_input_tokens":3
            }}}),
            json!({"type":"message_delta","usage":{"output_tokens":7}}),
            json!({"type":"message_delta","usage":{"output_tokens":6}}),
        ];
        let observed = observe_anthropic_stream_usage(regressed.iter(), true)
            .unwrap()
            .unwrap();
        assert!(
            observed
                .issues()
                .iter()
                .any(|issue| issue.reason == WireIssueReason::SnapshotRegression)
        );

        let start_only = [json!({"type":"message_start","message":{"usage":{
            "input_tokens":11,
            "cache_creation_input_tokens":2,
            "cache_read_input_tokens":3,
            "output_tokens":0
        }}})];
        let partial = observe_anthropic_stream_usage(start_only.iter(), true)
            .unwrap()
            .unwrap();
        assert_eq!(
            partial.meters().get(WireMeter::TokenOutput),
            WireValue::Unavailable,
        );
    }
}
