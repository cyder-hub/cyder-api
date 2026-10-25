use super::*;
use cyder_domain::request_evidence::{TransformSemanticUnit, v23::DiagnosticV23};

fn fact(
    phase: TransformPhase,
    outcome: TransformOutcomeKind,
    action: TransformAction,
    reason_code: TransformReasonCode,
) -> TransformDiagnosticFact {
    TransformDiagnosticFact {
        sequence: 999,
        phase,
        semantic_unit: TransformSemanticUnit::RequestEnvelope,
        outcome,
        action,
        reason_code,
        safe_summary: Some(super::super::TransformSafeSummary {
            bytes: 9999,
            sha256: "not-a-persisted-payload-or-hash".into(),
            top_level_field_count: 3,
            event_count: 100,
        }),
    }
}

#[test]
fn meaningful_defaults_losses_merges_rejections_and_errors_are_collected() {
    use TransformAction as A;
    use TransformEventActionV23 as E;
    use TransformEventImpactV23 as I;
    use TransformOutcomeKind as O;
    use TransformReasonCode as R;
    for (outcome, action, reason, expected_action, expected_impact) in [
        (
            O::Lossless,
            A::Synthesize,
            R::SyntheticAnthropicMaxTokens,
            E::Supplement,
            I::Equivalent,
        ),
        (
            O::Lossless,
            A::Synthesize,
            R::SyntheticEnvelope,
            E::Supplement,
            I::Equivalent,
        ),
        (
            O::Lossless,
            A::Synthesize,
            R::SystemInstructionMerged,
            E::Merge,
            I::Equivalent,
        ),
        (
            O::ControlledLossMinor,
            A::Synthesize,
            R::ConsecutiveRoleMerged,
            E::Merge,
            I::SemanticLoss,
        ),
        (
            O::ControlledLossMinor,
            A::Drop,
            R::UnsupportedTopK,
            E::Drop,
            I::SemanticLoss,
        ),
        (
            O::ControlledLossMajor,
            A::Send,
            R::DeterministicTextDowngrade,
            E::Approximate,
            I::SemanticLoss,
        ),
        (
            O::ExplicitReject,
            A::Reject,
            R::UnsupportedContent,
            E::Reject,
            I::Rejected,
        ),
        (
            O::FatalError,
            A::Terminate,
            R::TargetEncodeFailed,
            E::Error,
            I::Error,
        ),
        (
            O::ObservationDegraded,
            A::PassThrough,
            R::ObservationParseFailed,
            E::ObservationLimit,
            I::ObservationOnly,
        ),
    ] {
        let mut collector = TransformCollectorV23::new(TransformSideV23::Request);
        collector
            .record_fact(
                &fact(TransformPhase::RequestEncode, outcome, action, reason),
                TransformSafeParametersV23::default(),
            )
            .unwrap();
        let collected = collector.finish();
        assert_eq!(collected.status, TransformStatusV23::Unknown, "{reason:?}");
        assert_eq!(collected.diagnostic.events.len(), 1);
        let event = &collected.diagnostic.events[0];
        assert_eq!(
            (event.action, event.impact),
            (expected_action, expected_impact)
        );
        let mut diagnostic = DiagnosticV23 {
            request: collected.diagnostic,
            ..Default::default()
        };
        diagnostic.normalize().unwrap();
    }
}

#[test]
fn routine_mappings_and_frame_correlation_are_not_persisted_or_completion_proof() {
    for (outcome, action, reason) in [
        (
            TransformOutcomeKind::Passthrough,
            TransformAction::PassThrough,
            TransformReasonCode::SameWirePassthrough,
        ),
        (
            TransformOutcomeKind::Lossless,
            TransformAction::Send,
            TransformReasonCode::LosslessConversion,
        ),
        (
            TransformOutcomeKind::Lossless,
            TransformAction::Synthesize,
            TransformReasonCode::SyntheticCorrelationId,
        ),
        (
            TransformOutcomeKind::Lossless,
            TransformAction::Synthesize,
            TransformReasonCode::SyntheticIndex,
        ),
    ] {
        let mut collector = TransformCollectorV23::new(TransformSideV23::Response);
        for _ in 0..1000 {
            collector
                .record_fact(
                    &fact(TransformPhase::StreamEncode, outcome, action, reason),
                    TransformSafeParametersV23::default(),
                )
                .unwrap();
        }
        let collected = collector.finish();
        assert_eq!(collected.status, TransformStatusV23::Unknown);
        assert!(collected.diagnostic.events.is_empty());
    }
}

