use super::*;
use crate::request_evidence::{TransformPhase, TransformReasonCode, TransformSemanticUnit, v22::*};
use serde_json::{Value, json};
use std::{collections::BTreeSet, num::NonZeroU64};

fn event(tokens: u32) -> TransformEventV23 {
    TransformEventV23 {
        phase: TransformPhase::RequestEncode,
        semantic_object: TransformSemanticUnit::RequestEnvelope,
        action: TransformEventActionV23::Supplement,
        reason_code: TransformReasonCode::SyntheticAnthropicMaxTokens,
        impact: TransformEventImpactV23::Equivalent,
        occurrence_count: NonZeroU64::new(1).unwrap(),
        parameters: TransformSafeParametersV23 {
            default_max_tokens: Some(tokens),
            ..Default::default()
        },
    }
}
fn root() -> RequestRecordV23 {
    serde_json::from_value(json!({
        "record_id":"1","request_id":"00000000-0000-0000-0000-000000000001",
        "user_id":"2","api_key_id":"3","api_key_credential_id":"4",
        "operation":"CONVERSATION","downstream_protocol":"OPENAI","status":"ERROR",
        "visibility":"not_visible","error_code":"invalid_request_error",
        "upstream_outcome":"NOT_DISPATCHED","actual_response_mode":"NOT_FORMED",
        "received_at":1000,"persisted_at":1010,"total_duration_ms":10,"request_source":"STANDARD"
    }))
    .unwrap()
}
fn data() -> RequestRecordDataV23 {
    serde_json::from_value(json!({
        "request_record_id":"1","record_format_version":23,
        "pricing_amount_picos":"0","cost_amount_picos":"0","wallet_amount_picos":"0",
        "pricing_usd_amount_picos":"0","cost_usd_amount_picos":"0","wallet_usd_amount_picos":"0",
        "pricing_status":"NOT_BILLABLE","cost_status":"NOT_BILLABLE",
        "wallet_settlement_status":"NOT_REQUIRED","has_pricing_adjustment":false,
        "primary_pricing_issue_flags":0,"detail_json":{"terminal_stage":"PRE_DISPATCH"},
        "billing_json":{},"request_transform_status":"NOT_EXECUTED","response_transform_status":"NOT_EXECUTED"
    })).unwrap()
}

#[test]
fn source_and_seven_independent_status_codes_are_closed() {
    for source in [
        RequestSourceV23::Standard,
        RequestSourceV23::AdminDiagnostic,
    ] {
        assert_eq!(serde_json::to_value(source).unwrap(), source.as_str());
    }
    assert_eq!(RequestSourceV23::default(), RequestSourceV23::Standard);
    let codes: Vec<_> = TransformStatusV23::ALL.iter().map(|s| s.as_str()).collect();
    assert_eq!(
        codes,
        [
            "NOT_EXECUTED",
            "PASSTHROUGH",
            "CONVERTED",
            "LOSSY",
            "REJECTED",
            "ERROR",
            "UNKNOWN"
        ]
    );
    for status in TransformStatusV23::ALL {
        let encoded = serde_json::to_vec(&status).unwrap();
        assert_eq!(
            serde_json::from_slice::<TransformStatusV23>(&encoded).unwrap(),
            status
        );
    }
    for raw in [
        "\"INCOMPLETE\"",
        "\"STREAM_CONVERTED\"",
        "\"converted\"",
        "null",
        "{}",
    ] {
        assert!(serde_json::from_str::<TransformStatusV23>(raw).is_err());
    }
    assert!(serde_json::from_str::<RequestSourceV23>("\"ARBITRARY_CLIENT_SOURCE\"").is_err());
}

