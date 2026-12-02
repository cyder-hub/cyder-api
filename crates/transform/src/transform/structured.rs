use serde_json::Value;
use sha2::{Digest, Sha256};

use super::unified::UnifiedStructuredOutput;

mod dialect;
mod references;

const SYNTHETIC_SCHEMA_NAME_PREFIX: &str = "cyder_schema_";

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
                        .expect("JSON object key serialization is structurally infallible"),
                );
                output.push(b':');
                write_canonical_json(&object[key], output);
            }
            output.push(b'}');
        }
        scalar => output.extend(
            serde_json::to_vec(scalar)
                .expect("serde_json::Value serialization is structurally infallible"),
        ),
    }
}

pub(crate) fn stable_schema_name(schema: &Value) -> String {
    let mut encoded = Vec::new();
    write_canonical_json(schema, &mut encoded);
    let digest = format!("{:x}", Sha256::digest(encoded));
    format!("{SYNTHETIC_SCHEMA_NAME_PREFIX}{}", &digest[..16])
}

pub(crate) fn is_valid_schema_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

const SUBSCHEMA_MAPS: &[&str] = &[
    "properties",
    "patternProperties",
    "$defs",
    "definitions",
    "dependentSchemas",
    "dependencies",
];
const SUBSCHEMA_ARRAYS: &[&str] = &["allOf", "anyOf", "oneOf", "prefixItems"];
const SUBSCHEMA_VALUES: &[&str] = &[
    "items",
    "additionalItems",
    "additionalProperties",
    "unevaluatedItems",
    "unevaluatedProperties",
    "contains",
    "not",
    "propertyNames",
    "if",
    "then",
    "else",
    "contentSchema",
];

// Follow schema grammar, never arbitrary JSON values. In particular map keys
// are business property/definition names and const/default/enum/examples and
// unknown extension payloads are opaque, even when they share keyword names.
fn for_each_subschema<'a>(schema: &'a Value, mut visit: impl FnMut(&'a Value)) {
    for key in SUBSCHEMA_MAPS {
        if let Some(children) = schema.get(*key).and_then(Value::as_object) {
            for child in children.values() {
                visit(child);
            }
        }
    }
    for key in SUBSCHEMA_ARRAYS {
        if let Some(children) = schema.get(*key).and_then(Value::as_array) {
            for child in children {
                visit(child);
            }
        }
    }
    for key in SUBSCHEMA_VALUES {
        if let Some(child) = schema.get(*key) {
            if let Some(children) = child.as_array() {
                for child in children {
                    visit(child);
                }
            } else {
                visit(child);
            }
        }
    }
}

fn for_each_subschema_mut(schema: &mut Value, mut visit: impl FnMut(&mut Value)) {
    for key in SUBSCHEMA_MAPS {
        if let Some(children) = schema.get_mut(*key).and_then(Value::as_object_mut) {
            for child in children.values_mut() {
                visit(child);
            }
        }
    }
    for key in SUBSCHEMA_ARRAYS {
        if let Some(children) = schema.get_mut(*key).and_then(Value::as_array_mut) {
            for child in children {
                visit(child);
            }
        }
    }
    for key in SUBSCHEMA_VALUES {
        if let Some(child) = schema.get_mut(*key) {
            if let Some(children) = child.as_array_mut() {
                for child in children {
                    visit(child);
                }
            } else {
                visit(child);
            }
        }
    }
}

pub(crate) fn schema_contains_property_ordering(schema: &Value) -> bool {
    let mut found = schema.get("propertyOrdering").is_some();
    for_each_subschema(schema, |child| {
        found |= schema_contains_property_ordering(child)
    });
    found
}

pub(crate) fn without_property_ordering(mut schema: Value) -> Value {
    fn visit(value: &mut Value) {
        if let Some(object) = value.as_object_mut() {
            object.remove("propertyOrdering");
        }
        for_each_subschema_mut(value, visit);
    }

    visit(&mut schema);
    schema
}