#[test]
fn empty_events_do_not_choose_status_and_explicit_runtime_facts_choose_all_seven() {
    use TransformRunFactV23 as F;
    use TransformStatusV23 as S;
    for (facts, expected) in [
        (vec![], S::Unknown),
        (vec![F::NotExecuted], S::NotExecuted),
        (vec![F::Entered], S::Unknown),
        (vec![F::Entered, F::Interrupted], S::Unknown),
        (vec![F::PassthroughCompleted], S::Passthrough),
        (vec![F::ConversionCompleted], S::Converted),
        (vec![F::SemanticLoss], S::Lossy),
        (vec![F::Rejected], S::Rejected),
        (vec![F::Error], S::Error),
        (vec![F::NotExecuted, F::Entered], S::Unknown),
    ] {
        let mut collector = TransformCollectorV23::new(TransformSideV23::Request);
        for fact in facts {
            collector.record_run_fact(fact);
        }
        let collected = collector.finish();
        assert_eq!(collected.status, expected);
        assert!(collected.diagnostic.events.is_empty());
    }
}

#[test]
fn interruption_observation_failure_and_not_executed_cannot_erase_reliable_status() {
    use TransformRunFactV23 as F;
    for (reliable, expected) in [
        (F::PassthroughCompleted, TransformStatusV23::Passthrough),
        (F::ConversionCompleted, TransformStatusV23::Converted),
        (F::SemanticLoss, TransformStatusV23::Lossy),
        (F::Rejected, TransformStatusV23::Rejected),
        (F::Error, TransformStatusV23::Error),
    ] {
        let mut collector = TransformCollectorV23::new(TransformSideV23::Response);
        collector.record_run_fact(reliable);
        collector
            .record_fact(
                &fact(
                    TransformPhase::ResponseObserve,
                    TransformOutcomeKind::ObservationDegraded,
                    TransformAction::PassThrough,
                    TransformReasonCode::ObservationParseFailed,
                ),
                TransformSafeParametersV23::default(),
            )
            .unwrap();
        collector.record_run_fact(F::Interrupted);
        collector.record_run_fact(F::NotExecuted);
        collector.mark_unavailable(DiagnosticUnavailableReasonV23::EncodingFailed);
        let collected = collector.finish();
        assert_eq!(collected.status, expected);
        assert_eq!(
            collected.diagnostic.unavailable_reason,
            Some(DiagnosticUnavailableReasonV23::ObservationFailed)
        );
        assert_eq!(
            collected.diagnostic.events[0].impact,
            TransformEventImpactV23::ObservationOnly
        );
    }
}

#[test]
fn known_loss_survives_completion_and_first_actual_termination_is_sticky() {
    use TransformRunFactV23 as F;
    let mut collector = TransformCollectorV23::new(TransformSideV23::Response);
    collector.record_run_fact(F::SemanticLoss);
    for later in [
        F::ConversionCompleted,
        F::PassthroughCompleted,
        F::Entered,
        F::Interrupted,
    ] {
        collector.record_run_fact(later);
        assert_eq!(collector.status(), TransformStatusV23::Lossy);
    }
    for (first, expected) in [
        (F::Rejected, TransformStatusV23::Rejected),
        (F::Error, TransformStatusV23::Error),
    ] {
        let mut collector = collector.clone();
        collector.record_run_fact(first);
        for later in [
            F::Rejected,
            F::Error,
            F::SemanticLoss,
            F::ConversionCompleted,
            F::PassthroughCompleted,
            F::NotExecuted,
            F::Interrupted,
        ] {
            collector.record_run_fact(later);
            assert_eq!(collector.status(), expected);
        }
    }
}

#[test]
fn every_actual_phase_belongs_to_exactly_one_side_and_collection_failure_is_local() {
    for phase in [
        TransformPhase::RequestDecode,
        TransformPhase::RequestEncode,
        TransformPhase::ResponseObserve,
        TransformPhase::ResponseDecode,
        TransformPhase::ResponseEncode,
        TransformPhase::StreamDecode,
        TransformPhase::StreamEncode,
    ] {
        let is_request = matches!(
            phase,
            TransformPhase::RequestDecode | TransformPhase::RequestEncode
        );
        for side in [TransformSideV23::Request, TransformSideV23::Response] {
            let mut collector = TransformCollectorV23::new(side);
            collector.record_run_fact(TransformRunFactV23::PassthroughCompleted);
            let result = collector.record_fact(
                &fact(
                    phase,
                    TransformOutcomeKind::FatalError,
                    TransformAction::Terminate,
                    TransformReasonCode::SourceDecodeFailed,
                ),
                TransformSafeParametersV23::default(),
            );
            let collected = collector.finish();
            if is_request == (side == TransformSideV23::Request) {
                result.unwrap();
                assert_eq!(collected.status, TransformStatusV23::Passthrough);
                assert_eq!(collected.diagnostic.events.len(), 1);
            } else {
                assert_eq!(result, Err(EvidenceV23Error::WrongSide));
                assert_eq!(collected.status, TransformStatusV23::Passthrough);
                assert!(collected.diagnostic.events.is_empty());
                assert_eq!(
                    collected.diagnostic.unavailable_reason,
                    Some(DiagnosticUnavailableReasonV23::CollectionFailed)
                );
            }
        }
    }
}