#[test]
fn root_and_data_have_the_exact_30_column_layout_and_only_data_owns_format() {
    let root = serde_json::to_value(root()).unwrap();
    let data = serde_json::to_value(data()).unwrap();
    fn fields(v: &Value) -> BTreeSet<&str> {
        v.as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
    }
    let roots = "record_id request_id client_request_id user_id api_key_id api_key_credential_id logical_model_id logical_model_version_id model_id model_version_id provider_id provider_version_id provider_credential_id api_id requested_model_name resolved_patch_suffix upstream_reported_model operation downstream_protocol status visibility error_code upstream_outcome actual_response_mode upstream_http_status received_at persisted_at total_duration_ms request_source upstream_request_sent_after_ms";
    let details = "request_record_id record_format_version first_response_body_after_ms first_token_after_ms usage_status known_token_lower_bound known_input_tokens known_cache_read_input_tokens known_output_tokens known_input_images known_output_images primary_output_tokens pricing_currency_code wallet_currency_code pricing_amount_picos cost_amount_picos wallet_amount_picos pricing_usd_amount_picos cost_usd_amount_picos wallet_usd_amount_picos pricing_status cost_status wallet_settlement_status has_pricing_adjustment primary_pricing_issue_flags detail_json billing_json request_transform_status response_transform_status diagnostic_json";
    assert_eq!(fields(&root), roots.split_whitespace().collect());
    assert_eq!(fields(&data), details.split_whitespace().collect());
    assert_eq!(fields(&root).len(), 30);
    assert_eq!(fields(&data).len(), 30);
    assert!(root["upstream_request_sent_after_ms"].is_null());
    assert!(data["diagnostic_json"].is_null());
    assert_eq!(
        std::any::type_name::<RequestRecordToolV23>(),
        std::any::type_name::<RequestRecordToolV22>()
    );
    assert_eq!(
        std::any::type_name::<RequestArtifactV23>(),
        std::any::type_name::<RequestArtifactV22>()
    );
    let mut extra = data.clone();
    extra["upstream_request_sent_after_ms"] = json!(1);
    assert!(serde_json::from_value::<RequestRecordDataV23>(extra).is_err());
    let mut extra = root.clone();
    extra["record_format_version"] = json!(23);
    assert!(serde_json::from_value::<RequestRecordV23>(extra).is_err());
}

#[test]
fn null_complete_empty_partial_and_unavailable_diagnostics_do_not_derive_statuses() {
    let mut row = data();
    row.request_transform_status = TransformStatusV23::Lossy;
    row.response_transform_status = TransformStatusV23::Passthrough;
    for diagnostic in [
        None,
        Some(DiagnosticV23::default()),
        Some(DiagnosticV23 {
            request: DiagnosticSideV23 {
                events: vec![event(1024)],
                unavailable_reason: Some(DiagnosticUnavailableReasonV23::CollectionFailed),
            },
            ..Default::default()
        }),
        Some(DiagnosticV23 {
            response: DiagnosticSideV23 {
                events: vec![],
                unavailable_reason: Some(DiagnosticUnavailableReasonV23::ObservationFailed),
            },
            ..Default::default()
        }),
    ] {
        row.diagnostic_json = diagnostic;
        row.validate_extensions().unwrap();
        assert_eq!(row.request_transform_status, TransformStatusV23::Lossy);
        assert_eq!(
            row.response_transform_status,
            TransformStatusV23::Passthrough
        );
    }
    assert_eq!(
        serde_json::to_value(DiagnosticV23::default()).unwrap(),
        json!({"request":{"events":[]},"response":{"events":[]}})
    );
}

#[test]
fn events_merge_by_every_semantic_field_and_parameter_in_first_seen_order_without_old_caps() {
    let mut side = DiagnosticSideV23::default();
    for tokens in 1..=256 {
        side.events.push(event(tokens));
    }
    let mut repeat = event(1);
    repeat.occurrence_count = NonZeroU64::new(5).unwrap();
    side.events.push(repeat);
    side.events.push(event(256));
    let mut different = event(1);
    different.phase = TransformPhase::RequestDecode;
    side.events.push(different.clone());
    side.merge_duplicates().unwrap();
    assert_eq!(side.events.len(), 257);
    assert_eq!(side.events[0].occurrence_count.get(), 6);
    assert_eq!(side.events[255].occurrence_count.get(), 2);
    assert_eq!(side.events[256], different);
    for (i, e) in side.events[..256].iter().enumerate() {
        assert_eq!(e.parameters.default_max_tokens, Some(i as u32 + 1));
    }
}