/// Declared strict JSON Schema mapping to Gemini, not a mutation/filter. The
/// GenerateContent reference lists a subset and treats oneOf as anyOf. Those
/// semantics cannot preserve arbitrary strict assertions. Business map keys,
/// annotation values and x- extension payloads are never interpreted as controls.
/// References must resolve locally and be acyclic; no remote schema acquisition.
pub(crate) fn gemini_strict_schema_is_portable(schema: &Value) -> bool {
    // Code-owned work limits, not claims about a remote model's schema limit.
    const MAX_MAPPING_NODES: usize = 65_536;
    const MAX_MAPPING_DEPTH: usize = 128;
    fn inspect(
        schema: &Value,
        references: &references::LocalSchemaReferences<'_>,
        stack: &mut Vec<*const Value>,
        remaining: &mut usize,
    ) -> bool {
        if *remaining == 0 || stack.len() >= MAX_MAPPING_DEPTH {
            return false;
        }
        *remaining -= 1;
        if schema.is_boolean() {
            return true;
        }
        let Some(object) = schema.as_object() else {
            return false;
        };
        let identity = schema as *const Value;
        if stack.contains(&identity) {
            return false;
        }
        stack.push(identity);
        // Unknown Schema extension/annotation values stay opaque; only known
        // assertion keywords without an equivalent declared mapping refuse.
        let mut portable = !object.keys().any(|key| {
            matches!(
                key.as_str(),
                "allOf"
                    | "oneOf"
                    | "not"
                    | "if"
                    | "then"
                    | "else"
                    | "const"
                    | "minLength"
                    | "maxLength"
                    | "pattern"
                    | "multipleOf"
                    | "exclusiveMinimum"
                    | "exclusiveMaximum"
                    | "uniqueItems"
                    | "contains"
                    | "minContains"
                    | "maxContains"
                    | "minProperties"
                    | "maxProperties"
                    | "patternProperties"
                    | "propertyNames"
                    | "dependentRequired"
                    | "dependentSchemas"
                    | "dependencies"
                    | "definitions"
                    | "additionalItems"
                    | "unevaluatedItems"
                    | "unevaluatedProperties"
                    | "$dynamicRef"
                    | "$dynamicAnchor"
                    | "$recursiveRef"
                    | "$recursiveAnchor"
            )
        });
        if let Some(reference) = object.get("$ref") {
            // The wire contract disallows non-$ siblings beside a reference.
            portable &= object.keys().all(|key| key.starts_with('$'));
            portable &= reference
                .as_str()
                .and_then(|reference| references.resolve_local_reference(schema, reference))
                .is_some_and(|target| inspect(target, references, stack, remaining));
        }
        if let Some(values) = object.get("enum") {
            portable &= values.as_array().is_some_and(|values| {
                !values.is_empty()
                    && values
                        .iter()
                        .all(|value| value.is_string() || value.is_number())
            });
        }
        if let Some(kind) = object.get("type") {
            let supported = |value: &Value| {
                matches!(
                    value.as_str(),
                    Some("string" | "number" | "integer" | "boolean" | "object" | "array" | "null")
                )
            };
            portable &= kind.as_array().map_or_else(
                || supported(kind),
                |kinds| !kinds.is_empty() && kinds.iter().all(supported),
            );
        }
        for_each_subschema(schema, |child| {
            if portable {
                portable = inspect(child, references, stack, remaining);
            }
        });
        stack.pop();
        portable
    }
    let mut remaining = MAX_MAPPING_NODES;
    let Some(references) =
        references::LocalSchemaReferences::build(schema, &mut remaining, MAX_MAPPING_DEPTH)
    else {
        return false;
    };
    inspect(schema, &references, &mut Vec::new(), &mut remaining)
}

