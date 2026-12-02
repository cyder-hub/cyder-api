use cyder_tools::log::warn;
use serde_json::{Map, Value};

pub const REGISTERED_PASSTHROUGH_KEYS: &[&str] =
    &["logprobs", "top_logprobs", "parallel_tool_calls"];

pub fn is_registered_passthrough_key(key: &str) -> bool {
    REGISTERED_PASSTHROUGH_KEYS.contains(&key)
}

pub fn build_registered_passthrough(
    entries: impl IntoIterator<Item = (String, Value)>,
    _context: &str,
) -> Option<Value> {
    let mut passthrough = Map::new();

    for (key, value) in entries {
        if is_registered_passthrough_key(&key) {
            passthrough.insert(key, value);
        } else {
            warn!("event=transform.passthrough_key_rejected reason_code=unregistered_key");
        }
    }

    if passthrough.is_empty() {
        None
    } else {
        Some(Value::Object(passthrough))
    }
}

pub fn audit_passthrough_keys(passthrough: &Value, _context: &str) {
    let Some(object) = passthrough.as_object() else {
        warn!("event=transform.passthrough_rejected reason_code=non_object");
        return;
    };

    for key in object.keys() {
        if !is_registered_passthrough_key(key) {
            warn!("event=transform.passthrough_key_rejected reason_code=unregistered_key");
        }
    }
}
