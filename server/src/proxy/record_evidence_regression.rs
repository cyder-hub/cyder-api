fn hot_path_files() -> [(&'static str, &'static str); 11] {
    [
        ("auth.rs", include_str!("auth.rs")),
        ("gemini.rs", include_str!("gemini.rs")),
        ("generation.rs", include_str!("generation.rs")),
        ("pipeline.rs", include_str!("pipeline.rs")),
        ("request.rs", include_str!("request.rs")),
        ("runtime/executor.rs", include_str!("runtime/executor.rs")),
        ("runtime/facade.rs", include_str!("runtime/facade.rs")),
        (
            "runtime/transport/mod.rs",
            include_str!("runtime/transport/mod.rs"),
        ),
        (
            "runtime/transport/non_stream.rs",
            include_str!("runtime/transport/non_stream.rs"),
        ),
        (
            "runtime/transport/stream.rs",
            include_str!("runtime/transport/stream.rs"),
        ),
        ("utility.rs", include_str!("utility.rs")),
    ]
}

#[test]
fn ordinary_success_path_modules_do_not_emit_info_logs() {
    for (path, contents) in hot_path_files() {
        assert!(
            !contents.contains("info!(") && !contents.contains("info_event!("),
            "{path} should not emit info-level logs on the ordinary request path"
        );
    }
}

#[test]
fn hot_path_modules_do_not_use_structured_builder_api() {
    let event_builder = ["event_", "message("].concat();
    let field_builder = [".fi", "eld("].concat();
    for (path, contents) in hot_path_files() {
        assert!(
            !contents.contains(&event_builder) && !contents.contains(&field_builder),
            "{path} should not use the structured log builder API directly"
        );
    }
}

#[test]
fn request_record_domain_owns_normalized_urls_and_structured_terminal_evidence() {
    let types = include_str!("../service/request_evidence/types.rs");
    let handle = include_str!("../service/request_evidence/handle.rs");

    for required in [
        "downstream_request_url: Option<UrlSnapshot>",
        "request_url: Option<UrlSnapshot>",
        "stage: ExecutionStage",
        "visibility: ResponseVisibility",
        "error: Option<ErrorFacts>",
    ] {
        assert!(
            types.contains(required),
            "RequestRecord must own {required}"
        );
    }
    assert!(handle.contains("finish_error("));
    assert!(handle.contains("finish_cancelled("));
    assert!(handle.contains("compare_exchange("));
}

#[test]
fn request_record_contract_excludes_payload_headers_cookies_and_raw_error_bodies() {
    let types = include_str!("../service/request_evidence/types.rs");
    for forbidden in [
        "request_body:",
        "response_body:",
        "request_headers:",
        "response_headers:",
        "cookies:",
        "body_text:",
        "body_base64:",
    ] {
        assert!(
            !types
                .lines()
                .any(|line| line.trim_start().starts_with(forbidden)),
            "RequestRecord domain must not retain {forbidden}"
        );
    }
}

#[test]
fn proxy_error_events_never_log_client_payload_or_upstream_body() {
    let logging_source = include_str!("../logging.rs");
    let helper = logging_source
        .split_once("fn proxy_error_event_message")
        .expect("proxy error event helper should exist")
        .1
        .split_once("pub(crate) fn log_proxy_error_event")
        .expect("proxy error event helper should have a bounded body")
        .0;

    for forbidden in [
        "client_payload",
        "response_body",
        "body_text",
        "body_base64",
    ] {
        assert!(
            !helper.contains(forbidden),
            "proxy error event helper must not access {forbidden}"
        );
    }
}