pub(crate) fn openai_response_format(output: UnifiedStructuredOutput) -> Value {
    match output {
        UnifiedStructuredOutput::JsonObject => serde_json::json!({"type":"json_object"}),
        UnifiedStructuredOutput::JsonSchema {
            name,
            description,
            schema,
            strict,
        } => {
            let mut definition = serde_json::Map::from_iter([
                ("name".to_string(), Value::String(name)),
                ("schema".to_string(), schema),
                ("strict".to_string(), Value::Bool(strict)),
            ]);
            if let Some(description) = description {
                definition.insert("description".to_string(), Value::String(description));
            }
            serde_json::json!({
                "type": "json_schema",
                "json_schema": definition,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn strict_schema_known_dialects_preserve_common_assertions_and_opaque_vocabulary_data() {
        for dialect in [
            "https://json-schema.org/draft/2020-12/schema",
            "https://json-schema.org/draft/2019-09/schema",
            "http://json-schema.org/draft-07/schema#",
            "http://json-schema.org/draft-06/schema#",
            "http://json-schema.org/draft-04/schema#",
        ] {
            let schema = json!({"$schema":dialect,"type":"object","properties":{
                "$schema":{"type":"string","default":{"$schema":42,"$vocabulary":{"PRIVATE_SCHEMA_MARKER":true}}},
                "$vocabulary":{"type":"number","minimum":0,"maximum":10}
            },"required":["$schema"],"additionalProperties":false});
            let before = schema.clone();
            assert!(gemini_strict_schema_is_portable(&schema), "{dialect}");
            assert_eq!(schema, before);
        }
        // This is an ordinary output Schema, not a loaded meta-schema. Required
        // vocabulary in this data does not redefine the enclosing dialect.
        for vocabulary in [
            json!({"https://example.com/PRIVATE_SCHEMA_MARKER":true}),
            json!({"PRIVATE_SCHEMA_MARKER":{"required":"business"}}),
            json!(42),
        ] {
            let ordinary = json!({"$schema":"https://json-schema.org/draft/2020-12/schema","$vocabulary":vocabulary,"type":"string"});
            let before = ordinary.clone();
            assert!(gemini_strict_schema_is_portable(&ordinary));
            assert_eq!(ordinary, before);
        }
    }

    #[test]
    fn strict_schema_known_keyword_shapes_are_checked_only_at_schema_positions() {
        let bad_nodes = [
            json!({"properties":[]}),
            json!({"$defs":[]}),
            json!({"anyOf":42}),
            json!({"prefixItems":42}),
            json!({"items":[]}),
            json!({"additionalProperties":42}),
            json!({"minimum":"0"}),
            json!({"maximum":"1"}),
            json!({"minItems":-1}),
            json!({"maxItems":0.5}),
            json!({"title":42}),
            json!({"description":42}),
            json!({"format":42}),
            json!({"required":42}),
            json!({"required":[42]}),
            json!({"required":["answer","answer"]}),
        ];
        for node in bad_nodes {
            let bad_schema = json!({"type":"object","properties":{"answer":node}});
            let before = bad_schema.clone();
            assert!(!gemini_strict_schema_is_portable(&bad_schema), "{node}");
            assert_eq!(bad_schema, before);
            let business_data = json!({"type":"object","properties":{
                "required":{"type":"string","default":node}
            },"examples":[node],"x-business":node});
            let before = business_data.clone();
            assert!(gemini_strict_schema_is_portable(&business_data), "{node}");
            assert_eq!(business_data, before);
        }
        let over_budget =
            json!({"required":(0..65536).map(|index| format!("field{index}")).collect::<Vec<_>>()});
        assert!(!gemini_strict_schema_is_portable(&over_budget));
    }

    #[test]
    fn strict_schema_custom_or_misplaced_dialect_declarations_are_not_silently_ignored() {
        for schema in [
            json!({"$schema":"https://example.com/PRIVATE_SCHEMA_MARKER","type":"string"}),
            json!({"$schema":42,"type":"string"}),
            json!({"type":"object","properties":{"answer":{"$schema":"https://json-schema.org/draft/2020-12/schema","type":"string"}}}),
            json!({"$schema":"http://json-schema.org/draft-07/schema#","prefixItems":[{"type":"string"}]}),
            json!({"$schema":"http://json-schema.org/draft-07/schema#","$defs":{"answer":{"type":"string"}},"$ref":"#/$defs/answer"}),
            json!({"$schema":"http://json-schema.org/draft-04/schema#","id":"https://example.com/root","type":"string"}),
        ] {
            assert!(!gemini_strict_schema_is_portable(&schema), "{schema}");
        }
        let mixed_resources = json!({"$schema":"https://json-schema.org/draft/2020-12/schema","$id":"https://example.com/root","$defs":{"answer":{"$id":"answer","$schema":"http://json-schema.org/draft-07/schema#","type":"string"}},"$ref":"answer"});
        assert!(gemini_strict_schema_is_portable(&mixed_resources));
    }

    #[test]
    fn strict_schema_references_respect_embedded_resource_and_anchor_scopes() {
        let safe = json!({
            "$id":"https://example.com/root", "$defs":{
                "a":{"$id":"a","$defs":{"value":{"$anchor":"shared","type":"string"}},"$ref":"#shared"},
                "b":{"$id":"b","$defs":{"value":{"$anchor":"shared","type":"integer"}},"$ref":"#shared"}
            },"type":"object","properties":{"a":{"$ref":"a"},"b":{"$ref":"https://example.com/b"}}
        });
        let before = safe.clone();
        assert!(gemini_strict_schema_is_portable(&safe));
        assert_eq!(safe, before);
        for schema in [
            json!({"$defs":{"answer":{"type":"string"},"embedded":{"$id":"https://example.com/embedded","$ref":"#/$defs/answer"}},"type":"string"}),
            json!({"$id":"https://example.com/root","$defs":{"a":{"$id":"a","$anchor":"only_a","type":"string"},"b":{"$id":"b","$ref":"#only_a"}}}),
            json!({"$id":"https://example.com/root","$defs":{"a":{"$id":"same","type":"string"},"b":{"$id":"same","type":"integer"}}}),
            json!({"$id":"https://example.com/root","$ref":"https://example.com/not_bundled"}),
        ] {
            assert!(!gemini_strict_schema_is_portable(&schema), "{schema}");
        }
    }

    #[test]
    fn strict_schema_uri_fragments_resolve_only_registered_schema_positions() {
        for (name, reference) in [
            ("a b", "#/$defs/a%20b"),
            ("雪", "#/$defs/%E9%9B%AA"),
            ("a/b~c", "#/$defs/a~1b~0c"),
            ("a%20b", "#/$defs/a%2520b"),
        ] {
            let schema = json!({"$defs":{name:{"type":"string"}},"$ref":reference});
            assert!(gemini_strict_schema_is_portable(&schema), "{reference}");
        }
        for schema in [
            json!({"$defs":{"answer":{"default":{"type":"string"}}},"$ref":"#/$defs/answer/default"}),
            json!({"$defs":{"answer":{"x-vendor":{"type":"string"}}},"$ref":"#/$defs/answer/x-vendor"}),
            json!({"$defs":{"bad~2":{"type":"string"}},"$ref":"#/$defs/bad~2"}),
            json!({"$defs":{"bad%":{"type":"string"}},"$ref":"#/$defs/bad%"}),
            json!({"$defs":{"bad%FF":{"type":"string"}},"$ref":"#/$defs/bad%FF"}),
        ] {
            assert!(!gemini_strict_schema_is_portable(&schema), "{schema}");
        }
    }

    #[test]
    fn gemini_strict_schema_known_assertions_refuse_without_cleaning_business_json() {
        let supported = json!({
            "type":"object", "properties":{
                "pattern":{"type":"string"},"oneOf":{"type":"array","items":{"type":"integer","minimum":0,"maximum":10},"minItems":1,"maxItems":3},
                "propertyOrdering":{"type":"string","default":{"pattern":"business","oneOf":[1,2]}}
            },"required":["pattern"],"additionalProperties":false,
            "vendor_schema_keyword":{"pattern":"opaque"},"examples":[{"oneOf":"business"}]
        });
        assert!(gemini_strict_schema_is_portable(&supported));
        for assertion in [
            json!({"type":"string","pattern":"^PRIVATE_SCHEMA_MARKER$"}),
            json!({"type":"string","minLength":2}),
            json!({"type":"number","multipleOf":2}),
            json!({"oneOf":[{"type":"integer"},{"type":"number"}]}),
            json!({"type":"array","uniqueItems":true,"items":{"type":"string"}}),
            json!({"type":"object","unevaluatedProperties":false}),
        ] {
            let schema = json!({"type":"object","properties":{"answer":assertion}});
            let before = schema.clone();
            assert!(!gemini_strict_schema_is_portable(&schema));
            assert_eq!(schema, before);
        }
    }

    #[test]
    fn gemini_strict_schema_local_refs_are_checked_without_network_or_unbounded_cycles() {
        let safe = json!({"$defs":{"answer":{"type":"string"}},"type":"object","properties":{"answer":{"$ref":"#/$defs/answer"}},"required":["answer"]});
        assert!(gemini_strict_schema_is_portable(&safe));
        assert!(gemini_strict_schema_is_portable(
            &json!({"$defs":{"answer":{"$anchor":"answer","type":"string"}},"type":"object","properties":{"answer":{"$ref":"#answer"}}})
        ));
        for schema in [
            json!({"$ref":"#"}),
            json!({"$defs":{"a":{"$ref":"#/$defs/b"},"b":{"$ref":"#/$defs/a"}},"$ref":"#/$defs/a"}),
            json!({"$ref":"#/missing"}),
            json!({"$ref":"https://example.com/PRIVATE_SCHEMA_MARKER"}),
            json!({"$defs":{"a":{"type":"string"}},"$ref":"#/$defs/a","type":"integer"}),
            json!({"$defs":{"a":{"$anchor":"same","type":"string"},"b":{"$anchor":"same","type":"integer"}},"$ref":"#same"}),
        ] {
            assert!(!gemini_strict_schema_is_portable(&schema));
        }
    }

    #[test]
    fn strict_schema_mapping_work_is_bounded_even_for_flat_reference_chains() {
        let mut definitions = serde_json::Map::new();
        for index in 0..130 {
            let schema = if index == 129 {
                json!({"type":"string"})
            } else {
                json!({"$ref":format!("#/$defs/n{}", index+1)})
            };
            definitions.insert(format!("n{index}"), schema);
        }
        let schema = json!({"$defs":definitions,"$ref":"#/$defs/n0"});
        assert!(!gemini_strict_schema_is_portable(&schema));
    }

    #[test]
    fn synthesized_schema_names_are_stable_and_openai_safe() {
        let schema = json!({"type":"object","properties":{"answer":{"type":"string"}}});

        let first = stable_schema_name(&schema);
        let second = stable_schema_name(&schema);

        assert_eq!(first, second);
        assert!(first.starts_with(SYNTHETIC_SCHEMA_NAME_PREFIX));
        assert!(is_valid_schema_name(&first));
    }

    #[test]
    fn synthesized_schema_names_ignore_json_object_insertion_order() {
        let first: Value = serde_json::from_str(
            r#"{"type":"object","properties":{"a":{"type":"string"},"b":{"type":"integer"}},"required":["a"]}"#,
        )
        .expect("schema");
        let second: Value = serde_json::from_str(
            r#"{"required":["a"],"properties":{"b":{"type":"integer"},"a":{"type":"string"}},"type":"object"}"#,
        )
        .expect("schema");

        assert_eq!(stable_schema_name(&first), stable_schema_name(&second));
    }

    #[test]
    fn property_ordering_is_removed_recursively_without_changing_constraints() {
        let schema = json!({
            "type":"object",
            "propertyOrdering":["answer"],
            "properties":{
                "answer":{
                    "type":"object",
                    "propertyOrdering":["value"],
                    "properties":{"value":{"type":"string","minLength":2}}
                }
            }
        });

        assert!(schema_contains_property_ordering(&schema));
        let normalized = without_property_ordering(schema);
        assert!(!schema_contains_property_ordering(&normalized));
        assert_eq!(
            normalized.pointer("/properties/answer/properties/value/minLength"),
            Some(&json!(2))
        );
    }

    #[test]
    fn property_ordering_business_names_and_values_are_not_schema_control_positions() {
        let schema = json!({
            "type":"object",
            "properties":{
                "propertyOrdering":{"type":"string","default":{"propertyOrdering":"business"}},
                "other":{"const":{"propertyOrdering":["keep"]},"examples":[{"propertyOrdering":"keep"}]}
            },
            "required":["propertyOrdering"],
            "x-vendor":{"propertyOrdering":"opaque"}
        });
        assert!(!schema_contains_property_ordering(&schema));
        assert_eq!(without_property_ordering(schema.clone()), schema);
    }

    #[test]
    fn property_ordering_normalization_walks_only_registered_subschema_positions() {
        let mut schema = json!({
            "type":"object","propertyOrdering":["propertyOrdering"],
            "properties":{"propertyOrdering":{"type":"object","propertyOrdering":["answer"],"properties":{"answer":{"type":"string"}}}},
            "$defs":{"propertyOrdering":{"type":"object","propertyOrdering":[]}},
            "allOf":[{"propertyOrdering":[],"items":{"propertyOrdering":[]}}],
            "additionalProperties":{"propertyOrdering":[]},
            "dependentSchemas":{"propertyOrdering":{"propertyOrdering":[]}},
            "prefixItems":[{"propertyOrdering":[]}],
            "const":{"propertyOrdering":"business"},"x-vendor":{"propertyOrdering":"opaque"}
        });
        assert!(schema_contains_property_ordering(&schema));
        let normalized = without_property_ordering(schema.clone());
        schema.as_object_mut().unwrap().remove("propertyOrdering");
        schema["properties"]["propertyOrdering"]
            .as_object_mut()
            .unwrap()
            .remove("propertyOrdering");
        schema["$defs"]["propertyOrdering"]
            .as_object_mut()
            .unwrap()
            .remove("propertyOrdering");
        schema["allOf"][0]
            .as_object_mut()
            .unwrap()
            .remove("propertyOrdering");
        schema["allOf"][0]["items"]
            .as_object_mut()
            .unwrap()
            .remove("propertyOrdering");
        schema["additionalProperties"]
            .as_object_mut()
            .unwrap()
            .remove("propertyOrdering");
        schema["dependentSchemas"]["propertyOrdering"]
            .as_object_mut()
            .unwrap()
            .remove("propertyOrdering");
        schema["prefixItems"][0]
            .as_object_mut()
            .unwrap()
            .remove("propertyOrdering");
        assert_eq!(normalized, schema);
        assert!(!schema_contains_property_ordering(&normalized));
    }
}
