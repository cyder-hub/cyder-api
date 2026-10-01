use crate::SseEvent;
use cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol};
use serde_json::Value;

use super::replay::{
    build_replay_regression_report, load_sse_fixture, replay_fixture_through_transformer,
    replay_report_emitted_all_frames, replay_summary_passed, stage2_replay_fixture_cases,
    validate_provider_native_schema,
};
use super::*;

#[test]
fn test_transform_contract_summary_covers_failures_outcomes_and_accounting() {
    let summary = build_transform_contract_summary(&crate::test_transform_context());
    let failures = summary
        .cases
        .iter()
        .filter(|case| !case.passed)
        .collect::<Vec<_>>();

    assert_eq!(summary.required_case_count, 11);
    assert_eq!(summary.case_count, 11);
    assert_eq!(summary.passed_case_count, 11, "{failures:#?}");
    assert!(summary.accounting_closed, "{:#?}", summary.cases);
    assert!(summary.payload_free);
    for outcome in [
        "lossless",
        "controlled_loss_minor",
        "explicit_reject",
        "fatal_error",
    ] {
        assert!(summary.outcome_counts.contains_key(outcome), "{outcome}");
    }
    assert!(summary.dropped_diagnostic_count > 0);
    assert!(summary.passed);
}

#[test]
fn test_transform_contract_report_omits_payload_and_safe_summary() {
    let payload = serde_json::to_string(&build_transform_contract_summary(
        &crate::test_transform_context(),
    ))
    .expect("contract summary must serialize");

    assert!(!payload.contains("QUALITY_PRIVATE_SENTINEL"));
    assert!(!payload.contains("safe_summary"));
    assert!(!payload.contains("sha256"));
}

#[test]
fn test_transform_contract_gate_rejects_silent_unaccounted_input() {
    let mut cases = build_transform_contract_summary(&crate::test_transform_context()).cases;
    let case = cases
        .iter_mut()
        .find(|case| case.contract_name == "stream_decode_failure")
        .expect("stream decode contract case");
    case.accounted_input_count = 0;
    case.accounting_closed = false;
    case.passed = false;

    let summary = super::contracts::summarize_contract_cases(cases);

    assert!(!summary.accounting_closed);
    assert!(!summary.passed);
}

#[test]
fn test_stage2_replay_regression_summary_matches_expected_counts() {
    let summary = build_stage2_replay_regression_summary(&crate::test_transform_context());
    let schema_failures: Vec<_> = summary
        .reports
        .iter()
        .filter(|report| !report.schema_conformant)
        .map(|report| (report.fixture_name.clone(), report.schema_errors.clone()))
        .collect();
    let incomplete_fixtures: Vec<_> = summary
        .reports
        .iter()
        .filter(|report| !replay_report_emitted_all_frames(report))
        .map(|report| {
            (
                report.fixture_name.clone(),
                report.expected_min_transformed_frame_count,
                report.transformed_frame_count,
            )
        })
        .collect();

    assert_eq!(summary.fixture_count, 9);
    assert_eq!(
        summary.transformed_fixture_count, 9,
        "{incomplete_fixtures:?}"
    );
    assert!(summary.schema_conformance_required);
    assert_eq!(
        summary.schema_conformant_fixture_count, 9,
        "{schema_failures:?}"
    );
    assert!(summary.provider_schema_conformant);
    assert_eq!(summary.preserved_text_count, 9);
    assert_eq!(
        summary.preserved_tool_call_count, 9,
        "{:?}",
        summary.reports
    );
    assert_eq!(summary.preserved_finish_reason_count, 9);
    assert_eq!(summary.preserved_usage_count, 9);
    assert_eq!(summary.preserved_reasoning_count, 9);
    assert_eq!(summary.preserved_binary_payload_count, 9);
    assert!(summary.passed);
}

