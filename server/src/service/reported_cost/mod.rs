mod decimal;

use serde::{Deserialize, Deserializer};
use serde_json::{Value, value::RawValue};
use sha2::{Digest, Sha256};

use crate::{
    cost::rating::{
        MAX_REPORTED_COST_DETAILS_BYTES, MAX_REPORTED_COST_RAW_SCALAR_CHARS,
        OPENROUTER_REPORTED_COST_JSON_PATH, RatingFingerprint, ReportedCostDetails,
        ReportedCostEvidence, ReportedCostProfile, ReportedCostState,
    },
    service::transform::stream::usage::is_openai_final_usage_snapshot,
    utils::sse::SseEvent,
};

use self::decimal::{ReportedCostScalarError, parse_json_number_picos};

const INVALID_USAGE_SHAPE: &str = "INVALID_USAGE_SHAPE";
const TRUNCATED_DETAILS_JSON: &str = r#"{"truncated":true}"#;

#[derive(Default)]
enum RawCostField {
    #[default]
    Missing,
    Present(Box<RawValue>),
}

fn deserialize_raw_cost<'de, D>(deserializer: D) -> Result<RawCostField, D::Error>
where
    D: Deserializer<'de>,
{
    Box::<RawValue>::deserialize(deserializer).map(RawCostField::Present)
}

#[derive(Default)]
enum RawUsageField {
    #[default]
    Missing,
    Present(Box<RawValue>),
}

fn deserialize_raw_usage<'de, D>(deserializer: D) -> Result<RawUsageField, D::Error>
where
    D: Deserializer<'de>,
{
    Box::<RawValue>::deserialize(deserializer).map(RawUsageField::Present)
}

#[derive(Deserialize)]
struct WireEnvelope {
    #[serde(default, deserialize_with = "deserialize_raw_usage")]
    usage: RawUsageField,
}

#[derive(Deserialize)]
struct WireUsage {
    #[serde(default, deserialize_with = "deserialize_raw_cost")]
    cost: RawCostField,
    #[serde(default)]
    cost_details: Option<Value>,
}

pub(crate) fn observe_non_stream_body(
    profile: ReportedCostProfile,
    body: &[u8],
    observed_at: i64,
) -> ReportedCostEvidence {
    if profile == ReportedCostProfile::None {
        return absent(profile, observed_at, None);
    }
    let parsed = serde_json::from_slice::<WireEnvelope>(body);
    evidence_from_wire(profile, parsed, observed_at)
}

#[derive(Debug)]
pub(crate) struct ReportedCostStreamReducer {
    profile: ReportedCostProfile,
    pending_terminal: Option<ReportedCostEvidence>,
    finalized: bool,
}

impl ReportedCostStreamReducer {
    pub(crate) fn new(profile: ReportedCostProfile) -> Self {
        Self {
            profile,
            pending_terminal: None,
            finalized: false,
        }
    }

    pub(crate) fn observe_event(&mut self, event: &SseEvent, observed_at: i64) -> bool {
        if self.finalized
            || self.profile == ReportedCostProfile::None
            || event.data.is_empty()
            || event.data == "[DONE]"
        {
            return false;
        }
        let Ok(value) = serde_json::from_str::<Value>(&event.data) else {
            return false;
        };
        if !is_openai_final_usage_snapshot(&value) {
            return false;
        }
        self.pending_terminal = Some(evidence_from_wire(
            self.profile,
            serde_json::from_str::<WireEnvelope>(&event.data),
            observed_at,
        ));
        true
    }

    pub(crate) fn take_observation(
        &mut self,
        observation_required: bool,
        observed_at: i64,
    ) -> Option<ReportedCostEvidence> {
        if self.finalized {
            return None;
        }
        if let Some(evidence) = self.pending_terminal.take() {
            self.finalized = true;
            return Some(evidence);
        }
        if !observation_required {
            return None;
        }
        self.finalized = true;
        Some(absent(self.profile, observed_at, None))
    }
}

