use cyder_database::request_record::{
    models_list_record_fixture, success_record_fixture, terminal_envelope_fixture,
};
use cyder_domain::{
    request_evidence::{
        DiagnosticCollectorV5, EVIDENCE_ENVELOPE_SCHEMA_VERSION_V16, EvidenceEnvelopeV16,
        EvidenceEnvelopeV16Input,
    },
    usage::{UsageFact, UsageFinality, UsageObservation, UsageProducerProfile},
};

const REQUEST_ID: &str = "5f1cc9e5-12f7-45eb-a020-71a0b742fef5";

fn rebuild(
    base: &EvidenceEnvelopeV16,
    usage_fact: Option<UsageFact>,
    diagnostic_events: Vec<cyder_domain::request_evidence::DiagnosticEventV5>,
) -> Result<EvidenceEnvelopeV16, cyder_domain::request_evidence::EvidenceEnvelopeValidationError> {
    EvidenceEnvelopeV16::try_new(EvidenceEnvelopeV16Input {
        request_record: base.request_record().clone(),
        usage_fact,
        billing_context: base.billing_context().cloned(),
        rating_context: base.rating_context().cloned(),
        initial_cost_fact: base.initial_cost_fact().cloned(),
        usd_initial_capture: base.usd_initial_capture().cloned(),
        terminal_credit: None,
        diagnostic_events,
        artifact_initial_manifests: base.artifact_initial_manifests().to_vec(),
    })
}

#[test]
fn current_v16_canonical_bytes_size_and_digest_are_stable() {
    let record = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let first = terminal_envelope_fixture(record.clone()).unwrap();
    let second = terminal_envelope_fixture(record).unwrap();

    assert_eq!(first.schema_version(), EVIDENCE_ENVELOPE_SCHEMA_VERSION_V16);
    assert_eq!(first.request_id().as_str(), REQUEST_ID);
    assert_eq!(first.canonical_bytes(), second.canonical_bytes());
    assert_eq!(first.canonical_size_bytes(), first.canonical_bytes().len());
    assert_eq!(first.content_sha256(), second.content_sha256());
    assert_eq!(first.content_sha256().len(), 64);
    assert!(
        first
            .canonical_bytes()
            .starts_with(b"{\"schema_version\":16")
    );
}

#[test]
fn current_v15_free_dispatch_retains_frozen_channel_api_and_financial_shape() {
    let envelope =
        terminal_envelope_fixture(success_record_fixture(REQUEST_ID, 1_700_000_000_000)).unwrap();
    let target = envelope.request_record().target().unwrap();
    let selected = target.channel_api.as_ref().unwrap();

    assert_eq!(selected.identity().provider_id(), target.provider.id);
    assert_eq!(selected.identity().model_id(), target.model.id);
    assert!(selected.request_patch().unwrap().executable());
    assert!(selected.provider_credential().is_some());
    assert!(envelope.usage_fact().is_some());
    assert!(envelope.billing_context().is_some());
    assert!(envelope.initial_cost_fact().is_some());
    assert!(envelope.rating_context().is_none());
    assert!(envelope.credit_settlement().is_none());
    assert!(envelope.usd_initial_capture().is_none());
}

#[test]
fn current_v15_diagnostics_are_owned_by_the_same_frozen_request() {
    let record = success_record_fixture(REQUEST_ID, 1_700_000_000_000);
    let diagnostics =
        DiagnosticCollectorV5::full_non_patch_contract_for_record_for_test(&record, "safe.target")
            .into_events();
    let expected_count = diagnostics.len();
    let base = terminal_envelope_fixture(record).unwrap();
    let envelope = rebuild(&base, base.usage_fact().cloned(), diagnostics).unwrap();

    assert_eq!(envelope.diagnostic_events().len(), expected_count);
    assert_eq!(
        envelope.diagnostic_timeline().request_id(),
        envelope.request_id()
    );
    assert!(
        envelope
            .diagnostic_events()
            .windows(2)
            .all(|events| events[0].sequence() < events[1].sequence())
    );
}

#[test]
fn current_v15_rejects_usage_from_a_foreign_wire_profile() {
    let base =
        terminal_envelope_fixture(success_record_fixture(REQUEST_ID, 1_700_000_000_000)).unwrap();
    let foreign = UsageFact::freeze(
        UsageObservation::dispatched(UsageProducerProfile::GeminiGeneration),
        UsageFinality::Final,
    )
    .unwrap()
    .fact;

    assert!(rebuild(&base, Some(foreign), Vec::new()).is_err());
}

#[test]
fn current_v15_non_dispatch_has_no_usage_billing_or_cost_fact() {
    let envelope = terminal_envelope_fixture(models_list_record_fixture(
        "6f1cc9e5-12f7-45eb-a020-71a0b742fef6",
        1_700_000_000_100,
    ))
    .unwrap();

    assert!(envelope.request_record().target().is_none());
    assert!(envelope.usage_fact().is_none());
    assert!(envelope.billing_context().is_none());
    assert!(envelope.initial_cost_fact().is_none());
    assert!(envelope.diagnostic_events().is_empty());
}
