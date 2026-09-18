fn hot_path_files() -> [(&'static str, &'static str); 15] {
    [
        ("auth/mod.rs", include_str!("auth/mod.rs")),
        ("gemini.rs", include_str!("gemini.rs")),
        ("generation.rs", include_str!("generation.rs")),
        ("pipeline/mod.rs", include_str!("pipeline/mod.rs")),
        ("request.rs", include_str!("request.rs")),
        (
            "runtime/executor/mod.rs",
            include_str!("runtime/executor/mod.rs"),
        ),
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
            "runtime/transport/stream/mod.rs",
            include_str!("runtime/transport/stream/mod.rs"),
        ),
        (
            "runtime/transport/stream/capture.rs",
            include_str!("runtime/transport/stream/capture.rs"),
        ),
        (
            "runtime/transport/stream/finalize.rs",
            include_str!("runtime/transport/stream/finalize.rs"),
        ),
        (
            "runtime/transport/stream/protocol.rs",
            include_str!("runtime/transport/stream/protocol.rs"),
        ),
        (
            "runtime/transport/stream/worker.rs",
            include_str!("runtime/transport/stream/worker.rs"),
        ),
        ("utility.rs", include_str!("utility.rs")),
    ]
}

#[test]
fn ordinary_success_path_allows_only_the_unique_request_completion_info_event() {
    for (path, contents) in hot_path_files() {
        assert!(
            !contents.contains("info!(") && !contents.contains("info_event!("),
            "{path} should not emit info-level logs on the ordinary request path"
        );
    }
    let logging_contract = include_str!("../logging/contract.rs");
    let completion = logging_contract
        .split_once("pub(crate) fn complete(")
        .expect("request observation context must own completion")
        .1
        .split_once("#[cfg(test)]")
        .expect("completion implementation must precede its tests")
        .0;
    assert_eq!(completion.matches("\"proxy.request_completed\"").count(), 1);
    assert!(completion.contains("compare_exchange(false, true"));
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
    let types = format!(
        "{}\n{}",
        include_str!("../../../crates/domain/src/request_evidence/record.rs"),
        include_str!("../../../crates/domain/src/request_evidence/shared.rs")
    );
    let handle = include_str!("../service/request_evidence/handle/mod.rs");
    let finalizer = include_str!("../service/request_evidence/finalizer.rs");
    let pipeline = include_str!("pipeline/mod.rs");
    let log_writer = include_str!("runtime/log_writer/mod.rs");
    let bootstrap = include_str!("../service/bootstrap/mod.rs");
    let shutdown = include_str!("../service/lifecycle/shutdown.rs");
    let transport_body = include_str!("runtime/transport/body.rs");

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
    assert!(handle.contains("on_terminal();"));
    assert!(handle.contains("self.inner.finalizer.submit(frozen)"));
    let resolve = finalizer
        .find("resolve_for_finalization(shutdown).await")
        .expect("Artifact handles resolve in the finalizer");
    let sequence = finalizer[resolve..]
        .find("let sequence = writer.allocate_submission_sequence()")
        .map(|position| resolve + position)
        .expect("successful sequence allocation follows Artifact resolution");
    let admission = finalizer
        .find(".admit_submission(envelope)")
        .expect("finalized Envelope reaches the reliable writer");
    assert!(resolve < sequence && sequence < admission);
    assert!(handle.contains("compare_exchange("));
    assert!(pipeline.contains("finish_success_async("));
    assert!(pipeline.contains("finish_request_evidence_error_async("));
    assert!(handle.contains("finish_success_async_with_terminal_hook("));
    assert!(handle.contains("finish_error_async_with_terminal_hook("));
    assert!(handle.contains("finish_cancelled_async_with_terminal_hook("));
    assert!(log_writer.contains("finish_request_evidence_from_context(&evidence_context, || {"));
    assert!(bootstrap.contains("RequestRecordPersistedSinkFanout::new(vec!["));
    assert!(bootstrap.contains("governance_sink,"));
    assert!(bootstrap.contains("metrics_sink,"));
    assert!(transport_body.contains("spawn_request_cleanup("));
    assert!(transport_body.contains("crate::logging::with_request_observation_scope("));
    let request_cleanup = shutdown
        .find("phase_started(lifecycle, PersistenceShutdownPhase::RequestCleanup)")
        .unwrap();
    let after_cleanup = &shutdown[request_cleanup..];
    let reconciler = request_cleanup
        + after_cleanup
            .find("PersistenceShutdownPhase::RequestArtifactReconciler")
            .unwrap();
    let artifact_drain = reconciler
        + shutdown[reconciler..]
            .find("phase_started(lifecycle, PersistenceShutdownPhase::RequestArtifactDrain)")
            .unwrap();
    let finalization = artifact_drain
        + shutdown[artifact_drain..]
            .find("PersistenceShutdownPhase::RequestEvidenceFinalization")
            .unwrap();
    let evidence_drain = finalization
        + shutdown[finalization..]
            .find("phase_started(lifecycle, PersistenceShutdownPhase::RequestRecordDrain)")
            .unwrap();
    let database = evidence_drain
        + shutdown[evidence_drain..]
            .find("phase_started(lifecycle, PersistenceShutdownPhase::DatabaseRuntime)")
            .unwrap();
    assert!(
        request_cleanup < reconciler
            && reconciler < artifact_drain
            && artifact_drain < finalization
            && finalization < evidence_drain
            && evidence_drain < database
    );
}

