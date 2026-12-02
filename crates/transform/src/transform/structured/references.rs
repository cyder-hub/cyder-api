use std::collections::HashMap;

use reqwest::Url;
use serde_json::Value;

use super::dialect::SchemaDialect;
use super::for_each_subschema;

#[derive(Clone)]
struct Scope<'a> {
    root: &'a Value,
    uri: Option<Url>,
    dialect: SchemaDialect,
}

/// Index only declared Schema positions and locally bundled resources. URIs
/// are identifiers, not permission to acquire anything over the network.
pub(super) struct LocalSchemaReferences<'a> {
    scopes: HashMap<*const Value, Scope<'a>>,
    resources: HashMap<String, &'a Value>,
    anchors: HashMap<(*const Value, String), &'a Value>,
}

impl<'a> LocalSchemaReferences<'a> {
    pub(super) fn build(root: &'a Value, remaining: &mut usize, max_depth: usize) -> Option<Self> {
        let mut index = Self {
            scopes: HashMap::new(),
            resources: HashMap::new(),
            anchors: HashMap::new(),
        };
        let scope = Scope {
            root,
            uri: None,
            dialect: SchemaDialect::Draft2020,
        };
        index
            .register(root, scope, remaining, 0, max_depth)
            .then_some(index)
    }

    fn register(
        &mut self,
        schema: &'a Value,
        mut scope: Scope<'a>,
        remaining: &mut usize,
        depth: usize,
        max_depth: usize,
    ) -> bool {
        if *remaining == 0 || depth >= max_depth {
            return false;
        }
        *remaining -= 1;
        if !schema.is_object() && !schema.is_boolean() {
            return false;
        }
        if let Some(declaration) = schema.get("$schema") {
            if !std::ptr::eq(schema, scope.root) && schema.get("$id").is_none() {
                return false;
            }
            let Some(dialect) = SchemaDialect::declaration(declaration) else {
                return false;
            };
            scope.dialect = dialect;
        }
        if !scope.dialect.portable_node(schema, remaining) {
            return false;
        }
        if let Some(id) = schema.get("$id") {
            let Some(id) = id.as_str().filter(|id| valid_uri_text(id)) else {
                return false;
            };
            // An anonymous root may use the empty identifier without inventing
            // a retrieval URI. Relative resource IDs need an explicit base.
            if !(id.is_empty() && std::ptr::eq(schema, scope.root) && scope.uri.is_none()) {
                let Some(mut uri) = Url::parse(id)
                    .ok()
                    .or_else(|| scope.uri.as_ref()?.join(id).ok())
                else {
                    return false;
                };
                if uri.fragment().is_some_and(|fragment| !fragment.is_empty()) {
                    return false;
                }
                uri.set_fragment(None);
                if self.resources.insert(uri.to_string(), schema).is_some() {
                    return false;
                }
                scope = Scope {
                    root: schema,
                    uri: Some(uri),
                    dialect: scope.dialect,
                };
            }
        }
        if let Some(anchor) = schema.get("$anchor") {
            let Some(anchor) = anchor.as_str().filter(|anchor| valid_anchor(anchor)) else {
                return false;
            };
            if self
                .anchors
                .insert((scope.root as *const Value, anchor.to_owned()), schema)
                .is_some()
            {
                return false;
            }
        }
        self.scopes.insert(schema as *const Value, scope.clone());
        let mut valid = true;
        for_each_subschema(schema, |child| {
            if valid {
                valid = self.register(child, scope.clone(), remaining, depth + 1, max_depth);
            }
        });
        valid
    }

    pub(super) fn resolve_local_reference(
        &self,
        source: &Value,
        reference: &str,
    ) -> Option<&'a Value> {
        if !valid_uri_text(reference) {
            return None;
        }
        let scope = self.scopes.get(&(source as *const Value))?;
        let (root, fragment) = if let Some(fragment) = reference.strip_prefix('#') {
            (scope.root, fragment.to_owned())
        } else {
            let mut uri = Url::parse(reference)
                .ok()
                .or_else(|| scope.uri.as_ref()?.join(reference).ok())?;
            let fragment = uri.fragment().unwrap_or_default().to_owned();
            uri.set_fragment(None);
            (*self.resources.get(uri.as_str())?, fragment)
        };
        let fragment = decode_fragment(&fragment)?;
        let target = if fragment.is_empty() {
            root
        } else if fragment.starts_with('/') {
            if !valid_pointer(&fragment) {
                return None;
            }
            root.pointer(&fragment)?
        } else {
            self.find_anchor(root, &fragment)?
        };
        // A pointer into default/enum/vendor payloads is not a declared Schema
        // location and must not make business JSON into executable assertions.
        self.scopes
            .contains_key(&(target as *const Value))
            .then_some(target)
    }

    fn find_anchor(&self, root: &Value, anchor: &str) -> Option<&'a Value> {
        self.anchors
            .get(&(root as *const Value, anchor.to_owned()))
            .copied()
    }
}

fn valid_anchor(anchor: &str) -> bool {
    let mut bytes = anchor.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn valid_uri_text(uri: &str) -> bool {
    !uri.chars()
        .any(|character| character.is_whitespace() || character.is_control() || character == '\\')
        && valid_percent_encoding(uri.as_bytes())
}

fn valid_percent_encoding(bytes: &[u8]) -> bool {
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if !bytes.get(index + 1).is_some_and(u8::is_ascii_hexdigit)
                || !bytes.get(index + 2).is_some_and(u8::is_ascii_hexdigit)
            {
                return false;
            }
            index += 3;
        } else {
            index += 1;
        }
    }
    true
}

fn decode_fragment(fragment: &str) -> Option<String> {
    let bytes = fragment.as_bytes();
    if !valid_percent_encoding(bytes) {
        return None;
    }
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = (bytes[index + 1] as char).to_digit(16)?;
            let low = (bytes[index + 2] as char).to_digit(16)?;
            decoded.push((high * 16 + low) as u8);
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).ok()
}

fn valid_pointer(pointer: &str) -> bool {
    let mut characters = pointer.chars();
    while let Some(character) = characters.next() {
        if character == '~' && !matches!(characters.next(), Some('0' | '1')) {
            return false;
        }
    }
    true
}