#[test]
fn count_overflow_wrong_side_and_misleading_loss_are_observation_failures() {
    let mut large = event(1);
    large.occurrence_count = NonZeroU64::new(u64::MAX).unwrap();
    let mut side = DiagnosticSideV23 {
        events: vec![large, event(1)],
        unavailable_reason: None,
    };
    let original = side.clone();
    assert_eq!(
        side.merge_duplicates(),
        Err(EvidenceV23Error::EventCountOverflow)
    );
    assert_eq!(side, original);
    let mut wrong = DiagnosticV23 {
        response: DiagnosticSideV23 {
            events: vec![event(1)],
            unavailable_reason: None,
        },
        ..Default::default()
    };
    assert_eq!(wrong.normalize(), Err(EvidenceV23Error::WrongSide));
    let mut misleading = event(1);
    misleading.action = TransformEventActionV23::ObservationLimit;
    misleading.impact = TransformEventImpactV23::SemanticLoss;
    let mut diagnostic = DiagnosticV23 {
        request: DiagnosticSideV23 {
            events: vec![misleading],
            unavailable_reason: None,
        },
        ..Default::default()
    };
    assert_eq!(
        diagnostic.normalize(),
        Err(EvidenceV23Error::InvalidDiagnostic)
    );
}

#[test]
fn diagnostic_decode_rejects_duplicate_keys_positional_objects_arbitrary_values_and_parent_fields()
{
    let value = json!({"request":{"events":[event(1024)]},"response":{"events":[]}});
    assert!(DiagnosticV23::decode(&serde_json::to_vec(&value).unwrap()).is_ok());
    for name in ["prompt", "tool_arguments", "image", "secret", "raw_value"] {
        let mut invalid = value.clone();
        invalid["request"]["events"][0]["parameters"][name] = json!("sensitive-body");
        assert!(
            DiagnosticV23::decode(&serde_json::to_vec(&invalid).unwrap()).is_err(),
            "{name}"
        );
    }
    for name in [
        "record_format_version",
        "request_id",
        "request_transform_status",
        "response_transform_status",
    ] {
        let mut invalid = value.clone();
        invalid[name] = json!("unwanted-parent-copy");
        assert!(
            DiagnosticV23::decode(&serde_json::to_vec(&invalid).unwrap()).is_err(),
            "{name}"
        );
    }
    for raw in [
        r#"{"request":{"events":[]},"request":{"events":[]},"response":{"events":[]}}"#,
        r#"{"request":[[],null],"response":{"events":[]}}"#,
        r#"[]"#,
    ] {
        assert!(DiagnosticV23::decode(raw.as_bytes()).is_err());
    }
    let mut invalid = value;
    invalid["request"]["events"][0]["occurrence_count"] = json!(0);
    assert!(DiagnosticV23::decode(&serde_json::to_vec(&invalid).unwrap()).is_err());
}

#[test]
fn saved22_is_readable_only_as22_and_new_rows_reject22_or_unknown_versions() {
    assert_eq!(
        SavedRequestFormat::try_from(22).unwrap(),
        SavedRequestFormat::V22
    );
    assert_eq!(
        SavedRequestFormat::try_from(23).unwrap(),
        SavedRequestFormat::V23
    );
    for version in [0, 21, 24, u32::MAX] {
        assert!(SavedRequestFormat::try_from(version).is_err());
    }
    let mut new = data();
    new.validate_extensions().unwrap();
    let old: RequestRecordDataV22 = serde_json::from_value({
        let mut value = serde_json::to_value(&new).unwrap();
        let fields = value.as_object_mut().unwrap();
        for key in [
            "request_transform_status",
            "response_transform_status",
            "diagnostic_json",
        ] {
            fields.remove(key);
        }
        fields.insert("record_format_version".into(), json!(22));
        value
    })
    .unwrap();
    assert_eq!(old.record_format_version, 22);
    for version in [22, 24] {
        new.record_format_version = version;
        assert_eq!(
            new.validate_extensions(),
            Err(EvidenceV23Error::UnsupportedFormat)
        );
    }
    assert_eq!(old.record_format_version, 22);
}