fn evidence_from_wire(
    profile: ReportedCostProfile,
    parsed: Result<WireEnvelope, serde_json::Error>,
    observed_at: i64,
) -> ReportedCostEvidence {
    let usage = match parsed {
        Ok(WireEnvelope {
            usage: RawUsageField::Missing,
        }) => return absent(profile, observed_at, None),
        Ok(WireEnvelope {
            usage: RawUsageField::Present(raw),
        }) if raw.get() == "null" => return absent(profile, observed_at, None),
        Ok(WireEnvelope {
            usage: RawUsageField::Present(raw),
        }) if !raw.get().trim_start().starts_with('{') => {
            return invalid(profile, None, None, INVALID_USAGE_SHAPE, observed_at);
        }
        Ok(WireEnvelope {
            usage: RawUsageField::Present(raw),
        }) => match serde_json::from_str::<WireUsage>(raw.get()) {
            Ok(usage) => usage,
            Err(_) => return invalid(profile, None, None, INVALID_USAGE_SHAPE, observed_at),
        },
        Err(_) => return invalid(profile, None, None, INVALID_USAGE_SHAPE, observed_at),
    };
    let details = usage.cost_details.as_ref().map(bounded_details);
    match usage.cost {
        RawCostField::Missing => absent(profile, observed_at, details),
        RawCostField::Present(raw) => {
            let raw_value = raw.get();
            match parse_json_number_picos(raw_value) {
                Ok(amount) => ReportedCostEvidence::try_new(
                    profile,
                    ReportedCostState::Reported,
                    Some(amount),
                    Some(amount.as_decimal_string()),
                    Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
                    details,
                    None,
                    observed_at,
                )
                .expect("reported-cost observer constructs a valid reported shape"),
                Err(error) => invalid(
                    profile,
                    retained_invalid_raw(raw_value, error),
                    details,
                    error.error_code(),
                    observed_at,
                ),
            }
        }
    }
}

fn retained_invalid_raw(raw: &str, error: ReportedCostScalarError) -> Option<String> {
    if error == ReportedCostScalarError::TooLong
        || raw.chars().count() > MAX_REPORTED_COST_RAW_SCALAR_CHARS
    {
        None
    } else {
        Some(raw.to_string())
    }
}

fn absent(
    profile: ReportedCostProfile,
    observed_at: i64,
    details: Option<ReportedCostDetails>,
) -> ReportedCostEvidence {
    let (path, details) = match profile {
        ReportedCostProfile::None => (None, None),
        ReportedCostProfile::OpenrouterUsageCostUsd => (
            Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
            details,
        ),
    };
    ReportedCostEvidence::try_new(
        profile,
        ReportedCostState::Absent,
        None,
        None,
        path,
        details,
        None,
        observed_at,
    )
    .expect("reported-cost observer constructs a valid absent shape")
}

fn invalid(
    profile: ReportedCostProfile,
    raw: Option<String>,
    details: Option<ReportedCostDetails>,
    error_code: &str,
    observed_at: i64,
) -> ReportedCostEvidence {
    ReportedCostEvidence::try_new(
        profile,
        ReportedCostState::Invalid,
        None,
        raw,
        Some(OPENROUTER_REPORTED_COST_JSON_PATH.to_string()),
        details,
        Some(error_code.to_string()),
        observed_at,
    )
    .expect("reported-cost observer constructs a valid invalid shape")
}

fn bounded_details(value: &Value) -> ReportedCostDetails {
    let mut canonical = Vec::new();
    write_canonical_json(value, &mut canonical);
    let original_size_bytes = i64::try_from(canonical.len()).unwrap_or(i64::MAX);
    let sha256 = RatingFingerprint::from_bytes(Sha256::digest(&canonical).into());
    let stored = if canonical.len() <= MAX_REPORTED_COST_DETAILS_BYTES {
        String::from_utf8(canonical).expect("canonical JSON is valid UTF-8")
    } else {
        TRUNCATED_DETAILS_JSON.to_string()
    };
    ReportedCostDetails::try_new(stored, original_size_bytes, sha256)
        .expect("bounded canonical reported-cost details are valid")
}

