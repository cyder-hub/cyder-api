use super::*;
use cyder_domain::request_evidence::TransformSemanticUnit;
use cyder_domain::request_evidence::facts::{
    Diagnostic, DiagnosticUnavailableReason, TransformEventError,
};
use cyder_domain::request_evidence::facts::{
    TransformEventAction, TransformEventImpact, TransformSafeParameters, TransformStatus,
};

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
    use TransformEventAction as E;
    use TransformEventImpact as I;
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
        let mut collector = TransformCollector::new(TransformSide::Request);
        collector
            .record_fact(
                &fact(TransformPhase::RequestEncode, outcome, action, reason),
                TransformSafeParameters::default(),
            )
            .unwrap();
        let collected = collector.finish();
        assert_eq!(collected.status, TransformStatus::Unknown, "{reason:?}");
        assert_eq!(collected.diagnostic.events.len(), 1);
        let event = &collected.diagnostic.events[0];
        assert_eq!(
            (event.action, event.impact),
            (expected_action, expected_impact)
        );
        let mut diagnostic = Diagnostic {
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
        let mut collector = TransformCollector::new(TransformSide::Response);
        for _ in 0..1000 {
            collector
                .record_fact(
                    &fact(TransformPhase::StreamEncode, outcome, action, reason),
                    TransformSafeParameters::default(),
                )
                .unwrap();
        }
        let collected = collector.finish();
        assert_eq!(collected.status, TransformStatus::Unknown);
        assert!(collected.diagnostic.events.is_empty());
    }
}

#[test]
fn empty_events_do_not_choose_status_and_explicit_runtime_facts_choose_all_seven() {
    use TransformRunFact as F;
    use TransformStatus as S;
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
        let mut collector = TransformCollector::new(TransformSide::Request);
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
    use TransformRunFact as F;
    for (reliable, expected) in [
        (F::PassthroughCompleted, TransformStatus::Passthrough),
        (F::ConversionCompleted, TransformStatus::Converted),
        (F::SemanticLoss, TransformStatus::Lossy),
        (F::Rejected, TransformStatus::Rejected),
        (F::Error, TransformStatus::Error),
    ] {
        let mut collector = TransformCollector::new(TransformSide::Response);
        collector.record_run_fact(reliable);
        collector
            .record_fact(
                &fact(
                    TransformPhase::ResponseObserve,
                    TransformOutcomeKind::ObservationDegraded,
                    TransformAction::PassThrough,
                    TransformReasonCode::ObservationParseFailed,
                ),
                TransformSafeParameters::default(),
            )
            .unwrap();
        collector.record_run_fact(F::Interrupted);
        collector.record_run_fact(F::NotExecuted);
        collector.mark_unavailable(DiagnosticUnavailableReason::CollectionFailed);
        let collected = collector.finish();
        assert_eq!(collected.status, expected);
        assert_eq!(
            collected.diagnostic.unavailable_reason,
            Some(DiagnosticUnavailableReason::ObservationFailed)
        );
        assert_eq!(
            collected.diagnostic.events[0].impact,
            TransformEventImpact::ObservationOnly
        );
    }
}

#[test]
fn known_loss_survives_completion_and_first_actual_termination_is_sticky() {
    use TransformRunFact as F;
    let mut collector = TransformCollector::new(TransformSide::Response);
    collector.record_run_fact(F::SemanticLoss);
    for later in [
        F::ConversionCompleted,
        F::PassthroughCompleted,
        F::Entered,
        F::Interrupted,
    ] {
        collector.record_run_fact(later);
        assert_eq!(collector.status(), TransformStatus::Lossy);
    }
    for (first, expected) in [
        (F::Rejected, TransformStatus::Rejected),
        (F::Error, TransformStatus::Error),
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
        for side in [TransformSide::Request, TransformSide::Response] {
            let mut collector = TransformCollector::new(side);
            collector.record_run_fact(TransformRunFact::PassthroughCompleted);
            let result = collector.record_fact(
                &fact(
                    phase,
                    TransformOutcomeKind::FatalError,
                    TransformAction::Terminate,
                    TransformReasonCode::SourceDecodeFailed,
                ),
                TransformSafeParameters::default(),
            );
            let collected = collector.finish();
            if is_request == (side == TransformSide::Request) {
                result.unwrap();
                assert_eq!(collected.status, TransformStatus::Passthrough);
                assert_eq!(collected.diagnostic.events.len(), 1);
            } else {
                assert_eq!(result, Err(TransformEventError::WrongSide));
                assert_eq!(collected.status, TransformStatus::Passthrough);
                assert!(collected.diagnostic.events.is_empty());
                assert_eq!(
                    collected.diagnostic.unavailable_reason,
                    Some(DiagnosticUnavailableReason::CollectionFailed)
                );
            }
        }
    }
}

#[test]
fn defaults_with_distinct_parameters_exceed_old_caps_and_repeated_frames_merge_online() {
    let mut collector = TransformCollector::new(TransformSide::Request);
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
                TransformSafeParameters {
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
                TransformSafeParameters {
                    default_max_tokens: Some(1),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    collector.record_run_fact(TransformRunFact::ConversionCompleted);
    let collected = collector.finish();
    assert_eq!(collected.status, TransformStatus::Converted);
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
    let diagnostic = Diagnostic {
        request: collected.diagnostic,
        ..Default::default()
    };
    let bytes = serde_json::to_vec(&diagnostic).unwrap();
    assert_eq!(Diagnostic::decode(&bytes).unwrap(), diagnostic);
}

#[test]
fn simultaneous_sides_keep_request_loss_and_response_failure_independent() {
    let mut request = TransformCollector::new(TransformSide::Request);
    let mut response = TransformCollector::new(TransformSide::Response);
    request.record_run_fact(TransformRunFact::SemanticLoss);
    request.record_run_fact(TransformRunFact::ConversionCompleted);
    response.record_run_fact(TransformRunFact::NotExecuted);
    assert_eq!(response.status(), TransformStatus::NotExecuted);
    response.record_run_fact(TransformRunFact::Entered);
    response.record_run_fact(TransformRunFact::Error);
    response
        .record_fact(
            &fact(
                TransformPhase::StreamDecode,
                TransformOutcomeKind::FatalError,
                TransformAction::Terminate,
                TransformReasonCode::SourceDecodeFailed,
            ),
            TransformSafeParameters::default(),
        )
        .unwrap();
    request.mark_unavailable(DiagnosticUnavailableReason::CollectionFailed);
    assert_eq!(request.finish().status, TransformStatus::Lossy);
    assert_eq!(response.finish().status, TransformStatus::Error);
}

#[test]
fn old_fatal_severity_cannot_turn_upstream_failure_into_a_transform_failure() {
    let mut collector = TransformCollector::new(TransformSide::Response);
    collector.record_run_fact(TransformRunFact::PassthroughCompleted);
    collector
        .record_fact(
            &fact(
                TransformPhase::ResponseObserve,
                TransformOutcomeKind::FatalError,
                TransformAction::Terminate,
                TransformReasonCode::UpstreamApplicationFailed,
            ),
            TransformSafeParameters::default(),
        )
        .unwrap();
    collector.record_run_fact(TransformRunFact::Interrupted);
    collector.mark_unavailable(DiagnosticUnavailableReason::CollectionFailed);
    assert_eq!(collector.finish().status, TransformStatus::Passthrough);
}