#[test]
fn incremental_merge_uses_every_semantic_field_and_safe_parameter() {
    use crate::enums::DownstreamProtocol;
    let original = event(1);
    let mut variants = vec![original.clone()];
    let mut changed = original.clone();
    changed.phase = TransformPhase::RequestDecode;
    variants.push(changed);
    let mut changed = original.clone();
    changed.semantic_object = TransformSemanticUnit::Role;
    variants.push(changed);
    let mut changed = original.clone();
    changed.action = TransformEventActionV23::Merge;
    variants.push(changed);
    let mut changed = variants.last().unwrap().clone();
    changed.impact = TransformEventImpactV23::SemanticLoss;
    variants.push(changed);
    let mut changed = original.clone();
    changed.reason_code = TransformReasonCode::SyntheticEnvelope;
    variants.push(changed);
    for parameters in [
        TransformSafeParametersV23 {
            source_protocol: Some(DownstreamProtocol::Openai),
            ..original.parameters.clone()
        },
        TransformSafeParametersV23 {
            target_protocol: Some(DownstreamProtocol::Anthropic),
            ..original.parameters.clone()
        },
        TransformSafeParametersV23 {
            default_max_tokens: Some(2),
            ..original.parameters.clone()
        },
        TransformSafeParametersV23 {
            input_count: Some(1),
            ..original.parameters.clone()
        },
        TransformSafeParametersV23 {
            output_count: Some(1),
            ..original.parameters.clone()
        },
        TransformSafeParametersV23 {
            observed_bytes: Some(1),
            ..original.parameters.clone()
        },
    ] {
        variants.push(TransformEventV23 {
            parameters,
            ..original.clone()
        });
    }
    let mut collector = TransformEventCollectorV23::default();
    for variant in &variants {
        collector.record(variant.clone()).unwrap();
    }
    for variant in &variants {
        collector.record(variant.clone()).unwrap();
    }
    let events = collector.into_events();
    assert_eq!(events.len(), variants.len());
    for (event, mut original) in events.iter().zip(variants) {
        original.occurrence_count = NonZeroU64::new(2).unwrap();
        assert_eq!(event, &original);
    }
}

#[test]
fn incremental_overflow_or_invalid_event_keeps_previously_collected_facts() {
    let mut collector = TransformEventCollectorV23::default();
    let mut large = event(1);
    large.occurrence_count = NonZeroU64::new(u64::MAX).unwrap();
    collector.record(large.clone()).unwrap();
    assert_eq!(
        collector.record(event(1)),
        Err(EvidenceV23Error::EventCountOverflow)
    );
    let mut invalid = event(2);
    invalid.impact = TransformEventImpactV23::SemanticLoss;
    assert_eq!(
        collector.record(invalid),
        Err(EvidenceV23Error::InvalidDiagnostic)
    );
    collector.record(event(2)).unwrap();
    assert_eq!(collector.into_events(), vec![large, event(2)]);
}

fn terminal_input() -> TerminalRecordInputV23 {
    TerminalRecordInputV23 {
        record: root(),
        data: data(),
        tool: None,
        artifacts: vec![],
    }
}

#[test]
fn terminal_v23_freezes_exact_rows_and_shared_core_without_relabeling_history() {
    let input = terminal_input();
    let terminal = TerminalRecordV23::try_new(input.clone()).unwrap();
    assert_eq!(terminal.input(), &input);
    assert_eq!(
        TerminalRecordV23::decode(&terminal.encode().unwrap()).unwrap(),
        terminal
    );
    assert_eq!(
        serde_json::from_str::<Value>(&terminal.detail_json()).unwrap(),
        serde_json::to_value(&input.data.detail_json).unwrap()
    );
    assert_eq!(
        serde_json::from_str::<Value>(&terminal.billing_json()).unwrap(),
        serde_json::to_value(&input.data.billing_json).unwrap()
    );
    let mut old = serde_json::to_value(&input).unwrap();
    old["record"]
        .as_object_mut()
        .unwrap()
        .remove("request_source");
    let sent = old["record"]
        .as_object_mut()
        .unwrap()
        .remove("upstream_request_sent_after_ms")
        .unwrap();
    old["data"]["upstream_request_sent_after_ms"] = sent;
    for field in [
        "request_transform_status",
        "response_transform_status",
        "diagnostic_json",
    ] {
        old["data"].as_object_mut().unwrap().remove(field);
    }
    old["data"]["record_format_version"] = json!(22);
    let historical = TerminalRecordV22::try_new(serde_json::from_value(old).unwrap()).unwrap();
    assert_eq!(historical.input().data.record_format_version, 22);
    assert_eq!(historical.detail_json(), terminal.detail_json());
    assert_eq!(historical.billing_json(), terminal.billing_json());
    assert!(TerminalRecordV23::decode(&historical.encode().unwrap()).is_err());
    assert!(TerminalRecordV22::decode(&terminal.encode().unwrap()).is_err());
}