#[test]
fn defaults_with_distinct_parameters_exceed_old_caps_and_repeated_frames_merge_online() {
    let mut collector = TransformCollectorV23::new(TransformSideV23::Request);
    let default = fact(
        TransformPhase::RequestEncode,
        TransformOutcomeKind::Lossless,
        TransformAction::Synthesize,
        TransformReasonCode::SyntheticAnthropicMaxTokens,
    );
    for tokens in 1..=256 {
        collector
            .record_fact(
                &default,
                TransformSafeParametersV23 {
                    default_max_tokens: Some(tokens),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    for _ in 0..1000 {
        collector
            .record_fact(
                &default,
                TransformSafeParametersV23 {
                    default_max_tokens: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    collector.record_run_fact(TransformRunFactV23::ConversionCompleted);
    let collected = collector.finish();
    assert_eq!(collected.status, TransformStatusV23::Converted);
    assert_eq!(collected.diagnostic.events.len(), 256);
    assert_eq!(collected.diagnostic.events[0].occurrence_count.get(), 1001);
    for (i, event) in collected.diagnostic.events.iter().enumerate() {
        assert_eq!(event.parameters.default_max_tokens, Some(i as u32 + 1));
    }
    let value = serde_json::to_value(&collected.diagnostic).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 1);
    let event = value["events"][0].as_object().unwrap();
    assert_eq!(event.len(), 7);
    assert!(
        !serde_json::to_string(&value)
            .unwrap()
            .contains("not-a-persisted-payload-or-hash")
    );
    assert!(!event.contains_key("sequence"));
    assert!(!event.contains_key("safe_summary"));
    let diagnostic = DiagnosticV23 {
        request: collected.diagnostic,
        ..Default::default()
    };
    let bytes = serde_json::to_vec(&diagnostic).unwrap();
    assert_eq!(DiagnosticV23::decode(&bytes).unwrap(), diagnostic);
}

#[test]
fn simultaneous_sides_keep_request_loss_and_response_failure_independent() {
    let mut request = TransformCollectorV23::new(TransformSideV23::Request);
    let mut response = TransformCollectorV23::new(TransformSideV23::Response);
    request.record_run_fact(TransformRunFactV23::SemanticLoss);
    request.record_run_fact(TransformRunFactV23::ConversionCompleted);
    response.record_run_fact(TransformRunFactV23::NotExecuted);
    assert_eq!(response.status(), TransformStatusV23::NotExecuted);
    response.record_run_fact(TransformRunFactV23::Entered);
    response.record_run_fact(TransformRunFactV23::Error);
    response
        .record_fact(
            &fact(
                TransformPhase::StreamDecode,
                TransformOutcomeKind::FatalError,
                TransformAction::Terminate,
                TransformReasonCode::SourceDecodeFailed,
            ),
            TransformSafeParametersV23::default(),
        )
        .unwrap();
    request.mark_unavailable(DiagnosticUnavailableReasonV23::CollectionFailed);
    assert_eq!(request.finish().status, TransformStatusV23::Lossy);
    assert_eq!(response.finish().status, TransformStatusV23::Error);
}

#[test]
fn old_fatal_severity_cannot_turn_upstream_failure_into_a_transform_failure() {
    let mut collector = TransformCollectorV23::new(TransformSideV23::Response);
    collector.record_run_fact(TransformRunFactV23::PassthroughCompleted);
    collector
        .record_fact(
            &fact(
                TransformPhase::ResponseObserve,
                TransformOutcomeKind::FatalError,
                TransformAction::Terminate,
                TransformReasonCode::UpstreamApplicationFailed,
            ),
            TransformSafeParametersV23::default(),
        )
        .unwrap();
    collector.record_run_fact(TransformRunFactV23::Interrupted);
    collector.mark_unavailable(DiagnosticUnavailableReasonV23::CollectionFailed);
    assert_eq!(collector.finish().status, TransformStatusV23::Passthrough);
}
