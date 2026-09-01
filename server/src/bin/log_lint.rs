use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug, Clone, PartialEq, Eq)]
struct LintViolation {
    path: PathBuf,
    line: usize,
    reason: &'static str,
    excerpt: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MacroInvocation {
    line: usize,
    snippet: String,
}

const STRICT_PROXY_EVENT_KEYS: [&str; 11] = [
    "proxy.request_received",
    "auth.request_accepted",
    "auth.request_rejected",
    "proxy.execution_plan_selected",
    "proxy.execution_plan_build_failed",
    "proxy.transform_summary",
    "proxy.transform_failure",
    "proxy.error_response",
    "proxy.http_response_ready",
    "proxy.stream_failure_observed",
    "proxy.request_completed",
];

const STRICT_PROXY_ALLOWED_FIELDS: &[&str] = &[
    "request_id",
    "api_key_id",
    "logical_model_id",
    "provider_id",
    "model_id",
    "upstream_source_id",
    "provider_api_key_id",
    "downstream_protocol",
    "upstream_protocol",
    "query_param_count",
    "credential_position",
    "error_code",
    "stage",
    "response_visibility",
    "operation",
    "resolution_namespace",
    "logical_model_revision",
    "source_profile_type",
    "selection_reason",
    "failure_kind",
    "segment",
    "total_fact_count",
    "internal_retained_count",
    "internal_dropped_count",
    "issue_group_retained_count",
    "issue_omitted_fact_count",
    "omitted_fatal_issue_fact_count",
    "omitted_reject_issue_fact_count",
    "omitted_major_loss_issue_fact_count",
    "omitted_observation_degraded_issue_fact_count",
    "omitted_minor_loss_issue_fact_count",
    "highest_outcome",
    "failure_origin",
    "failure_phase",
    "semantic_unit",
    "reason_code",
    "timeout_phase",
    "error_http_status",
    "upstream_status",
    "upstream_payload_kind",
    "upstream_captured_bytes",
    "upstream_limit_bytes",
    "upstream_truncated",
    "operator_message",
    "downstream_http_status",
    "duration_ms",
    "request_status",
    "requested_response_mode",
    "actual_response_mode",
];

const MANAGER_MUTATION_EVENT_KEYS: &[&str] = &[
    "manager.api_key_created",
    "manager.api_key_updated",
    "manager.api_key_rotated",
    "manager.api_key_deleted",
    "manager.credit_account_adjusted",
    "manager.credit_account_currency_changed",
    "manager.credit_replenishment_plan_replaced",
    "manager.credit_replenishment_plan_disabled",
    "manager.fx_rate_manual_recorded",
    "manager.fx_rate_automatic_source_enabled",
    "manager.fx_rate_automatic_source_disabled",
    "manager.fx_rate_refresh_completed",
    "manager.logical_model_created",
    "manager.logical_model_updated",
    "manager.logical_model_renamed",
    "manager.logical_model_quick_published",
    "manager.logical_model_target_switched",
    "manager.logical_model_lifecycle_deleted",
    "manager.model_lifecycle_deleted",
    "manager.provider_lifecycle_deleted",
    "manager.model_created",
    "manager.model_updated",
    "manager.model_deleted",
    "manager.model_source_config_created",
    "manager.model_source_config_replaced",
    "manager.model_rate_card_bound",
    "manager.model_rate_card_unbound",
    "manager.model_rate_card_quick_created_and_bound",
    "manager.model_rate_card_draft_published_and_bound",
    "manager.promotion_created",
    "manager.promotion_updated",
    "manager.promotion_cancelled",
    "manager.promotion_terminated",
    "manager.provider_created",
    "manager.provider_updated",
    "manager.provider_deleted",
    "manager.provider_bootstrapped",
    "manager.provider_source_created",
    "manager.provider_source_updated",
    "manager.provider_source_deleted",
    "manager.provider_api_key_created",
    "manager.provider_api_key_updated",
    "manager.provider_api_key_deleted",
    "manager.provider_api_key_replaced",
    "manager.provider_api_key_revealed",
    "manager.rate_card_created",
    "manager.rate_card_metadata_updated",
    "manager.rate_card_archived",
    "manager.rate_card_restored",
    "manager.rate_card_draft_replaced",
    "manager.rate_card_draft_created",
    "manager.rate_card_draft_discarded",
    "manager.rate_card_version_published",
    "manager.rate_card_version_cancelled",
    "manager.rate_card_copied",
    "manager.rate_card_deleted",
    "manager.source_request_patch_variant_created",
    "manager.source_request_patch_variant_updated",
    "manager.source_request_patch_variant_deleted",
    "manager.model_source_request_patch_variant_created",
    "manager.model_source_request_patch_variant_updated",
    "manager.model_source_request_patch_variant_deleted",
];

const FORBIDDEN_ARBITRARY_OR_DISPLAY_FIELDS: &[&str] = &[
    "request_path",
    "client_request_id",
    "requested_model",
    "public_model_identity",
    "source_base_url",
    "api_key_name",
    "logical_model_name",
    "model_name",
    "real_model_name",
    "provider_name",
    "provider_key",
    "description",
];

const FORBIDDEN_AMBIGUOUS_IDENTITY_FIELDS: &[&str] = &["source_id", "provider_key_id", "target_id"];
const FORBIDDEN_GENERIC_ERROR_FIELDS: &[&str] = &["error", "message"];
const RETIRED_TERMINAL_EVENTS: &[&str] = &[
    "proxy.response_ready",
    "proxy.request_succeeded_debug",
    "proxy.stream_terminal_error",
];
const RETIRED_EXECUTION_FIELDS: &[&str] = &[
    "attempt_id",
    "attempt_count",
    "attempt_index",
    "attempt_reason",
    "candidate_id",
    "candidate_count",
    "candidate_index",
    "candidate_reason",
    "route_id",
    "model_route_id",
    "retry_count",
    "retry_index",
    "retry_reason",
    "fallback_id",
    "fallback_count",
    "fallback_reason",
    "replay_id",
    "replay_count",
    "request_bundle_id",
    "request_bundle_count",
];
const RETIRED_EXECUTION_EVENT_TERMS: &[&str] = &[
    "request_attempt",
    "routing_candidate",
    "model_route",
    "request_retry",
    "request_fallback",
    "request_replay",
    "request_bundle",
];

const ADMIN_AUDIT_IDENTIFIERS: &[&str] = &[
    "AdminAudit",
    "AdminMutationEffect::Audit",
    "emitted_audit_events",
    "drain_audit_events",
    "run_audit",
    "record_bootstrap_audit",
];

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(1)
        }
    }
}

