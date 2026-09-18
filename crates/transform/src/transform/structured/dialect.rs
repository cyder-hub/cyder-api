use std::collections::HashSet;

use serde_json::Value;

#[derive(Clone, Copy)]
pub(super) enum SchemaDialect {
    Draft2020,
    Draft2019,
    Draft7,
    Draft6,
    Draft4,
}

impl SchemaDialect {
    pub(super) fn declaration(value: &Value) -> Option<Self> {
        let uri = value.as_str()?.strip_suffix('#').unwrap_or(value.as_str()?);
        let path = uri
            .strip_prefix("https://json-schema.org/")
            .or_else(|| uri.strip_prefix("http://json-schema.org/"))?;
        match path {
            "draft/2020-12/schema" => Some(Self::Draft2020),
            "draft/2019-09/schema" => Some(Self::Draft2019),
            "draft-07/schema" => Some(Self::Draft7),
            "draft-06/schema" => Some(Self::Draft6),
            "draft-04/schema" => Some(Self::Draft4),
            _ => None, // No acquisition or guessed semantics for custom meta-schemas.
        }
    }

    /// Check known keyword positions, not property names or arbitrary values.
    /// This is the declared Gemini mapping subset, not a generic validator.
    pub(super) fn portable_node(self, schema: &Value, remaining: &mut usize) -> bool {
        let Some(object) = schema.as_object() else {
            return schema.is_boolean();
        };
        if !matches!(self, Self::Draft2020) && object.contains_key("prefixItems") {
            return false;
        }
        if matches!(self, Self::Draft7 | Self::Draft6 | Self::Draft4)
            && (object.contains_key("$defs") || object.contains_key("$anchor"))
        {
            return false;
        }
        if matches!(self, Self::Draft4) && (object.contains_key("id") || object.contains_key("$id"))
        {
            return false; // Legacy IDs have no declared identity-preserving wire mapping.
        }
        for key in ["properties", "$defs"] {
            if object.get(key).is_some_and(|value| !value.is_object()) {
                return false;
            }
        }
        for key in ["anyOf", "prefixItems"] {
            if object.get(key).is_some_and(|value| !value.is_array()) {
                return false;
            }
        }
        for key in ["items", "additionalProperties"] {
            if object
                .get(key)
                .is_some_and(|value| !value.is_object() && !value.is_boolean())
            {
                return false;
            }
        }
        for key in ["minimum", "maximum"] {
            if object.get(key).is_some_and(|value| !value.is_number()) {
                return false;
            }
        }
        for key in ["minItems", "maxItems"] {
            if object
                .get(key)
                .is_some_and(|value| value.as_u64().is_none())
            {
                return false;
            }
        }
        for key in ["title", "description", "format"] {
            if object.get(key).is_some_and(|value| !value.is_string()) {
                return false;
            }
        }
        if let Some(required) = object.get("required") {
            let Some(values) = required.as_array() else {
                return false;
            };
            if values.len() > *remaining {
                return false;
            }
            *remaining -= values.len();
            let mut seen = HashSet::new();
            if values
                .iter()
                .any(|value| value.as_str().is_none_or(|name| !seen.insert(name)))
            {
                return false;
            }
        }
        // `$vocabulary` is ignored in ordinary output Schemas, including its
        // shape. This is not a meta-schema loader. Active custom dialects are
        // refused through `$schema`; arbitrary vocabulary data stays opaque.
        true
    }
}