#[test]
fn terminal_v23_rejects_core_financial_identity_and_send_inconsistencies() {
    let good = terminal_input();
    for mutate in [
        |i: &mut TerminalRecordInputV23| i.data.request_record_id = FactIdV22::try_new(8).unwrap(),
        |i: &mut TerminalRecordInputV23| {
            i.data.wallet_amount_picos = NonnegativeV22::try_new(1).unwrap()
        },
        |i: &mut TerminalRecordInputV23| i.record.upstream_request_sent_after_ms = Some(1),
        |i: &mut TerminalRecordInputV23| i.record.total_duration_ms = -1,
    ] {
        let mut bad = good.clone();
        mutate(&mut bad);
        assert!(matches!(
            TerminalRecordV23::try_new(bad),
            Err(EvidenceV23Error::Core(_))
        ));
    }
    let mut bad = good;
    bad.data.record_format_version = 22;
    assert_eq!(
        TerminalRecordV23::try_new(bad),
        Err(EvidenceV23Error::UnsupportedFormat)
    );
}

#[test]
fn terminal_v23_optional_diagnostic_is_closed_and_does_not_rewrite_shared_json() {
    let mut input = terminal_input();
    let absent = TerminalRecordV23::try_new(input.clone()).unwrap();
    assert!(absent.input().data.diagnostic_json.is_none());
    input.data.request_transform_status = TransformStatusV23::Converted;
    input.data.diagnostic_json = Some(DiagnosticV23 {
        request: DiagnosticSideV23 {
            events: vec![event(1024)],
            unavailable_reason: None,
        },
        response: DiagnosticSideV23::default(),
    });
    let terminal = TerminalRecordV23::try_new(input.clone()).unwrap();
    assert_eq!(
        TerminalRecordV23::decode(&terminal.encode().unwrap()).unwrap(),
        terminal
    );
    assert_eq!(terminal.detail_json(), absent.detail_json());
    assert_eq!(terminal.billing_json(), absent.billing_json());
    let mut positional = serde_json::to_value(&input).unwrap();
    positional["data"]["diagnostic_json"]["request"]["events"][0]["parameters"] = json!([]);
    assert!(TerminalRecordV23::decode(&serde_json::to_vec(&positional).unwrap()).is_err());
    input
        .data
        .diagnostic_json
        .as_mut()
        .unwrap()
        .request
        .events
        .push(event(1024));
    assert_eq!(
        TerminalRecordV23::try_new(input),
        Err(EvidenceV23Error::InvalidDiagnostic)
    );
}

#[test]
fn terminal_v23_reservation_counts_original_string_and_event_capacities() {
    let mut input = terminal_input();
    let mut text = String::with_capacity(8192);
    text.push_str("observed model");
    let text_capacity = text.capacity();
    input.record.requested_model_name = Some(text);
    let mut events = Vec::with_capacity(64);
    events.push(event(1024));
    let event_bytes = events.capacity() * std::mem::size_of::<TransformEventV23>();
    input.data.diagnostic_json = Some(DiagnosticV23 {
        request: DiagnosticSideV23 {
            events,
            unavailable_reason: None,
        },
        response: DiagnosticSideV23::default(),
    });
    let terminal = TerminalRecordV23::try_new(input).unwrap();
    assert!(
        terminal.owned_size_bytes().unwrap()
            >= std::mem::size_of::<TerminalRecordV23>() + text_capacity + event_bytes
    );
    assert!(terminal.owned_size_bytes().unwrap() > terminal.canonical_size_bytes());
}