#[test]
fn downstream_payload_capture_is_shared_by_generation_and_utility_but_not_models() {
    let pipeline = include_str!("pipeline/mod.rs");
    let request = include_str!("request.rs");
    let generation = include_str!("generation.rs");
    let utility = include_str!("utility.rs");
    let models = include_str!("models.rs");

    assert_eq!(
        pipeline
            .matches("parse_downstream_request(&context, request).await?")
            .count(),
        2,
        "generation and utility must share the authenticated Body capture boundary"
    );
    assert!(pipeline.contains("ArtifactKindV4::DownstreamRequest, artifact_capture"));
    assert!(pipeline.contains("context.app_state.artifact_writer().as_ref()"));
    assert!(generation.contains("ParsedProxyRequest { data, body: _body }"));
    assert!(utility.contains("ParsedProxyRequest { data, body: _body }"));
    assert!(!models.contains("parse_json_request"));
    assert!(!models.contains("artifact_writer"));

    let collect = request
        .find("axum::body::to_bytes")
        .expect("request Body must be collected once");
    let capture = request
        .find("let capture_request = ArtifactCaptureRequestV4::try_new")
        .expect("exact collected Bytes must be submitted");
    let parse = request
        .find("let parsed = serde_json::from_slice(&body_bytes)")
        .expect("JSON parsing must use the same collected Bytes");
    assert!(collect < capture && capture < parse);
    assert!(request.contains("body_bytes.clone()"));
    assert!(!request[..request.find("#[cfg(test)]").unwrap()].contains("to_vec("));
}

#[test]
fn upstream_payload_capture_uses_the_final_transport_bytes_before_all_post_materialize_work() {
    let executor = include_str!("runtime/executor/mod.rs");
    let production = &executor[..executor.find("#[cfg(test)]").unwrap()];

    let materialize = production
        .find("let mut materialized = match kind")
        .expect("the shared generation/utility materialization boundary");
    let request_record = production[materialize..]
        .find(".record_upstream_request(")
        .map(|offset| materialize + offset)
        .expect("typed upstream request facts");
    let capture = production[request_record..]
        .find("capture_upstream_request_artifact(")
        .map(|offset| request_record + offset)
        .expect("upstream Artifact capture");
    let provider_client = production[capture..]
        .find(".provider_client(")
        .map(|offset| capture + offset)
        .expect("Provider Client construction");
    let governance = production[provider_client..]
        .find("admit_api_key_request_with_evidence(")
        .map(|offset| provider_client + offset)
        .expect("API key governance admission");
    let credential = production[governance..]
        .find("let selected_provider_credential = target.selected_credential;")
        .map(|offset| governance + offset)
        .expect("planned Provider credential handoff");
    let authentication = production[credential..]
        .find("apply_provider_authentication(")
        .map(|offset| credential + offset)
        .expect("Provider authentication mutation");
    let transport = production[authentication..]
        .find("send_materialized_request(")
        .map(|offset| authentication + offset)
        .expect("transport handoff");

    assert!(
        materialize < request_record
            && request_record < capture
            && capture < provider_client
            && provider_client < governance
            && governance < credential
            && credential < authentication
            && authentication < transport
    );
    assert!(production.contains("&materialized.final_body"));
    assert!(production.contains("final_body.clone()"));
    assert!(production.contains("ArtifactContentTypeV4::Json"));
    assert!(production.contains("ArtifactContentEncodingV4::Identity"));

    let helper_start = production
        .find("fn capture_upstream_request_artifact(")
        .expect("capture helper");
    let helper_end = production[helper_start..]
        .find("\n}\n")
        .map(|offset| helper_start + offset)
        .expect("capture helper end");
    let helper = &production[helper_start..helper_end];
    for forbidden in ["final_url", "final_headers", "credential", "query"] {
        assert!(
            !helper.contains(forbidden),
            "Artifact capture must not receive {forbidden}"
        );
    }
}

