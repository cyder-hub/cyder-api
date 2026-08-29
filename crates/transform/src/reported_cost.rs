mod decimal;

use serde::{Deserialize, Deserializer};
use serde_json::{Value, value::RawValue};
use sha2::{Digest, Sha256};

use {
    crate::SseEvent,
    cyder_domain::cost::rating::{
        MAX_REPORTED_COST_DETAILS_BYTES, MAX_REPORTED_COST_RAW_SCALAR_CHARS,
        OPENROUTER_REPORTED_COST_JSON_PATH, RatingFingerprint, ReportedCostDetails,
        ReportedCostEvidence, ReportedCostProfile, ReportedCostState,
    },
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

pub fn observe_non_stream_body(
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
pub struct ReportedCostStreamReducer {
    profile: ReportedCostProfile,
    pending_terminal: Option<ReportedCostEvidence>,
    finalized: bool,
}

impl ReportedCostStreamReducer {
    pub fn new(profile: ReportedCostProfile) -> Self {
        Self {
            profile,
            pending_terminal: None,
            finalized: false,
        }
    }

    pub fn observe_event(&mut self, event: &SseEvent, observed_at: i64) -> bool {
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

    pub fn take_observation(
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

fn is_openai_final_usage_snapshot(value: &Value) -> bool {
    value.get("usage").is_some_and(|usage| !usage.is_null())
        && value
            .get("choices")
            .and_then(Value::as_array)
            .is_some_and(|choices| {
                choices.is_empty()
                    || choices.iter().all(|choice| {
                        choice
                            .get("finish_reason")
                            .is_some_and(|finish_reason| !finish_reason.is_null())
                    })
            })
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
mod tests;
