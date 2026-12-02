//! Compare actual HTTP JSON shapes with the public documents. Domain tests own
//! numeric bounds and semantic invariants; this checks fields, types and enums.
use super::*;
use std::sync::OnceLock;

fn matches_shape(value: &Value, schema: &Value, document: &Value) -> bool {
    if let Some(reference) = schema["$ref"].as_str() {
        return document
            .pointer(reference.strip_prefix('#').unwrap())
            .is_some_and(|schema| matches_shape(value, schema, document));
    }
    for alternatives in ["anyOf", "oneOf"] {
        if let Some(choices) = schema[alternatives].as_array() {
            let count = choices
                .iter()
                .filter(|choice| matches_shape(value, choice, document))
                .count();
            if count == 0 || (alternatives == "oneOf" && count != 1) {
                return false;
            }
        }
    }
    if schema
        .get("const")
        .is_some_and(|expected| value != expected)
        || schema["enum"]
            .as_array()
            .is_some_and(|choices| !choices.contains(value))
    {
        return false;
    }
    let type_matches = |kind: &str| match kind {
        "null" => value.is_null(),
        "string" => value.is_string(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => panic!("unhandled documented JSON type: {kind}"),
    };
    if let Some(kind) = schema["type"].as_str() {
        if !type_matches(kind) {
            return false;
        }
    } else if let Some(kinds) = schema["type"].as_array() {
        if !kinds
            .iter()
            .any(|kind| type_matches(kind.as_str().unwrap()))
        {
            return false;
        }
    }
    if let Some(object) = value.as_object() {
        if schema["required"].as_array().is_some_and(|keys| {
            keys.iter()
                .any(|key| !object.contains_key(key.as_str().unwrap()))
        }) {
            return false;
        }
        for (name, field) in object {
            if let Some(property) = schema["properties"].get(name) {
                if !matches_shape(field, property, document) {
                    return false;
                }
            } else if schema["additionalProperties"] == false {
                return false;
            } else if schema["additionalProperties"].is_object()
                && !matches_shape(field, &schema["additionalProperties"], document)
            {
                return false;
            }
        }
    }
    if let Some(array) = value.as_array() {
        if let Some(items) = schema.get("items") {
            if !array
                .iter()
                .all(|value| matches_shape(value, items, document))
            {
                return false;
            }
        }
    }
    true
}

pub(super) fn verify(path: &str, body: &Value) {
    static MANAGEMENT: OnceLock<Value> = OnceLock::new();
    static PERSONAL: OnceLock<Value> = OnceLock::new();
    let selected = match path {
        "/api/admin/request-evidence/runtime" => Some((true, "RequestEvidenceRuntime")),
        "/api/admin/request-artifacts/runtime" => Some((true, "RequestArtifactRuntime")),
        "/api/admin/request-records" => Some((true, "RequestRecordList")),
        "/api/me/request-records" => Some((false, "RecordPage")),
        "/api/me/request-records/filters" => Some((false, "RecordOptions")),
        _ if path.starts_with("/api/admin/request-records/") => {
            let suffix = path.trim_start_matches("/api/admin/request-records/");
            match suffix.split('/').collect::<Vec<_>>().as_slice() {
                [_] => Some((true, "RequestRecordDetail")),
                [_, "cost-facts"] => Some((true, "CostFact")),
                [_, "diagnostics"] => Some((true, "DiagnosticFacts")),
                [_, "artifacts"] => Some((true, "ArtifactList")),
                _ => None,
            }
        }
        _ if path.starts_with("/api/me/request-records/") => Some((false, "RecordDetail")),
        _ => None,
    };
    let Some((management, name)) = selected else {
        return;
    };
    let document = if management {
        MANAGEMENT.get_or_init(|| {
            serde_yaml::from_str(include_str!(
                "../../../../docs/openapi/manager-request-record.openapi.yaml"
            ))
            .unwrap()
        })
    } else {
        PERSONAL.get_or_init(|| {
            serde_yaml::from_str(include_str!(
                "../../../../docs/openapi/self-account.openapi.yaml"
            ))
            .unwrap()
        })
    };
    let schema = &document["components"]["schemas"][name];
    assert!(schema.is_object(), "missing public schema {name}");
    assert!(
        matches_shape(&body["data"], schema, document),
        "actual {path} response does not match public {name}: {body}"
    );
}