fn run() -> Result<(), String> {
    println!("Running log regression lint...");
    let root = workspace_root();
    let violations = collect_log_lint_violations(&root)?;

    if violations.is_empty() {
        println!("Log lint passed.");
        return Ok(());
    }

    eprintln!("Log lint failed with {} violation(s):", violations.len());
    for violation in &violations {
        let display_path = violation
            .path
            .strip_prefix(&root)
            .unwrap_or(&violation.path)
            .display();
        eprintln!(
            "  {}:{}: {} :: {}",
            display_path, violation.line, violation.reason, violation.excerpt
        );
    }

    Err("log lint failed".to_string())
}

fn collect_log_lint_violations(root: &Path) -> Result<Vec<LintViolation>, String> {
    let files = collect_log_lint_source_files(root)?;

    let mut violations = Vec::new();
    for path in files {
        let contents = fs::read_to_string(&path)
            .map_err(|err| format!("read source file {}: {err}", path.display()))?;
        violations.extend(scan_builder_usage(root, &path, &contents));
        violations.extend(scan_log_invocations(&path, &contents));
        violations.extend(scan_global_log_semantics(&path, &contents));
        violations.extend(scan_retired_admin_audit_identifiers(root, &path, &contents));
        violations.extend(scan_strict_proxy_contract(root, &path, &contents));
        violations.extend(scan_manager_mutation_contract(root, &path, &contents));
        violations.extend(scan_confirmed_transform_event_boundaries(
            root, &path, &contents,
        ));
    }

    violations.sort_by(|left, right| {
        left.path
            .cmp(&right.path)
            .then(left.line.cmp(&right.line))
            .then(left.reason.cmp(right.reason))
    });

    Ok(violations)
}

fn collect_log_lint_source_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    collect_rust_files(&root.join("server").join("src"), &mut files)?;
    let crates_root = root.join("crates");
    for entry in fs::read_dir(&crates_root)
        .map_err(|err| format!("read directory {}: {err}", crates_root.display()))?
    {
        let entry =
            entry.map_err(|err| format!("iterate directory {}: {err}", crates_root.display()))?;
        let crate_src = entry.path().join("src");
        if crate_src.is_dir() {
            collect_rust_files(&crate_src, &mut files)?;
        }
    }
    files.sort();
    Ok(files)
}

