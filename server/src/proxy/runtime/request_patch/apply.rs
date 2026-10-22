use super::*;

fn describe_json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn parse_request_patch_value(rule: &RuntimeResolvedRequestPatch) -> Result<Value, ProxyError> {
    let raw = rule.value_json.as_ref().ok_or_else(|| {
        patch_error(format!(
            "{} is missing value_json for SET",
            rule.source_label()
        ))
    })?;
    serde_json::from_str(raw).map_err(|err| {
        patch_error(format!(
            "{} has invalid value_json: {}",
            rule.source_label(),
            err
        ))
    })
}

fn parse_json_pointer_segments(pointer: &str) -> Result<Vec<String>, ProxyError> {
    if pointer.is_empty() || !pointer.starts_with('/') {
        return Err(patch_error(format!(
            "BODY request patch target '{}' is not a valid JSON Pointer",
            pointer
        )));
    }
    pointer
        .split('/')
        .skip(1)
        .map(|segment| {
            let mut decoded = String::with_capacity(segment.len());
            let mut chars = segment.chars();
            while let Some(ch) = chars.next() {
                if ch == '~' {
                    match chars.next() {
                        Some('0') => decoded.push('~'),
                        Some('1') => decoded.push('/'),
                        _ => {
                            return Err(patch_error(format!(
                                "BODY request patch target '{}' contains an invalid JSON Pointer escape",
                                pointer
                            )));
                        }
                    }
                } else {
                    decoded.push(ch);
                }
            }
            Ok(decoded)
        })
        .collect()
}

fn parse_array_index(token: &str, pointer: &str) -> Result<usize, ProxyError> {
    token.parse::<usize>().map_err(|_| {
        patch_error(format!(
            "BODY request patch target '{}' references invalid array index '{}'",
            pointer, token
        ))
    })
}

fn set_body_pointer_value(
    current: &mut Value,
    segments: &[String],
    pointer: &str,
    value: &mut Option<Value>,
) -> Result<(), ProxyError> {
    let segment = &segments[0];
    if segments.len() == 1 {
        let final_value = value
            .take()
            .expect("request patch final value should only be consumed once");
        match current {
            Value::Object(map) => {
                map.insert(segment.clone(), final_value);
                Ok(())
            }
            Value::Array(items) => {
                let index = parse_array_index(segment, pointer)?;
                let len = items.len();
                let slot = items.get_mut(index).ok_or_else(|| {
                    patch_error(format!(
                        "BODY request patch target '{}' is out of bounds for an array of length {}",
                        pointer, len
                    ))
                })?;
                *slot = final_value;
                Ok(())
            }
            Value::Null => {
                *current = Value::Object(Map::new());
                if let Value::Object(map) = current {
                    map.insert(segment.clone(), final_value);
                }
                Ok(())
            }
            other => Err(patch_error(format!(
                "BODY request patch target '{}' cannot write through existing {}",
                pointer,
                describe_json_kind(other)
            ))),
        }
    } else {
        match current {
            Value::Object(map) => {
                let child = map.entry(segment.clone()).or_insert(Value::Null);
                set_body_pointer_value(child, &segments[1..], pointer, value)
            }
            Value::Array(items) => {
                let index = parse_array_index(segment, pointer)?;
                let len = items.len();
                let child = items.get_mut(index).ok_or_else(|| {
                    patch_error(format!(
                        "BODY request patch target '{}' is out of bounds for an array of length {}",
                        pointer, len
                    ))
                })?;
                set_body_pointer_value(child, &segments[1..], pointer, value)
            }
            Value::Null => {
                *current = Value::Object(Map::new());
                if let Value::Object(map) = current {
                    let child = map.entry(segment.clone()).or_insert(Value::Null);
                    return set_body_pointer_value(child, &segments[1..], pointer, value);
                }
                unreachable!("BODY request patch SET should have promoted null to object");
            }
            other => Err(patch_error(format!(
                "BODY request patch target '{}' cannot create children under existing {}",
                pointer,
                describe_json_kind(other)
            ))),
        }
    }
}

