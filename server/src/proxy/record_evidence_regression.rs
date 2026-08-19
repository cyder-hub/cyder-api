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
    let pipeline = include_str!("pipeline.rs");
    let log_writer = include_str!("runtime/log_writer.rs");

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
    assert!(handle.contains("finish_success_async("));
    assert!(handle.contains("finish_error_async("));
    assert!(handle.contains("finish_cancelled_async("));
    assert!(handle.contains("admit_submission(submission).await"));
    assert!(handle.contains("admit_submission_detached(submission)"));
    assert!(handle.contains("compare_exchange("));
    assert!(pipeline.contains("finish_success_async("));
    assert!(pipeline.contains("finish_request_evidence_error_async("));
    assert!(handle.contains("finish_success_async_with_terminal_hook("));
    assert!(handle.contains("finish_error_async_with_terminal_hook("));
    assert!(handle.contains("finish_cancelled_async_with_terminal_hook("));
    assert!(log_writer.contains("finish_request_evidence_from_context(&evidence_context, || {"));
    assert!(log_writer.contains("governance_completion = Some(spawn_request_completion("));
    assert!(log_writer.contains("app_state.infra.spawn_request_cleanup("));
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
fn reliable_evidence_writer_does_not_restore_retired_or_future_contracts() {
    let sources = [
        include_str!("../service/request_evidence/writer.rs"),
        include_str!("../service/request_evidence/handle.rs"),
        include_str!("../service/request_evidence/envelope.rs"),
        include_str!("../service/request_evidence/status.rs"),
        include_str!("../service/app_state.rs"),
        include_str!("../service/infra.rs"),
    ];
    for forbidden in [
        "mpsc::channel(100)",
        ".try_send(",
        "set_persisted_sink",
        "LogManager",
        "PayloadArtifact",
        "ArtifactWriter",
    ] {
        assert!(
            sources.iter().all(|source| !source.contains(forbidden)),
            "R4.2 production source must not contain {forbidden}"
        );
    }

    let migrations = [
        include_str!("../../migrations/sqlite/2026-08-19-090000_reliable_evidence_writer/up.sql"),
        include_str!("../../migrations/postgres/2026-08-19-090000_reliable_evidence_writer/up.sql"),
    ];
    for forbidden in [
        "request_evidence_gap",
        "diagnostic_event",
        "payload_artifact",
    ] {
        assert!(
            migrations
                .iter()
                .all(|migration| !migration.to_ascii_lowercase().contains(forbidden)),
            "R4.2 migrations must not create {forbidden}"
        );
    }
}

#[test]
fn transform_diagnostic_timeline_is_relational_bounded_payload_free_and_scope_closed() {
    let sqlite_migration =
        include_str!("../../migrations/sqlite/2026-08-20-090000_transform_evidence_v2/up.sql");
    let postgres_migration =
        include_str!("../../migrations/postgres/2026-08-20-090000_transform_evidence_v2/up.sql");
    let migrations = [sqlite_migration, postgres_migration];

    for table in [
        "request_diagnostic_event",
        "request_diagnostic_source",
        "request_diagnostic_acl",
        "request_diagnostic_governance",
        "request_diagnostic_provider_key",
        "request_diagnostic_patch_evaluation",
        "request_diagnostic_patch_layer",
        "request_diagnostic_patch_rule",
        "request_diagnostic_patch_conflict",
        "request_diagnostic_transform_segment",
        "request_diagnostic_transform_issue",
        "request_diagnostic_truncation",
    ] {
        assert!(
            migrations
                .iter()
                .all(|migration| migration.contains(&format!("CREATE TABLE {table}"))),
            "both R4.4 migrations must create typed relation {table}"
        );
    }
    for migration in migrations {
        let migration = migration.to_ascii_lowercase();
        for forbidden in [
            "context_json",
            "details_json",
            "payload_json",
            " jsonb",
            "request_body",
            "response_body",
            "api_key_value",
            "provider_credential",
            "value_json",
            "raw_error",
        ] {
            assert!(
                !migration.contains(forbidden),
                "R4.4 relational migration must not contain {forbidden}"
            );
        }
        assert!(migration.contains("sequence between 1 and 128"));
        assert!(migration.contains("on delete cascade"));
    }

    let controller = include_str!("../controller/request_record.rs");
    let diagnostics_api = controller
        .split_once("struct RequestDiagnosticTimelineResponse")
        .expect("request controller should define the diagnostics DTO")
        .1
        .split_once("impl TryFrom<RequestRecordListRow>")
        .expect("diagnostics DTO should end before list mapping")
        .0;
    let production_sources = [
        include_str!("../service/request_evidence/diagnostic.rs"),
        include_str!("../service/request_evidence/envelope.rs"),
        include_str!("../database/request_diagnostic.rs"),
        diagnostics_api,
    ];
    let production = production_sources.join("\n");
    assert!(production.contains("EvidenceEnvelopeV3"));
    assert!(!production.contains("EvidenceEnvelopeV2"));
    assert!(!production.contains("EvidenceEnvelopeV1"));
    assert!(production.contains("MAX_DIAGNOSTIC_EVENTS_V2: usize = 128"));
    assert!(production.contains("MAX_PATCH_DETAIL_EVENTS_V2: usize = 50"));
    assert!(controller.contains("/request-records/{request_id}/diagnostics"));
    assert!(!production.contains("serde_json::Value"));
    assert!(!production.contains("HashMap<String"));

    for forbidden in [
        "TransformEvidence",
        "PayloadArtifact",
        "RequestAttempt",
        "RouteCandidate",
        "ReplayBundle",
        "AlertDelivery",
        "SystemConfig",
        "WorkspaceId",
        "TenantId",
    ] {
        assert!(
            !production.contains(forbidden),
            "R4.4 production boundary must not restore or prebuild {forbidden}"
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