fn collect_rust_files(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), String> {
    for entry in
        fs::read_dir(dir).map_err(|err| format!("read directory {}: {err}", dir.display()))?
    {
        let entry = entry.map_err(|err| format!("iterate directory {}: {err}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_rust_files(&path, files)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            files.push(path);
        }
    }
    Ok(())
}

fn is_business_logging_file(root: &Path, path: &Path) -> bool {
    let controller = root.join("server").join("src").join("controller");
    let proxy = root.join("server").join("src").join("proxy");
    let service = root.join("server").join("src").join("service");
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    (path.starts_with(controller) || path.starts_with(proxy) || path.starts_with(service))
        && file_name != "integration.rs"
        && file_name != "log_regression.rs"
}

fn scan_builder_usage(root: &Path, path: &Path, contents: &str) -> Vec<LintViolation> {
    if !is_business_logging_file(root, path)
        || path == root.join("server").join("src").join("logging.rs")
    {
        return Vec::new();
    }

    let mut violations = Vec::new();
    for (needle, reason) in [
        (
            "event_message(",
            "business code must not call event_message directly",
        ),
        (
            "logger.field(",
            "business code must not use chained .field(...) logging",
        ),
    ] {
        violations.extend(find_substring_violations(path, contents, needle, reason));
    }

    violations
}

fn scan_global_log_semantics(path: &Path, contents: &str) -> Vec<LintViolation> {
    let mut invocations = extract_log_invocations(contents);
    invocations.extend(extract_named_invocations(
        contents,
        &[
            "log_structured_event",
            "log_structured_event_for_context",
            "log_proxy_error_event",
        ],
    ));
    let mut violations = Vec::new();
    for invocation in invocations {
        for field in FORBIDDEN_ARBITRARY_OR_DISPLAY_FIELDS {
            if invocation_has_field(&invocation.snippet, field) {
                violations.push(LintViolation {
                    path: path.to_path_buf(),
                    line: invocation.line,
                    reason: "arbitrary input or mutable display field logging is forbidden",
                    excerpt: compact_excerpt(&invocation.snippet),
                });
            }
        }
        for field in FORBIDDEN_AMBIGUOUS_IDENTITY_FIELDS {
            if invocation_has_field(&invocation.snippet, field) {
                violations.push(LintViolation {
                    path: path.to_path_buf(),
                    line: invocation.line,
                    reason: "ambiguous identity field logging is forbidden",
                    excerpt: compact_excerpt(&invocation.snippet),
                });
            }
        }
        for field in FORBIDDEN_GENERIC_ERROR_FIELDS {
            if invocation_has_field(&invocation.snippet, field) {
                violations.push(LintViolation {
                    path: path.to_path_buf(),
                    line: invocation.line,
                    reason: "generic error or message field logging is forbidden",
                    excerpt: compact_excerpt(&invocation.snippet),
                });
            }
        }
        if RETIRED_TERMINAL_EVENTS
            .iter()
            .any(|event| invocation.snippet.contains(event))
        {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "retired proxy terminal event logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }
        for field in RETIRED_EXECUTION_FIELDS {
            if invocation_has_field(&invocation.snippet, field) {
                violations.push(LintViolation {
                    path: path.to_path_buf(),
                    line: invocation.line,
                    reason: "retired execution identity or routing field logging is forbidden",
                    excerpt: compact_excerpt(&invocation.snippet),
                });
            }
        }
        if RETIRED_EXECUTION_EVENT_TERMS
            .iter()
            .any(|term| invocation.snippet.contains(term))
        {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "retired execution event logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }
    }
    violations
}

fn scan_retired_admin_audit_identifiers(
    root: &Path,
    path: &Path,
    contents: &str,
) -> Vec<LintViolation> {
    if path == root.join("server/src/bin/log_lint.rs") {
        return Vec::new();
    }
    ADMIN_AUDIT_IDENTIFIERS
        .iter()
        .flat_map(|identifier| {
            find_substring_violations(
                path,
                contents,
                identifier,
                "retired Admin Audit naming is forbidden",
            )
        })
        .collect()
}

fn scan_strict_proxy_contract(root: &Path, path: &Path, contents: &str) -> Vec<LintViolation> {
    let mut violations = Vec::new();
    let contract_path = root.join("server/src/logging/contract.rs");
    if path == contract_path {
        let registry = contents
            .find("pub(crate) const STRICT_PROXY_EVENT_SCHEMAS")
            .and_then(|start| {
                contents[start..]
                    .find("pub(crate) fn strict_event_schema")
                    .map(|end| &contents[start..start + end])
            });
        let Some(registry) = registry else {
            return vec![LintViolation {
                path: path.to_path_buf(),
                line: 1,
                reason: "strict Proxy event schema registry is missing",
                excerpt: "STRICT_PROXY_EVENT_SCHEMAS".to_string(),
            }];
        };
        for event in STRICT_PROXY_EVENT_KEYS {
            if !registry.contains(&format!("\"{event}\"")) {
                violations.push(LintViolation {
                    path: path.to_path_buf(),
                    line: 1,
                    reason: "strict Proxy event key is missing from the schema registry",
                    excerpt: event.to_string(),
                });
            }
        }
        for field in FORBIDDEN_ARBITRARY_OR_DISPLAY_FIELDS
            .iter()
            .chain(FORBIDDEN_AMBIGUOUS_IDENTITY_FIELDS)
            .chain(FORBIDDEN_GENERIC_ERROR_FIELDS)
            .chain(RETIRED_EXECUTION_FIELDS)
        {
            if registry.contains(&format!("\"{field}\"")) {
                violations.push(LintViolation {
                    path: path.to_path_buf(),
                    line: 1,
                    reason: "forbidden field appears in strict Proxy schema registry",
                    excerpt: field.to_string(),
                });
            }
        }
    }

    for invocation in extract_named_invocations(
        contents,
        &["log_structured_event", "log_structured_event_for_context"],
    ) {
        let literals = extract_string_literals(&invocation.snippet);
        let Some(event) = literals
            .iter()
            .find(|value| STRICT_PROXY_EVENT_KEYS.contains(&value.as_str()))
        else {
            continue;
        };
        for field in tuple_field_names(&invocation.snippet) {
            if !STRICT_PROXY_ALLOWED_FIELDS.contains(&field.as_str()) {
                violations.push(LintViolation {
                    path: path.to_path_buf(),
                    line: invocation.line,
                    reason: "strict Proxy event call contains an undeclared field",
                    excerpt: format!("event={event} field={field}"),
                });
            }
        }
    }
    violations
}

fn scan_manager_mutation_contract(root: &Path, path: &Path, contents: &str) -> Vec<LintViolation> {
    let admin_root = root.join("server/src/service/admin");
    if !path.starts_with(&admin_root) {
        return Vec::new();
    }
    let mut violations = Vec::new();
    let event_path = admin_root.join("event.rs");
    if path == event_path {
        let registry = extract_braced_item(contents, "fn mutation_event_schema(");
        let Some(registry) = registry else {
            return vec![LintViolation {
                path: path.to_path_buf(),
                line: 1,
                reason: "Manager mutation event schema registry is missing",
                excerpt: "mutation_event_schema".to_string(),
            }];
        };
        for event in MANAGER_MUTATION_EVENT_KEYS {
            if !registry.snippet.contains(&format!("\"{event}\"")) {
                violations.push(LintViolation {
                    path: path.to_path_buf(),
                    line: registry.line,
                    reason: "Manager mutation event key is missing from the schema registry",
                    excerpt: event.to_string(),
                });
            }
        }
    }

    for invocation in extract_named_invocations(
        contents,
        &[
            "AdminMutationEventField::new",
            "AdminMutationEventField::optional",
        ],
    ) {
        let Some(field) = extract_string_literals(&invocation.snippet)
            .into_iter()
            .next()
        else {
            continue;
        };
        if FORBIDDEN_ARBITRARY_OR_DISPLAY_FIELDS.contains(&field.as_str())
            || FORBIDDEN_AMBIGUOUS_IDENTITY_FIELDS.contains(&field.as_str())
            || FORBIDDEN_GENERIC_ERROR_FIELDS.contains(&field.as_str())
            || RETIRED_EXECUTION_FIELDS.contains(&field.as_str())
        {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "forbidden Manager mutation event field",
                excerpt: field,
            });
        }
    }

    for invocation in extract_named_invocations(contents, &["AdminMutationEvent::with_fields"]) {
        let Some(event) = extract_string_literals(&invocation.snippet)
            .into_iter()
            .find(|value| value.starts_with("manager."))
        else {
            continue;
        };
        if !MANAGER_MUTATION_EVENT_KEYS.contains(&event.as_str()) {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "unregistered Manager mutation event key",
                excerpt: event,
            });
        }
    }
    violations
}