fn remove_body_pointer_value(
    current: &mut Value,
    segments: &[String],
    pointer: &str,
) -> Result<(), ProxyError> {
    let segment = &segments[0];
    if segments.len() == 1 {
        match current {
            Value::Object(map) => {
                map.remove(segment);
                Ok(())
            }
            Value::Array(items) => {
                let index = parse_array_index(segment, pointer)?;
                if index >= items.len() {
                    return Ok(());
                }
                Err(patch_error(format!(
                    "BODY request patch target '{}' cannot remove array elements because that rewrites message structure",
                    pointer
                )))
            }
            _ => Ok(()),
        }
    } else {
        match current {
            Value::Object(map) => match map.get_mut(segment) {
                Some(child) => remove_body_pointer_value(child, &segments[1..], pointer),
                None => Ok(()),
            },
            Value::Array(items) => {
                let index = parse_array_index(segment, pointer)?;
                match items.get_mut(index) {
                    Some(child) => remove_body_pointer_value(child, &segments[1..], pointer),
                    None => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }
}

fn scalar_request_patch_value(rule: &RuntimeResolvedRequestPatch) -> Result<String, ProxyError> {
    let value = parse_request_patch_value(rule)?;
    match value {
        Value::String(text) => Ok(text),
        Value::Number(number) => Ok(number.to_string()),
        Value::Bool(boolean) => Ok(boolean.to_string()),
        Value::Null => Ok("null".to_string()),
        other => Err(patch_error(format!(
            "{:?} request patch target '{}' requires a scalar JSON value, got {}",
            rule.placement,
            rule.target,
            describe_json_kind(&other)
        ))),
    }
}

fn apply_query_request_patch(
    url: &mut Url,
    rule: &RuntimeResolvedRequestPatch,
) -> Result<(), ProxyError> {
    let mut existing_pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .filter(|(key, _)| key != &rule.target)
        .collect();
    if rule.operation == RequestPatchOperation::Set {
        existing_pairs.push((rule.target.clone(), scalar_request_patch_value(rule)?));
    }
    let mut query_pairs = url.query_pairs_mut();
    query_pairs.clear();
    for (key, value) in existing_pairs {
        query_pairs.append_pair(&key, &value);
    }
    Ok(())
}

fn apply_header_request_patch(
    headers: &mut HeaderMap,
    rule: &RuntimeResolvedRequestPatch,
) -> Result<(), ProxyError> {
    let header_name = HeaderName::from_bytes(rule.target.as_bytes()).map_err(|err| {
        patch_error(format!(
            "{} has invalid header target '{}': {}",
            rule.source_label(),
            rule.target,
            err
        ))
    })?;
    match rule.operation {
        RequestPatchOperation::Remove => {
            headers.remove(&header_name);
            Ok(())
        }
        RequestPatchOperation::Set => {
            let header_value = ReqwestHeaderValue::from_str(&scalar_request_patch_value(rule)?)
                .map_err(|err| {
                    patch_error(format!(
                        "{} has invalid header value for '{}': {}",
                        rule.source_label(),
                        rule.target,
                        err
                    ))
                })?;
            headers.insert(header_name, header_value);
            Ok(())
        }
    }
}

pub(crate) fn apply_request_patches(
    data: &mut Value,
    url: &mut Url,
    headers: &mut HeaderMap,
    request_patches: &[RuntimeResolvedRequestPatch],
) -> Result<(), ProxyError> {
    apply_request_patches_with_context(
        data,
        url,
        headers,
        request_patches,
        RequestPatchProtectionContext {
            request_contract: ApiRequestContractId::Responses,
            operation: RequestOperation::Conversation,
            multipart: false,
        },
    )
}

pub(crate) fn apply_request_patches_with_context(
    data: &mut Value,
    url: &mut Url,
    headers: &mut HeaderMap,
    request_patches: &[RuntimeResolvedRequestPatch],
    protection: RequestPatchProtectionContext,
) -> Result<(), ProxyError> {
    apply_request_patches_with_observer(data, url, headers, request_patches, protection, None)
}

pub(crate) fn apply_request_patches_with_observer(
    data: &mut Value,
    url: &mut Url,
    headers: &mut HeaderMap,
    request_patches: &[RuntimeResolvedRequestPatch],
    protection: RequestPatchProtectionContext,
    observer: Option<&RequestEvidenceHandle>,
) -> Result<(), ProxyError> {
    let identity_before = project_request_semantic_identity(data);
    for rule in request_patches {
        let result = (|| -> Result<(), ProxyError> {
            if validate_reserved_target_for_context(protection, rule.placement, &rule.target)
                .is_err()
            {
                return Err(patch_error(format!(
                    "{} targets reserved {:?} path '{}'",
                    rule.source_label(),
                    rule.placement,
                    rule.target
                )));
            }
            debug!(
                "Applying request patch {} to {:?} '{}'",
                rule.source_label(),
                rule.placement,
                rule.target
            );
            match rule.placement {
                RequestPatchPlacement::Header => apply_header_request_patch(headers, rule)?,
                RequestPatchPlacement::Query => apply_query_request_patch(url, rule)?,
                RequestPatchPlacement::Body => {
                    let segments = parse_json_pointer_segments(&rule.target)?;
                    match rule.operation {
                        RequestPatchOperation::Set => {
                            let mut value = Some(parse_request_patch_value(rule)?);
                            set_body_pointer_value(data, &segments, &rule.target, &mut value)?;
                        }
                        RequestPatchOperation::Remove => {
                            remove_body_pointer_value(data, &segments, &rule.target)?;
                        }
                    }
                }
            }

            Ok(())
        })();
        if let Err(error) = result {
            if let Some(observer) = observer {
                let (_, version, _) = runtime_patch_source_identity(&rule.source);
                let failed = cyder_domain::request_evidence::v22::FactIdV22::try_new(version)
                    .ok()
                    .zip(rule.source_rule_ordinal)
                    .map(|(version_id, rule_ordinal)| {
                        cyder_domain::request_evidence::v22::PatchRuleReferenceV22 {
                            version_id,
                            rule_ordinal,
                        }
                    });
                observer.record_patch_application_v22(
                    cyder_domain::request_evidence::v22::PatchApplicationResultV22::Failed,
                    failed,
                );
            }
            return Err(error);
        }
    }
    let identity_result = validate_projected_semantic_identity_unchanged(&identity_before, data)
        .map_err(|error| {
            patch_error(format!(
                "Request Patch changed protected semantic identity: {error}"
            ))
        });
    if let Err(error) = identity_result {
        if let Some(observer) = observer {
            observer.record_patch_application_v22(
                cyder_domain::request_evidence::v22::PatchApplicationResultV22::Failed,
                None,
            );
        }
        return Err(error);
    }
    if let Some(observer) = observer {
        observer.record_patch_application_v22(
            if request_patches.is_empty() {
                cyder_domain::request_evidence::v22::PatchApplicationResultV22::NotNeeded
            } else {
                cyder_domain::request_evidence::v22::PatchApplicationResultV22::Applied
            },
            None,
        );
    }
    Ok(())
}
