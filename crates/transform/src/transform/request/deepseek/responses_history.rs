use super::*;

pub(super) fn validate(data: &Value) -> Result<(), FinalRequestValidationError> {
    let mut calls = std::collections::BTreeMap::new();
    let mut results = BTreeSet::new();
    for item in data
        .get("input")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let kind = item.get("type").and_then(Value::as_str);
        let custom = match kind {
            Some("function_call" | "function_call_output") => false,
            Some("custom_tool_call" | "custom_tool_call_output") => true,
            Some("message" | "reasoning") => continue,
            None if item.get("role").is_some() => continue,
            _ => {
                return Err(invalid(
                    "/input/*/type",
                    "input type has no declared DeepSeek equivalence",
                ));
            }
        };
        let id = item
            .get("call_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                invalid(
                    "/input/*/call_id",
                    "calls and outputs require a non-empty call_id",
                )
            })?;
        if matches!(kind, Some("function_call" | "custom_tool_call")) {
            let name = item
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .ok_or_else(|| invalid("/input/*/name", "calls require a non-empty name"))?;
            if custom && name != "apply_patch" {
                return Err(invalid(
                    "/input/*/name",
                    "only the native apply_patch custom tool is supported",
                ));
            }
            let value = if custom { "input" } else { "arguments" };
            if !item.get(value).is_some_and(Value::is_string) {
                return Err(invalid(
                    "/input/*/arguments",
                    "function arguments and custom inputs must be strings",
                ));
            }
            if calls.insert(id, custom).is_some() {
                return Err(invalid(
                    "/input/*/call_id",
                    "historical call IDs must be unique",
                ));
            }
        } else {
            if calls.get(id) != Some(&custom) || !results.insert(id) {
                return Err(invalid(
                    "/input/*/call_id",
                    "outputs must uniquely match an earlier call of the same type",
                ));
            }
            if !item
                .get("output")
                .is_some_and(|output| output.is_string() || output.is_array() || output.is_object())
            {
                return Err(invalid(
                    "/input/*/output",
                    "outputs require text, content parts, or an opaque business object",
                ));
            }
        }
    }
    if calls.len() != results.len() {
        return Err(invalid(
            "/input/*/call_id",
            "every historical call requires its later output",
        ));
    }
    Ok(())
}