fn invocation_has_field(snippet: &str, field: &str) -> bool {
    snippet.match_indices(field).any(|(index, _)| {
        let previous_is_identifier = index > 0
            && matches!(snippet.as_bytes()[index - 1], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_');
        let suffix = &snippet[index + field.len()..];
        !previous_is_identifier && suffix.trim_start().starts_with('=')
    }) || snippet.contains(&format!("(\"{field}\","))
        || snippet.contains(&format!("(\n                \"{field}\","))
}

fn tuple_field_names(snippet: &str) -> Vec<String> {
    extract_string_literals(snippet)
        .into_iter()
        .filter(|literal| snippet.contains(&format!("(\"{literal}\",")))
        .collect()
}

fn scan_log_invocations(path: &Path, contents: &str) -> Vec<LintViolation> {
    let mut violations = Vec::new();
    let normalized_path = path.to_string_lossy().replace('\\', "/");
    let artifact_runtime_source = normalized_path.starts_with("server/src/service/artifact/")
        || normalized_path.contains("/server/src/service/artifact/");
    for invocation in extract_log_invocations(contents) {
        if artifact_runtime_source
            && contains_any(
                &invocation.snippet,
                &["request_id =", "client_request_id =", "record_id ="],
            )
        {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "Artifact operational logs must not contain request-scoped identifiers",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }
        if artifact_runtime_source
            && contains_any(
                &invocation.snippet,
                &[
                    "endpoint =",
                    "endpoint_url =",
                    "bucket =",
                    "region =",
                    "key_prefix =",
                    "physical_key =",
                    "upload_id =",
                    "access_key_id =",
                    "secret_access_key =",
                    "sdk_error =",
                    "SdkError",
                ],
            )
        {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "Artifact S3 locator, credential, or full SDK error logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }
        if contains_any(
            &invocation.snippet,
            &[
                "original request data",
                "request data:",
                "Body:",
                "Data: '",
                "unified request:",
                "Transformation complete. Result",
                "[transform][diagnostic]",
            ],
        ) {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "raw payload logging pattern is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }

        if contains_any(
            &invocation.snippet,
            &[
                "response_body_sha256",
                "response_body_hash",
                "upstream_response_body_sha256",
                "downstream_response_body_sha256",
                "upstream_response_sha256",
                "downstream_response_sha256",
            ],
        ) {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "response Body hash logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }

        if contains_any(
            &invocation.snippet,
            &[
                "response_body =",
                "upstream_response_body =",
                "downstream_response_body =",
            ],
        ) {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "raw response Body logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }

        if contains_any(
            &invocation.snippet,
            &[
                "request_body_sha256",
                "request_body_hash",
                "downstream_body_sha256",
                "upstream_request_body_sha256",
            ],
        ) {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "request Body hash logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }

        if contains_any(
            &invocation.snippet,
            &[
                "content_sha256 =",
                "object_sha256 =",
                "object_key =",
                "artifact_path =",
                "local_root =",
                "staging_path =",
                "final_path =",
            ],
        ) {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "Artifact hash or locator logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }

        let query_param_normalized = invocation.snippet.replace("query_params.len()", "");
        if query_param_normalized.contains("query_params") {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "direct query_params logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }

        if logs_auth_header_value(&invocation.snippet) {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "auth header/value logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }

        if contains_any(
            &invocation.snippet,
            &[
                "request_url",
                "final_url",
                "target_url",
                "token_uri",
                "check_request.url",
                "response.url()",
                "request.url()",
            ],
        ) {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "outbound URL logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }

        if contains_any(
            &invocation.snippet,
            &[
                "headers = headers",
                "headers = &headers",
                "response_headers =",
                "request_headers =",
                "original_headers =",
                "header_map =",
                "{:?}",
            ],
        ) && contains_any(
            &invocation.snippet,
            &[
                "headers",
                "response_headers",
                "request_headers",
                "original_headers",
                "header_map",
            ],
        ) && !logs_auth_header_value(&invocation.snippet)
        {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "outbound header map logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }

        if contains_any(
            &invocation.snippet,
            &["reqwest_error", "reqwest::Error", "http_client_error"],
        ) {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "raw HTTP client error logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }

        if contains_any(
            &invocation.snippet,
            &[
                "access_token",
                "refresh_token",
                "mediator_token",
                "access_jti",
                "current_refresh_jti",
                "refresh.jwt_id",
                "Cookie",
                "COOKIE",
            ],
        ) {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "manager token/cookie logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }

        if contains_any(
            &invocation.snippet,
            &[
                "totp_secret",
                "totp_code",
                "TOTP_CODE",
                "recovery_code",
                "code_verifier",
                "login_challenge",
                "setup_challenge",
                "recovery_challenge",
                "manual_secret",
                "otpauth_uri",
                "MANAGER_TOTP_CODE_HEADER",
                "X-Cyder-TOTP-Code",
            ],
        ) {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: invocation.line,
                reason: "manager TOTP/recovery material logging is forbidden",
                excerpt: compact_excerpt(&invocation.snippet),
            });
        }
    }

    violations
}

const CONFIRMED_TRANSFORM_EVENT_FORBIDDEN_TERMS: [&str; 22] = [
    "safe_summary",
    "sha256",
    "body",
    "header",
    "sse",
    "payload",
    "bytes",
    "hash",
    "digest",
    "fingerprint",
    "checksum",
    "top_level",
    "event_count",
    "length",
    "size",
    "shape",
    "field_count",
    "content",
    "octet",
    "blob",
    "frame",
    "chunk",
];

fn scan_confirmed_transform_event_boundaries(
    root: &Path,
    path: &Path,
    contents: &str,
) -> Vec<LintViolation> {
    let logging_path = root
        .join("server")
        .join("src")
        .join("proxy")
        .join("logging.rs");
    let non_stream_path = root
        .join("server")
        .join("src")
        .join("proxy")
        .join("runtime")
        .join("transport")
        .join("non_stream.rs");
    let mut violations = Vec::new();

    if path == logging_path {
        for anchor in [
            "fn transform_summary_log_fields(",
            "fn transform_summary_event_fields(",
            "fn transform_failure_event_fields(",
            "fn log_transform_summary(",
            "fn log_transform_failure(",
        ] {
            let Some(boundary) = extract_braced_item(contents, anchor) else {
                violations.push(LintViolation {
                    path: path.to_path_buf(),
                    line: 1,
                    reason: "confirmed Transform structured event boundary is missing",
                    excerpt: anchor.to_string(),
                });
                continue;
            };
            violations.extend(scan_confirmed_transform_boundary(path, &boundary));
        }
    }

    if path == non_stream_path {
        let matching_invocations = extract_log_invocations(contents)
            .into_iter()
            .filter(|invocation| {
                invocation
                    .snippet
                    .contains("proxy.gemini_count_tokens_observation_degraded")
            })
            .collect::<Vec<_>>();
        if matching_invocations.len() != 1 {
            violations.push(LintViolation {
                path: path.to_path_buf(),
                line: 1,
                reason: "Gemini count-tokens degraded event boundary must exist exactly once",
                excerpt: format!("found {} invocation(s)", matching_invocations.len()),
            });
        }
        for invocation in matching_invocations {
            violations.extend(scan_confirmed_transform_boundary(path, &invocation));
        }
    }

    violations
}

fn scan_confirmed_transform_boundary(
    path: &Path,
    boundary: &MacroInvocation,
) -> Vec<LintViolation> {
    let normalized = boundary.snippet.to_ascii_lowercase();
    CONFIRMED_TRANSFORM_EVENT_FORBIDDEN_TERMS
        .iter()
        .filter(|term| normalized.contains(**term))
        .map(|_| LintViolation {
            path: path.to_path_buf(),
            line: boundary.line,
            reason: "Payload-derived field is forbidden in confirmed Transform structured events",
            excerpt: compact_excerpt(&boundary.snippet),
        })
        .collect()
}

fn extract_braced_item(contents: &str, anchor: &str) -> Option<MacroInvocation> {
    let start = contents.find(anchor)?;
    let open = start + contents[start..].find('{')?;
    let end = find_delimited_end(contents, open, b'{', b'}')?;
    Some(MacroInvocation {
        line: line_number(contents, start),
        snippet: contents[start..end].to_string(),
    })
}

fn find_substring_violations(
    path: &Path,
    contents: &str,
    needle: &str,
    reason: &'static str,
) -> Vec<LintViolation> {
    let mut violations = Vec::new();
    let mut offset = 0usize;
    while let Some(found) = contents[offset..].find(needle) {
        let index = offset + found;
        violations.push(LintViolation {
            path: path.to_path_buf(),
            line: line_number(contents, index),
            reason,
            excerpt: line_excerpt(contents, index),
        });
        offset = index + needle.len();
    }
    violations
}

fn logs_auth_header_value(snippet: &str) -> bool {
    let has_auth_literal = contains_any(
        snippet,
        &[
            "Authorization",
            "AUTHORIZATION",
            "\"x-api-key\"",
            "\"x-goog-api-key\"",
        ],
    );
    let has_value_signal = contains_any(
        snippet,
        &[
            "headers",
            "header_value",
            ".get(",
            "request_headers",
            "original_headers",
            "value =",
        ],
    );
    has_auth_literal && has_value_signal
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| haystack.contains(needle))
}

fn extract_log_invocations(contents: &str) -> Vec<MacroInvocation> {
    const LOG_MACROS: [&str; 8] = [
        "debug!",
        "info!",
        "warn!",
        "error!",
        "debug_event!",
        "info_event!",
        "warn_event!",
        "error_event!",
    ];

    let bytes = contents.as_bytes();
    let mut invocations = Vec::new();
    let mut index = 0usize;

    while index < bytes.len() {
        let matched = LOG_MACROS
            .iter()
            .find(|candidate| starts_with_macro(contents, index, candidate));
        let Some(macro_name) = matched else {
            index += 1;
            continue;
        };

        let mut cursor = index + macro_name.len();
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }

        if cursor >= bytes.len() || bytes[cursor] != b'(' {
            index += 1;
            continue;
        }

        if let Some(end) = find_invocation_end(contents, cursor) {
            invocations.push(MacroInvocation {
                line: line_number(contents, index),
                snippet: contents[index..end].to_string(),
            });
            index = end;
        } else {
            index += 1;
        }
    }

    invocations
}

fn extract_named_invocations(contents: &str, names: &[&str]) -> Vec<MacroInvocation> {
    let bytes = contents.as_bytes();
    let mut invocations = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        let Some(name) = names.iter().find(|name| {
            contents.as_bytes()[index..].starts_with(name.as_bytes())
                && (index == 0
                    || (!contents.as_bytes()[index - 1].is_ascii_alphanumeric()
                        && contents.as_bytes()[index - 1] != b'_'))
        }) else {
            index += 1;
            continue;
        };
        if contents[..index].ends_with("fn ") {
            index += name.len();
            continue;
        }
        let mut cursor = index + name.len();
        while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'(' {
            index += 1;
            continue;
        }
        if let Some(end) = find_invocation_end(contents, cursor) {
            invocations.push(MacroInvocation {
                line: line_number(contents, index),
                snippet: contents[index..end].to_string(),
            });
            index = end;
        } else {
            index += 1;
        }
    }
    invocations
}

fn extract_string_literals(snippet: &str) -> Vec<String> {
    let bytes = snippet.as_bytes();
    let mut literals = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] != b'"' {
            index += 1;
            continue;
        }
        let start = index + 1;
        index = start;
        let mut escaped = false;
        while index < bytes.len() {
            if escaped {
                escaped = false;
            } else if bytes[index] == b'\\' {
                escaped = true;
            } else if bytes[index] == b'"' {
                literals.push(snippet[start..index].to_string());
                index += 1;
                break;
            }
            index += 1;
        }
    }
    literals
}

fn starts_with_macro(contents: &str, index: usize, macro_name: &str) -> bool {
    contents.as_bytes()[index..].starts_with(macro_name.as_bytes())
        && (index == 0
            || (!contents.as_bytes()[index - 1].is_ascii_alphanumeric()
                && contents.as_bytes()[index - 1] != b'_'))
}

fn find_invocation_end(contents: &str, open_paren_index: usize) -> Option<usize> {
    find_delimited_end(contents, open_paren_index, b'(', b')')
}

fn find_delimited_end(
    contents: &str,
    open_index: usize,
    open_delimiter: u8,
    close_delimiter: u8,
) -> Option<usize> {
    let bytes = contents.as_bytes();
    let mut depth = 0usize;
    let mut index = open_index;
    let mut in_string = false;
    let mut string_delimiter = b'"';
    let mut escaped = false;
    let mut line_comment = false;
    let mut block_comment_depth = 0usize;

    while index < bytes.len() {
        let current = bytes[index];

        if line_comment {
            if current == b'\n' {
                line_comment = false;
            }
            index += 1;
            continue;
        }

        if block_comment_depth > 0 {
            if current == b'/' && bytes.get(index + 1) == Some(&b'*') {
                block_comment_depth += 1;
                index += 2;
                continue;
            }
            if current == b'*' && bytes.get(index + 1) == Some(&b'/') {
                block_comment_depth -= 1;
                index += 2;
                continue;
            }
            index += 1;
            continue;
        }

        if in_string {
            if escaped {
                escaped = false;
            } else if current == b'\\' {
                escaped = true;
            } else if current == string_delimiter {
                in_string = false;
            }
            index += 1;
            continue;
        }

        if current == b'/' && bytes.get(index + 1) == Some(&b'/') {
            line_comment = true;
            index += 2;
            continue;
        }
        if current == b'/' && bytes.get(index + 1) == Some(&b'*') {
            block_comment_depth += 1;
            index += 2;
            continue;
        }

        if current == b'"' || current == b'\'' {
            in_string = true;
            string_delimiter = current;
            index += 1;
            continue;
        }

        if current == open_delimiter {
            depth += 1;
        } else if current == close_delimiter {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(index + 1);
            }
        }

        index += 1;
    }

    None
}

fn line_number(contents: &str, index: usize) -> usize {
    contents[..index]
        .bytes()
        .filter(|byte| *byte == b'\n')
        .count()
        + 1
}

fn line_excerpt(contents: &str, index: usize) -> String {
    let line = contents[index..].lines().next().unwrap_or_default();
    compact_excerpt(line)
}

fn compact_excerpt(value: &str) -> String {
    let compact = value.split_whitespace().collect::<Vec<_>>().join(" ");
    const MAX_LEN: usize = 160;
    if compact.len() <= MAX_LEN {
        compact
    } else {
        format!("{}...", &compact[..MAX_LEN])
    }
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("server crate should have a workspace root parent")
        .to_path_buf()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        collect_log_lint_source_files, collect_log_lint_violations, compact_excerpt,
        extract_log_invocations, logs_auth_header_value, scan_builder_usage,
        scan_confirmed_transform_event_boundaries, scan_global_log_semantics, scan_log_invocations,
        scan_manager_mutation_contract, scan_retired_admin_audit_identifiers,
        scan_strict_proxy_contract, workspace_root,
    };

    #[test]
    fn extract_log_invocations_handles_multiline_event_macros() {
        let invocations = extract_log_invocations(
            r#"
            fn sample() {
                crate::warn_event!(
                    "proxy.request_failed",
                    log_id = 42,
                );
            }
            "#,
        );

        assert_eq!(invocations.len(), 1);
        assert!(invocations[0].snippet.contains("proxy.request_failed"));
    }

    #[test]
    fn auth_header_detection_requires_value_signals() {
        assert!(logs_auth_header_value(&format!(
            "{}{}",
            "debug", r#"!("bad auth {:?}", headers.get("x-api-key"));"#
        )));
        assert!(!logs_auth_header_value(
            r#"crate::debug_event!("auth.request_rejected", source = "x-goog-api-key");"#
        ));
    }

    #[test]
    fn compact_excerpt_collapses_whitespace() {
        assert_eq!(
            compact_excerpt("  alpha\n beta\tgamma "),
            "alpha beta gamma"
        );
    }

    #[test]
    fn scan_builder_usage_flags_business_event_builder_calls() {
        let root = PathBuf::from("/repo");
        let path = root
            .join("server")
            .join("src")
            .join("service")
            .join("sample.rs");
        let violations = scan_builder_usage(
            &root,
            &path,
            r#"
            fn sample() {
                event_message("proxy.request_failed");
                logger.field("provider", "openai");
            }
            "#,
        );

        assert_eq!(violations.len(), 2);
        assert_eq!(
            violations[0].reason,
            "business code must not call event_message directly"
        );
        assert_eq!(
            violations[1].reason,
            "business code must not use chained .field(...) logging"
        );

        let debug_only = scan_builder_usage(
            &root,
            &path,
            r#"
            impl fmt::Debug for SafeValue {
                fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                    formatter.debug_struct("SafeValue").field("kind", &self.kind).finish()
                }
            }
            "#,
        );
        assert!(debug_only.is_empty());
    }

    #[test]
    fn scan_log_invocations_flags_raw_payload_query_params_and_auth_values() {
        let path = PathBuf::from("sample.rs");
        let contents = format!(
            "{}\n{}\n{}",
            concat!("debug", r#"!("request data: {:?}", body);"#),
            concat!("info", r#"!("query params: {:?}", query_params);"#),
            concat!("warn", r#"!("bad auth {:?}", headers.get("x-api-key"));"#)
        );

        let violations = scan_log_invocations(&path, &contents);

        assert_eq!(violations.len(), 3);
        assert!(
            violations
                .iter()
                .any(|violation| violation.reason == "raw payload logging pattern is forbidden")
        );
        assert!(
            violations
                .iter()
                .any(|violation| violation.reason == "direct query_params logging is forbidden")
        );
        assert!(
            violations
                .iter()
                .any(|violation| violation.reason == "auth header/value logging is forbidden")
        );
    }

    #[test]
    fn scan_log_invocations_rejects_request_and_response_body_hashes_and_artifact_locators() {
        let path = PathBuf::from("sample.rs");
        let contents = format!(
            "{}\n{}\n{}\n{}\n{}",
            concat!("debug", r#"!("parsed", request_body_sha256 = digest);"#),
            concat!("debug", r#"!("decoded", response_body_sha256 = digest);"#),
            concat!("debug", r#"!("decoded", response_body = body);"#),
            concat!("info", r#"!("stored", object_key = key);"#),
            concat!("warn", r#"!("failed", local_root = root);"#),
        );

        let violations = scan_log_invocations(&path, &contents);
        assert_eq!(violations.len(), 5);
        assert_eq!(
            violations[0].reason,
            "request Body hash logging is forbidden"
        );
        assert_eq!(
            violations[1].reason,
            "response Body hash logging is forbidden"
        );
        assert_eq!(
            violations[2].reason,
            "raw response Body logging is forbidden"
        );
        assert!(violations[3..].iter().all(|violation| {
            violation.reason == "Artifact hash or locator logging is forbidden"
        }));
    }

    #[test]
    fn scan_log_invocations_rejects_request_scoped_identifiers_only_for_artifact_runtime_logs() {
        let contents = concat!(
            "warn",
            r#"!("artifact degraded", request_id = %request_id, reason = reason.as_str());"#
        );
        let artifact_path = PathBuf::from("server/src/service/artifact/writer/mod.rs");
        let artifact_violations = scan_log_invocations(&artifact_path, contents);
        assert!(artifact_violations.iter().any(|violation| {
            violation.reason
                == "Artifact operational logs must not contain request-scoped identifiers"
        }));

        let proxy_path = PathBuf::from("server/src/proxy/runtime/log_writer/mod.rs");
        assert!(scan_log_invocations(&proxy_path, contents).is_empty());
    }

    #[test]
    fn scan_log_invocations_rejects_s3_locators_credentials_and_full_sdk_errors() {
        let path = PathBuf::from("server/src/service/artifact/s3/client/mod.rs");
        for contents in [
            concat!("warn", r#"!("failed", endpoint = endpoint);"#),
            concat!("warn", r#"!("failed", endpoint_url = endpoint);"#),
            concat!("warn", r#"!("failed", bucket = bucket);"#),
            concat!("warn", r#"!("failed", region = region);"#),
            concat!("warn", r#"!("failed", key_prefix = prefix);"#),
            concat!("warn", r#"!("failed", physical_key = key);"#),
            concat!("warn", r#"!("failed", upload_id = upload_id);"#),
            concat!("warn", r#"!("failed", access_key_id = access);"#),
            concat!("warn", r#"!("failed", secret_access_key = secret);"#),
            concat!("warn", r#"!("failed", sdk_error = ?error);"#),
            concat!("warn", r#"!("failed {:?}", SdkError);"#),
        ] {
            let violations = scan_log_invocations(&path, contents);
            assert!(violations.iter().any(|violation| {
                violation.reason
                    == "Artifact S3 locator, credential, or full SDK error logging is forbidden"
            }));
        }

        let safe = concat!(
            "warn",
            r#"!("failed", backend = "S3", operation = operation, class = class, http_status = status, service_code = code, attempt = attempt, retryable = retryable);"#
        );
        assert!(scan_log_invocations(&path, safe).is_empty());
    }

    #[test]
    fn scan_log_invocations_rejects_outbound_url_header_map_and_reqwest_error() {
        let path = PathBuf::from("sample.rs");
        let contents = format!(
            "{}\n{}\n{}",
            concat!("debug", r#"!("target {}", final_url);"#),
            concat!("info", r#"!("headers {:?}", response_headers);"#),
            concat!("warn", r#"!("request failed {}", reqwest_error);"#),
        );

        let violations = scan_log_invocations(&path, &contents);
        for reason in [
            "outbound URL logging is forbidden",
            "outbound header map logging is forbidden",
            "raw HTTP client error logging is forbidden",
        ] {
            assert!(
                violations
                    .iter()
                    .any(|violation| violation.reason == reason),
                "expected {reason}: {violations:#?}"
            );
        }
    }

    #[test]
    fn scan_log_invocations_does_not_treat_transient_url_assignment_or_header_count_as_logging() {
        let path = PathBuf::from("sample.rs");
        let contents = format!(
            "{}\n{}",
            "context.request_url = Some(final_url.to_string());",
            concat!(
                "debug_event",
                r#"!("headers", response_header_count = response_headers.len());"#
            ),
        );

        let violations = scan_log_invocations(&path, &contents);
        assert!(
            violations.is_empty(),
            "transient assignment and count-only diagnostic are allowed: {violations:#?}"
        );
    }

    #[test]
    fn scan_log_invocations_rejects_manager_token_cookie_and_jti_values() {
        let path = PathBuf::from("sample.rs");
        for contents in [
            concat!("debug", r#"!("access {:?}", access_token);"#),
            concat!("warn", r#"!("refresh jti {}", refresh.jwt_id);"#),
            concat!("info", r#"!("cookie {:?}", headers.get(COOKIE));"#),
        ] {
            let violations = scan_log_invocations(&path, contents);
            assert!(
                violations.iter().any(
                    |violation| violation.reason == "manager token/cookie logging is forbidden"
                ),
                "expected manager credential logging violation for {contents}"
            );
        }
    }

    #[test]
    fn scan_log_invocations_rejects_manager_totp_recovery_and_challenge_material() {
        let path = PathBuf::from("sample.rs");
        for contents in [
            concat!("debug", r#"!("totp {}", totp_code);"#),
            concat!("warn", r#"!("recovery {}", recovery_code);"#),
            concat!("info", r#"!("challenge {}", login_challenge);"#),
            concat!("debug", r#"!("uri {}", otpauth_uri);"#),
            concat!(
                "warn",
                r#"!("header {:?}", headers.get(MANAGER_TOTP_CODE_HEADER));"#
            ),
        ] {
            let violations = scan_log_invocations(&path, contents);
            assert!(
                violations.iter().any(|violation| {
                    violation.reason == "manager TOTP/recovery material logging is forbidden"
                }),
                "expected manager TOTP logging violation for {contents}"
            );
        }
    }

    #[test]
    fn scan_log_invocations_allows_query_params_len() {
        let path = PathBuf::from("sample.rs");
        let contents = concat!("info", r#"!("query param count: {}", query_params.len());"#);

        let violations = scan_log_invocations(&path, contents);

        assert!(
            violations.is_empty(),
            "unexpected violations: {violations:#?}"
        );
    }

    #[test]
    fn global_semantic_scan_rejects_each_new_field_and_event_category() {
        let path = PathBuf::from("sample.rs");
        let contents = concat!(
            "crate::info_",
            r#"event!("sample.display", request_path = path);
               crate::info_"#,
            r#"event!("sample.identity", source_id = 7);
               crate::warn_"#,
            r#"event!("sample.failure", error = failure);
               crate::info_"#,
            r#"event!("proxy.response_ready", request_id = request_id);
               crate::info_"#,
            r#"event!("sample.execution", attempt_id = 3);
               crate::info_"#,
            r#"event!("proxy.request_retry", request_id = request_id);"#,
        );

        let violations = scan_global_log_semantics(&path, contents);
        for reason in [
            "arbitrary input or mutable display field logging is forbidden",
            "ambiguous identity field logging is forbidden",
            "generic error or message field logging is forbidden",
            "retired proxy terminal event logging is forbidden",
            "retired execution identity or routing field logging is forbidden",
            "retired execution event logging is forbidden",
        ] {
            assert!(
                violations
                    .iter()
                    .any(|violation| violation.reason == reason),
                "expected {reason}: {violations:#?}"
            );
        }
    }

    #[test]
    fn global_semantic_scan_allows_canonical_identity_and_typed_failure_fields() {
        let path = PathBuf::from("sample.rs");
        let contents = r#"
            crate::info_event!(
                "proxy.safe_auxiliary_event",
                request_id = request_id,
                upstream_source_id = upstream_source_id,
                provider_api_key_id = provider_api_key_id,
                reason_code = reason_code,
                operator_message = operator_message,
                backend_degradation_reason = backend_degradation_reason,
            );
        "#;

        assert!(scan_global_log_semantics(&path, contents).is_empty());
    }

    #[test]
    fn retired_admin_audit_scan_rejects_legacy_names_and_allows_mutation_event_names() {
        let root = PathBuf::from("/repo");
        let path = root.join("server/src/service/admin/sample.rs");
        let violations = scan_retired_admin_audit_identifiers(
            &root,
            &path,
            "fn run_audit() -> AdminAuditRecord { todo!() }",
        );
        assert_eq!(violations.len(), 2);
        assert!(
            violations
                .iter()
                .all(|violation| violation.reason == "retired Admin Audit naming is forbidden")
        );
        assert!(
            scan_retired_admin_audit_identifiers(
                &root,
                &path,
                "fn emit_mutation_event() -> AdminMutationEvent { todo!() }",
            )
            .is_empty()
        );
    }

    #[test]
    fn strict_proxy_contract_scan_rejects_missing_keys_forbidden_registry_fields_and_unknown_calls()
    {
        let root = PathBuf::from("/repo");
        let contract_path = root.join("server/src/logging/contract.rs");
        let contract = r#"
            pub(crate) const STRICT_PROXY_EVENT_SCHEMAS: [StrictEventSchema; 1] = [
                StrictEventSchema {
                    event: "proxy.request_received",
                    required_fields: &["request_id", "request_path"],
                    optional_fields: &[],
                },
            ];
            pub(crate) fn strict_event_schema(event: &str) {}
        "#;
        let registry_violations = scan_strict_proxy_contract(&root, &contract_path, contract);
        assert!(registry_violations.iter().any(|violation| {
            violation.reason == "strict Proxy event key is missing from the schema registry"
        }));
        assert!(registry_violations.iter().any(|violation| {
            violation.reason == "forbidden field appears in strict Proxy schema registry"
        }));

        let call_path = root.join("server/src/proxy/sample.rs");
        let call = concat!(
            "log_structured_",
            r#"event(
                "proxy.request_received",
                level,
                &[("request_id", Some(request_id)), ("display_label", Some(label))],
            );"#,
        );
        let call_violations = scan_strict_proxy_contract(&root, &call_path, call);
        assert_eq!(call_violations.len(), 1);
        assert_eq!(
            call_violations[0].reason,
            "strict Proxy event call contains an undeclared field"
        );

        let safe_call = concat!(
            "log_structured_",
            r#"event(
                "proxy.request_received",
                level,
                &[("request_id", Some(request_id)), ("query_param_count", Some(count))],
            );"#,
        );
        assert!(scan_strict_proxy_contract(&root, &call_path, safe_call).is_empty());
    }

    #[test]
    fn manager_mutation_contract_scan_rejects_forbidden_fields_and_unknown_keys() {
        let root = PathBuf::from("/repo");
        let path = root.join("server/src/service/admin/provider.rs");
        let contents = r#"
            AdminMutationEventField::new("provider_name", provider.name);
            AdminMutationEvent::with_fields("manager.provider_retried", fields);
        "#;

        let violations = scan_manager_mutation_contract(&root, &path, contents);
        assert_eq!(violations.len(), 2);
        assert!(
            violations
                .iter()
                .any(|violation| { violation.reason == "forbidden Manager mutation event field" })
        );
        assert!(
            violations
                .iter()
                .any(|violation| { violation.reason == "unregistered Manager mutation event key" })
        );

        let safe = r#"
            AdminMutationEventField::new("provider_id", provider.id);
            AdminMutationEvent::with_fields("manager.provider_updated", fields);
        "#;
        assert!(scan_manager_mutation_contract(&root, &path, safe).is_empty());
    }

    #[test]
    fn source_collection_covers_server_and_every_shared_crate() {
        let root = workspace_root();
        let files = collect_log_lint_source_files(&root).expect("source collection should succeed");
        assert!(
            files
                .iter()
                .any(|path| path.starts_with(root.join("server/src")))
        );

        for entry in std::fs::read_dir(root.join("crates")).expect("crates directory should exist")
        {
            let crate_src = entry
                .expect("crate entry should be readable")
                .path()
                .join("src");
            if crate_src.is_dir() {
                assert!(
                    files.iter().any(|path| path.starts_with(&crate_src)),
                    "shared crate source root was not scanned: {}",
                    crate_src.display()
                );
            }
        }
    }

    #[test]
    fn confirmed_transform_event_scan_rejects_renamed_fingerprints_but_not_generic_logs() {
        let root = PathBuf::from("/repo");
        let logging_path = root.join("server/src/proxy/logging.rs");
        let logging_source = r#"
            fn transform_summary_log_fields() { let response_digest = value; }
            fn transform_summary_event_fields() {}
            fn transform_failure_event_fields() {}
            fn log_transform_summary() {}
            fn log_transform_failure() {}
        "#;
        let violations =
            scan_confirmed_transform_event_boundaries(&root, &logging_path, logging_source);
        assert_eq!(violations.len(), 1);
        assert_eq!(
            violations[0].reason,
            "Payload-derived field is forbidden in confirmed Transform structured events"
        );

        let non_stream_path = root.join("server/src/proxy/runtime/transport/non_stream.rs");
        let non_stream_source = r#"
            crate::warn_event!(
                "proxy.gemini_count_tokens_observation_degraded",
                request_id = request_id,
                response_length = value,
            );
            crate::debug_event!(
                "proxy.upstream_error_body",
                response_body_bytes = value,
            );
        "#;
        let violations =
            scan_confirmed_transform_event_boundaries(&root, &non_stream_path, non_stream_source);
        assert_eq!(violations.len(), 1);
        assert_eq!(
            violations[0].reason,
            "Payload-derived field is forbidden in confirmed Transform structured events"
        );
    }

    #[test]
    fn repository_log_lint_passes() {
        let root = workspace_root();
        let violations = collect_log_lint_violations(&root).expect("log lint should scan repo");
        assert!(
            violations.is_empty(),
            "unexpected violations: {violations:#?}"
        );
    }
}