fn write_canonical_json(value: &Value, output: &mut Vec<u8>) {
    match value {
        Value::Array(items) => {
            output.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                write_canonical_json(item, output);
            }
            output.push(b']');
        }
        Value::Object(object) => {
            output.push(b'{');
            let mut keys = object.keys().collect::<Vec<_>>();
            keys.sort_unstable();
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    output.push(b',');
                }
                output.extend(
                    serde_json::to_vec(key)
                        .expect("JSON object keys serialize without data-dependent failure"),
                );
                output.push(b':');
                write_canonical_json(&object[key], output);
            }
            output.push(b'}');
        }
        scalar => output.extend(
            serde_json::to_vec(scalar)
                .expect("serde_json Value serializes without data-dependent failure"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cost::rating::ReportedCostState;
    use serde_json::json;

    fn openrouter() -> ReportedCostProfile {
        ReportedCostProfile::OpenrouterUsageCostUsd
    }

    fn event(value: Value) -> SseEvent {
        SseEvent {
            data: serde_json::to_string(&value).unwrap(),
            ..Default::default()
        }
    }

    #[test]
    fn none_never_interprets_same_named_fields_and_non_stream_is_side_effect_free() {
        let body = br#"{"usage":{"cost":1.25,"cost_details":{"z":2,"a":1}}}"#;
        let before = body.to_vec();
        let evidence = observe_non_stream_body(ReportedCostProfile::None, body, 10);
        assert_eq!(body, before.as_slice());
        assert_eq!(evidence.profile(), ReportedCostProfile::None);
        assert_eq!(evidence.state(), ReportedCostState::Absent);
        assert!(evidence.raw_scalar().is_none());
        assert!(evidence.details().is_none());
    }

    #[test]
    fn non_stream_observer_covers_reported_absent_invalid_overflow_and_bounded_details() {
        let reported = observe_non_stream_body(
            openrouter(),
            br#"{"usage":{"cost":1.2500,"cost_details":{"z":2,"a":1}}}"#,
            11,
        );
        assert_eq!(reported.state(), ReportedCostState::Reported);
        assert_eq!(reported.raw_scalar(), Some("1.25"));
        assert_eq!(reported.amount().unwrap().amount_picos(), 1_250_000_000_000);
        assert_eq!(reported.details().unwrap().json(), r#"{"a":1,"z":2}"#);
        assert_eq!(
            reported.details().unwrap().sha256(),
            RatingFingerprint::from_bytes(Sha256::digest(br#"{"a":1,"z":2}"#).into())
        );

        let absent = observe_non_stream_body(openrouter(), br#"{"usage":{"total_tokens":2}}"#, 12);
        assert_eq!(absent.state(), ReportedCostState::Absent);

        for (body, error_code) in [
            (r#"{"usage":{"cost":"1.2"}}"#, "INVALID_COST_TYPE"),
            (r#"{"usage":{"cost":-1}}"#, "NEGATIVE_COST"),
            (
                r#"{"usage":{"cost":0.0000000000001}}"#,
                "COST_PRECISION_EXCEEDED",
            ),
            (
                r#"{"usage":{"cost":9223372.036854775808}}"#,
                "COST_OVERFLOW",
            ),
            (r#"{"usage":[]}"#, INVALID_USAGE_SHAPE),
        ] {
            let evidence = observe_non_stream_body(openrouter(), body.as_bytes(), 13);
            assert_eq!(evidence.state(), ReportedCostState::Invalid, "{body}");
            assert_eq!(evidence.error_code(), Some(error_code), "{body}");
        }

        let large = json!({"usage": {
            "cost": 1,
            "cost_details": {"safe": "x".repeat(MAX_REPORTED_COST_DETAILS_BYTES + 1)}
        }});
        let evidence = observe_non_stream_body(
            openrouter(),
            serde_json::to_string(&large).unwrap().as_bytes(),
            14,
        );
        let details = evidence.details().unwrap();
        assert_eq!(details.json(), TRUNCATED_DETAILS_JSON);
        assert!(details.truncated());
        assert!(details.original_size_bytes() > MAX_REPORTED_COST_DETAILS_BYTES as i64);
        assert_eq!(details.sha256().as_hex().len(), 64);
    }

    #[test]
    fn stream_reducer_reads_only_terminal_choice_or_empty_choice_usage() {
        let mut final_choice = ReportedCostStreamReducer::new(openrouter());
        assert!(!final_choice.observe_event(
            &event(json!({
                "choices": [{"delta": {"content": "x"}, "finish_reason": null}],
                "usage": {"cost": 9}
            })),
            20,
        ));
        assert!(final_choice.observe_event(
            &event(json!({
                "choices": [{"delta": {}, "finish_reason": "stop"}],
                "usage": {"cost": 1.5}
            })),
            21,
        ));
        let evidence = final_choice.take_observation(false, 22).unwrap();
        assert_eq!(evidence.raw_scalar(), Some("1.5"));
        assert!(final_choice.take_observation(true, 23).is_none());

        let mut empty_choices = ReportedCostStreamReducer::new(openrouter());
        assert!(
            empty_choices.observe_event(&event(json!({"choices": [], "usage": {"cost": 2}})), 24,)
        );
        assert_eq!(
            empty_choices
                .take_observation(true, 25)
                .unwrap()
                .raw_scalar(),
            Some("2")
        );
    }

    #[test]
    fn stream_done_eof_malformed_and_cancel_without_terminal_are_absent() {
        for event_data in [None, Some("{ malformed"), Some("[DONE]")] {
            let mut reducer = ReportedCostStreamReducer::new(openrouter());
            if let Some(data) = event_data {
                reducer.observe_event(
                    &SseEvent {
                        data: data.to_string(),
                        ..Default::default()
                    },
                    30,
                );
            }
            assert!(reducer.take_observation(false, 31).is_none());
            assert_eq!(
                reducer.take_observation(true, 32).unwrap().state(),
                ReportedCostState::Absent
            );
        }
    }

    #[test]
    fn stream_observer_does_not_change_same_wire_or_cross_wire_events() {
        use crate::schema::enum_def::{DownstreamProtocol, UpstreamProtocol};
        use crate::service::transform::StreamTransformer;

        let terminal = event(json!({
            "id": "chatcmpl-safe",
            "object": "chat.completion.chunk",
            "created": 1,
            "model": "model",
            "choices": [],
            "usage": {
                "prompt_tokens": 1,
                "completion_tokens": 2,
                "total_tokens": 3,
                "cost": 0.25
            }
        }));
        for downstream in [DownstreamProtocol::Openai, DownstreamProtocol::Anthropic] {
            let mut baseline = StreamTransformer::new(UpstreamProtocol::Openai, downstream);
            let expected = baseline
                .transform_event(terminal.clone())
                .expect("baseline terminal should transform")
                .value
                .events;

            let mut observed = StreamTransformer::new(UpstreamProtocol::Openai, downstream);
            assert!(observed.enable_reported_cost_observation(openrouter()));
            let actual = observed
                .transform_event(terminal.clone())
                .expect("observed terminal should transform")
                .value
                .events;
            assert_eq!(actual, expected);
            assert_eq!(
                observed
                    .take_reported_cost_observation(false, 40)
                    .unwrap()
                    .raw_scalar(),
                Some("0.25")
            );
        }
    }
}