#[test]
fn request_record_contract_excludes_payload_headers_cookies_and_raw_error_bodies() {
    let types = include_str!("../../../crates/domain/src/request_evidence/record.rs");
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
        include_str!("../service/request_evidence/writer/mod.rs"),
        include_str!("../service/request_evidence/writer/admission.rs"),
        include_str!("../service/request_evidence/writer/barrier.rs"),
        include_str!("../service/request_evidence/writer/dispatcher.rs"),
        include_str!("../service/request_evidence/writer/persistence.rs"),
        include_str!("../service/request_evidence/writer/sink.rs"),
        include_str!("../service/request_evidence/writer/state.rs"),
        include_str!("../service/request_evidence/handle/mod.rs"),
        include_str!("../../../crates/domain/src/request_evidence/envelope.rs"),
        include_str!("../../../crates/domain/src/request_evidence/status.rs"),
        include_str!("../service/app_state.rs"),
        include_str!("../service/infra.rs"),
    ];
    for forbidden in [
        "mpsc::channel(100)",
        ".try_send(",
        "set_persisted_sink",
        "LogManager",
        "PayloadArtifact",
    ] {
        assert!(
            sources.iter().all(|source| !source.contains(forbidden)),
            "R4.2 production source must not contain {forbidden}"
        );
    }

    let migrations = [
        include_str!(
            "../../../crates/database/migrations/sqlite_clean/2026-09-07-090000_r99_terminal_baseline/up.sql"
        ),
        include_str!(
            "../../../crates/database/migrations/postgres_clean/2026-09-07-090000_r99_terminal_baseline/up.sql"
        ),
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
            "terminal baseline must not create {forbidden}"
        );
    }
}

#[test]
fn transform_diagnostic_timeline_uses_one_bounded_canonical_payload_and_query_projections() {
    let sqlite_migration = include_str!(
        "../../../crates/database/migrations/sqlite_clean/2026-09-07-090000_r99_terminal_baseline/up.sql"
    );
    let postgres_migration = include_str!(
        "../../../crates/database/migrations/postgres_clean/2026-09-07-090000_r99_terminal_baseline/up.sql"
    );
    let migrations = [sqlite_migration, postgres_migration];

    for table in [
        "request_diagnostic",
        "request_transform_segment_projection",
        "request_transform_issue_projection",
    ] {
        assert!(
            migrations
                .iter()
                .all(|migration| migration.contains(&format!("CREATE TABLE {table}"))),
            "both terminal baselines must create {table}"
        );
    }
    for migration in migrations {
        let migration = migration.to_ascii_lowercase();
        for retired in [
            "create table request_diagnostic_event",
            "create table request_diagnostic_source",
            "create table request_diagnostic_patch_rule",
            "create table request_diagnostic_transform_issue",
        ] {
            assert!(
                !migration.contains(retired),
                "terminal baseline must not restore {retired}"
            );
        }
        assert!(migration.contains("timeline_payload"));
        assert!(migration.contains("payload_schema_version"));
        assert!(migration.contains("262144"));
        assert!(migration.contains("request_transform_segment_projection"));
        assert!(migration.contains("request_transform_issue_projection"));
    }

    let diagnostics_api = include_str!("../service/admin/request_record/diagnostic.rs");
    let production_sources = [
        include_str!("../../../crates/domain/src/request_evidence/diagnostic/mod.rs"),
        include_str!("../../../crates/domain/src/request_evidence/diagnostic/contract.rs"),
        include_str!("../../../crates/domain/src/request_evidence/diagnostic/detail.rs"),
        include_str!("../../../crates/domain/src/request_evidence/diagnostic/event.rs"),
        include_str!("../../../crates/domain/src/request_evidence/diagnostic/collector.rs"),
        include_str!("../../../crates/domain/src/request_evidence/diagnostic/timeline.rs"),
        include_str!("../../../crates/domain/src/request_evidence/envelope.rs"),
        include_str!("../../../crates/database/src/request_diagnostic/mod.rs"),
        include_str!("../../../crates/database/src/request_record/diagnostic.rs"),
        diagnostics_api,
    ];
    let production = production_sources.join("\n");
    assert!(production.contains("EvidenceEnvelopeV16"));
    assert!(production.contains("DiagnosticTimelineV3"));
    assert!(!production.contains("struct EvidenceEnvelopeV2 {"));
    assert!(!production.contains("struct EvidenceEnvelopeV1 {"));
    assert!(production.contains("MAX_DIAGNOSTIC_EVENTS_V5: usize = 128"));
    assert!(production.contains("MAX_PATCH_DETAIL_EVENTS_V5: usize = 44"));
    assert!(
        include_str!("../../../crates/domain/src/request_evidence/history/channel_v15/contract.rs")
            .contains("MAX_PATCH_DETAIL_EVENTS_V4: usize = 44")
    );
    assert!(
        include_str!("../controller/request_record/mod.rs")
            .contains("/request-records/{request_id}/diagnostics")
    );
    assert!(production.contains("MAX_DIAGNOSTIC_PAYLOAD_BYTES"));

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