#[test]
fn sensitive_content_native_anthropic_replay_has_one_tool_lifecycle() {
    let case = stage2_replay_fixture_cases()
        .into_iter()
        .find(|case| case.fixture_name == "anthropic_tool_use_json_delta")
        .unwrap();
    let fixture = load_sse_fixture(case.fixture_json);
    let transformed = replay_fixture_through_transformer(
        &crate::test_transform_context(),
        case.upstream_protocol,
        case.downstream_protocol,
        &fixture,
    );
    assert_eq!(transformed.len(), 9);
    let frames = transformed
        .iter()
        .map(|event| serde_json::from_str::<Value>(&event.data).unwrap())
        .collect::<Vec<_>>();
    for kind in ["response.output_item.added", "response.output_item.done"] {
        let items = frames
            .iter()
            .filter(|frame| frame["type"] == kind && frame["item"]["type"] == "function_call")
            .collect::<Vec<_>>();
        assert_eq!(
            items.len(),
            1,
            "{kind}: native mirror must not duplicate a tool"
        );
        assert_eq!(items[0]["item"]["call_id"], "toolu_01");
        assert_eq!(items[0]["item"]["name"], "lookup_weather");
    }
    let arguments = frames
        .iter()
        .filter(|frame| frame["type"] == "response.function_call_arguments.delta")
        .map(|frame| frame["delta"].as_str().unwrap())
        .collect::<String>();
    assert_eq!(
        serde_json::from_str::<Value>(&arguments).unwrap(),
        serde_json::json!({"city":"Boston","unit":"celsius"})
    );
    let summary = build_stage2_replay_regression_summary(&crate::test_transform_context());
    assert!(summary.passed);
}

#[test]
fn test_replay_report_emitted_all_frames_rejects_partial_output() {
    let report = ReplayRegressionReport {
        fixture_name: "partial".to_string(),
        upstream_protocol: UpstreamProtocol::Openai,
        downstream_protocol: DownstreamProtocol::Responses,
        source: SemanticReplaySnapshot::default(),
        target: SemanticReplaySnapshot::default(),
        source_frame_count: 4,
        expected_min_transformed_frame_count: 3,
        transformed_frame_count: 1,
        schema_conformant: true,
        schema_errors: Vec::new(),
        preserved_text: true,
        preserved_reasoning: true,
        preserved_tool_calls: true,
        preserved_finish_reason: true,
        preserved_usage: true,
        preserved_binary_payloads: true,
    };

    assert!(!replay_report_emitted_all_frames(&report));
}

#[test]
fn test_replay_summary_gate_requires_finish_reason_preservation() {
    assert!(!replay_summary_passed(
        5, 4, true, true, true, 5, 4, 5, 4, 5, 5
    ));
    assert!(!replay_summary_passed(
        5, 4, true, false, true, 5, 4, 5, 5, 5, 5
    ));
    assert!(!replay_summary_passed(
        5, 4, true, true, false, 5, 4, 5, 5, 5, 5
    ));
    assert!(replay_summary_passed(
        5, 4, true, true, true, 5, 4, 5, 5, 5, 5
    ));
    assert!(replay_summary_passed(
        5, 4, false, false, true, 5, 4, 5, 5, 5, 5
    ));
}

#[test]
fn test_replay_report_responses_formal_lifecycle_preserves_semantics_and_schema() {
    let case = stage2_replay_fixture_cases()
        .into_iter()
        .find(|case| case.fixture_name == "responses_formal_item_lifecycle")
        .expect("responses formal lifecycle case");
    let report = build_replay_regression_report(&crate::test_transform_context(), case);

    assert!(report.schema_conformant, "{:?}", report.schema_errors);
    assert!(report.preserved_text);
    assert!(report.preserved_tool_calls);
    assert!(report.preserved_finish_reason);
    assert!(report.preserved_usage);
    assert_eq!(report.source.text, "Need weather.");
    assert_eq!(report.target.text, "Need weather.");
    assert_eq!(
        report.target.tool_calls,
        vec![SemanticToolCall {
            name: Some("lookup_weather".to_string()),
            arguments: "{\"city\":\"Boston\"}".to_string(),
        }]
    );
}

