use serde_json::Value;

pub(super) fn top_level_json_field_count(value: &Value) -> usize {
    match value {
        Value::Object(map) => map.len(),
        Value::Array(items) => items.len(),
        Value::Null => 0,
        Value::Bool(_) | Value::Number(_) | Value::String(_) => 1,
    }
}

pub(super) fn json_top_level_field_count_from_bytes(body: impl AsRef<[u8]>) -> Option<usize> {
    serde_json::from_slice::<Value>(body.as_ref())
        .ok()
        .map(|value| top_level_json_field_count(&value))
}

#[cfg(test)]
mod tests {
    use super::{json_top_level_field_count_from_bytes, top_level_json_field_count};
    use serde_json::Value;

    #[test]
    fn json_top_level_field_count_helpers_handle_objects_arrays_and_scalars() {
        assert_eq!(
            top_level_json_field_count(&serde_json::json!({"a": 1, "b": 2})),
            2
        );
        assert_eq!(
            top_level_json_field_count(&serde_json::json!(["a", "b"])),
            2
        );
        assert_eq!(top_level_json_field_count(&serde_json::json!("value")), 1);
        assert_eq!(top_level_json_field_count(&Value::Null), 0);
        assert_eq!(
            json_top_level_field_count_from_bytes(br#"{"stream":true,"model":"m"}"#),
            Some(2)
        );
    }
}
