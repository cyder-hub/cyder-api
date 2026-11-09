use super::*;
use crate::request_evidence::{TransformPhase, TransformReasonCode, TransformSemanticUnit};
use serde_json::json;
use std::num::NonZeroU64;
fn event(tokens: u32) -> TransformEvent {
    TransformEvent {
        phase: TransformPhase::RequestEncode,
        semantic_object: TransformSemanticUnit::RequestEnvelope,
        action: TransformEventAction::Supplement,
        reason_code: TransformReasonCode::SyntheticAnthropicMaxTokens,
        impact: TransformEventImpact::Equivalent,
        occurrence_count: NonZeroU64::new(1).unwrap(),
        parameters: TransformSafeParameters {
            default_max_tokens: Some(tokens),
            ..Default::default()
        },
    }
}

#[test]
fn source_and_seven_independent_status_codes_are_closed() {
    for source in [RequestSource::Standard, RequestSource::AdminDiagnostic] {
        assert_eq!(serde_json::to_value(source).unwrap(), source.as_str());
    }
    assert_eq!(RequestSource::default(), RequestSource::Standard);
    let codes: Vec<_> = TransformStatus::ALL.iter().map(|s| s.as_str()).collect();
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
    for status in TransformStatus::ALL {
        let encoded = serde_json::to_vec(&status).unwrap();
        assert_eq!(
            serde_json::from_slice::<TransformStatus>(&encoded).unwrap(),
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
        assert!(serde_json::from_str::<TransformStatus>(raw).is_err());
    }
    assert!(serde_json::from_str::<RequestSource>("\"ARBITRARY_CLIENT_SOURCE\"").is_err());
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
    changed.action = TransformEventAction::Merge;
    variants.push(changed);
    let mut changed = variants.last().unwrap().clone();
    changed.impact = TransformEventImpact::SemanticLoss;
    variants.push(changed);
    let mut changed = original.clone();
    changed.reason_code = TransformReasonCode::SyntheticEnvelope;
    variants.push(changed);
    for parameters in [
        TransformSafeParameters {
            source_protocol: Some(DownstreamProtocol::Openai),
            ..original.parameters.clone()
        },
        TransformSafeParameters {
            target_protocol: Some(DownstreamProtocol::Anthropic),
            ..original.parameters.clone()
        },
        TransformSafeParameters {
            default_max_tokens: Some(2),
            ..original.parameters.clone()
        },
        TransformSafeParameters {
            input_count: Some(1),
            ..original.parameters.clone()
        },
        TransformSafeParameters {
            output_count: Some(1),
            ..original.parameters.clone()
        },
        TransformSafeParameters {
            observed_bytes: Some(1),
            ..original.parameters.clone()
        },
    ] {
        variants.push(TransformEvent {
            parameters,
            ..original.clone()
        });
    }
    let mut collector = TransformEventCollector::default();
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
    let mut collector = TransformEventCollector::default();
    let mut large = event(1);
    large.occurrence_count = NonZeroU64::new(u64::MAX).unwrap();
    collector.record(large.clone()).unwrap();
    assert_eq!(
        collector.record(event(1)),
        Err(crate::request_evidence::facts::TransformEventError::EventCountOverflow)
    );
    let mut invalid = event(2);
    invalid.impact = TransformEventImpact::SemanticLoss;
    assert_eq!(
        collector.record(invalid),
        Err(crate::request_evidence::facts::TransformEventError::InvalidDiagnostic)
    );
    collector.record(event(2)).unwrap();
    assert_eq!(collector.into_events(), vec![large, event(2)]);
}

#[test]
fn diagnostic_decode_rejects_duplicate_keys_positional_objects_arbitrary_values_and_parent_fields()
{
    let value = json!({"request":{"events":[event(1024)]},"response":{"events":[]}});
    assert!(Diagnostic::decode(&serde_json::to_vec(&value).unwrap()).is_ok());
    for name in ["prompt", "tool_arguments", "image", "secret", "raw_value"] {
        let mut invalid = value.clone();
        invalid["request"]["events"][0]["parameters"][name] = json!("sensitive-body");
        assert!(
            Diagnostic::decode(&serde_json::to_vec(&invalid).unwrap()).is_err(),
            "{name}"
        );
    }
    for name in [
        "unexpected_record_field",
        "request_id",
        "request_transform_status",
        "response_transform_status",
    ] {
        let mut invalid = value.clone();
        invalid[name] = json!("unwanted-parent-copy");
        assert!(
            Diagnostic::decode(&serde_json::to_vec(&invalid).unwrap()).is_err(),
            "{name}"
        );
    }
    for raw in [
        r#"{"request":{"events":[]},"request":{"events":[]},"response":{"events":[]}}"#,
        r#"{"request":[[],null],"response":{"events":[]}}"#,
        r#"[]"#,
    ] {
        assert!(Diagnostic::decode(raw.as_bytes()).is_err());
    }
    let mut invalid = value;
    invalid["request"]["events"][0]["occurrence_count"] = json!(0);
    assert!(Diagnostic::decode(&serde_json::to_vec(&invalid).unwrap()).is_err());
}

#[test]
fn diagnostics_merge_without_an_event_cap_and_keep_reserved_terminal_capacity() {
    let mut events = Vec::with_capacity(1024);
    events.extend((1..=257).map(event));
    events.push(event(1));
    let mut diagnostic = Diagnostic {
        request: DiagnosticSide {
            events,
            unavailable_reason: Some(DiagnosticUnavailableReason::ObservationFailed),
        },
        response: DiagnosticSide::default(),
    };
    diagnostic.normalize().unwrap();
    assert_eq!(diagnostic.request.events.len(), 257);
    assert_eq!(diagnostic.request.events[0].occurrence_count.get(), 2);
    assert_eq!(
        diagnostic.request.events[256].parameters.default_max_tokens,
        Some(257)
    );
    assert_eq!(
        diagnostic.request.unavailable_reason,
        Some(DiagnosticUnavailableReason::ObservationFailed)
    );
    assert_eq!(
        Diagnostic::decode(&serde_json::to_vec(&diagnostic).unwrap()).unwrap(),
        diagnostic
    );
    diagnostic.request.events.reserve(4096);
    let capacity_bytes =
        diagnostic.request.events.capacity() * std::mem::size_of::<TransformEvent>();
    let mut input = super::tests::unsent();
    input.data.diagnostic_json = Some(diagnostic);
    let terminal = TerminalRecord::try_new(input).unwrap();
    assert!(
        terminal.owned_size_bytes().unwrap()
            >= std::mem::size_of::<TerminalRecord>() + capacity_bytes
    );
    assert_eq!(
        terminal.input().data.request_transform_status,
        TransformStatus::NotExecuted
    );
    assert_eq!(
        terminal.input().data.response_transform_status,
        TransformStatus::NotExecuted
    );
}