#[test]
fn test_replay_report_openai_compatible_fixture_preserves_model_and_schema() {
    let case = stage2_replay_fixture_cases()
        .into_iter()
        .find(|case| case.fixture_name == "openai_compatible_deepseek_tool_stream")
        .expect("openai compatible case");
    let report = build_replay_regression_report(&crate::test_transform_context(), case);

    assert!(report.schema_conformant, "{:?}", report.schema_errors);
    assert!(report.preserved_text);
    assert!(report.preserved_tool_calls);
    assert_eq!(report.source.model.as_deref(), Some("deepseek-chat"));
    assert_eq!(report.target.model.as_deref(), Some("deepseek-chat"));
    assert_eq!(report.target.text, "One moment.");
}

#[test]
fn test_provider_native_schema_validation_rejects_legacy_wrapped_responses_frame() {
    let failures = validate_provider_native_schema(
        DownstreamProtocol::Responses,
        &[SseEvent {
            data: serde_json::to_string(&serde_json::json!({
                "id": "resp_legacy",
                "model": "gpt-4.1",
                "delta": {
                    "type": "response.output_text.delta",
                    "item_id": "msg_1",
                    "output_index": 0,
                    "content_index": 0,
                    "delta": "hello"
                }
            }))
            .unwrap(),
            ..Default::default()
        }],
    );

    assert_eq!(failures.len(), 1);
    assert!(failures[0].contains("legacy wrapped delta envelope"));
}

#[test]
fn test_benchmark_threshold_evaluation_reports_regressions() {
    let summary = BenchmarkSummary {
        format_version: 1,
        quick: true,
        warmup_rounds: 2,
        sample_rounds: 8,
        scenarios: vec![BenchmarkScenarioMetrics {
            kind: "stream".to_string(),
            name: "responses_to_anthropic_long_session".to_string(),
            throughput_ops_per_sec: 2400.0,
            throughput_mib_per_sec: 64.0,
            p50_ms: 0.40,
            p95_ms: 0.48,
            avg_allocations: 5000.0,
            avg_reallocations: 330.0,
            avg_allocated_bytes: 0.60 * 1024.0 * 1024.0,
            avg_peak_bytes: 15.5 * 1024.0,
        }],
    };
    let thresholds = BenchmarkThresholds {
        format_version: 1,
        quick: true,
        require_native_schema_conformance: true,
        checks: vec![BenchmarkThresholdRule {
            kind: "stream".to_string(),
            scenario: "responses_to_anthropic_long_session".to_string(),
            min_ops_per_sec: Some(2600.0),
            max_p95_ms: Some(0.40),
            max_allocs_per_op: Some(4600.0),
            max_reallocs_per_op: Some(320.0),
            max_alloc_mib_per_op: Some(0.52),
            max_peak_kib_per_op: Some(15.0),
        }],
    };

    let checks = evaluate_benchmark_thresholds(&summary, &thresholds);

    assert_eq!(checks.len(), 1);
    assert!(!checks[0].passed);
    assert_eq!(checks[0].failures.len(), 6);
}

#[test]
fn test_quality_report_file_helpers_round_trip_gate_artifacts() {
    let temp_dir = tempfile::tempdir().expect("quality gate temp dir");
    let thresholds_path = temp_dir.path().join("thresholds.json");
    let report_path = temp_dir.path().join("artifacts/quality-report.json");
    let thresholds = BenchmarkThresholds {
        format_version: 1,
        quick: true,
        require_native_schema_conformance: true,
        checks: Vec::new(),
    };
    std::fs::write(
        &thresholds_path,
        serde_json::to_vec_pretty(&thresholds).expect("serialize thresholds"),
    )
    .expect("write thresholds");

    let loaded = load_benchmark_thresholds(&thresholds_path).expect("load thresholds");
    assert_eq!(loaded, thresholds);

    let report = build_transform_quality_report(
        &crate::test_transform_context(),
        BenchmarkSummary {
            format_version: 1,
            quick: true,
            warmup_rounds: 2,
            sample_rounds: 8,
            scenarios: Vec::new(),
        },
        &loaded,
    );
    assert!(report.passed, "{:#?}", report.contract_summary.cases);
    assert_eq!(report.format_version, 2);

    write_transform_quality_report(&report_path, &report).expect("write quality report");
    let persisted: TransformQualityReport = serde_json::from_slice(
        &std::fs::read(&report_path).expect("read persisted quality report"),
    )
    .expect("parse persisted quality report");
    assert_eq!(persisted, report);
}
