use super::*;
use sha2::{Digest, Sha256};

#[test]
fn v15_and_v2_frozen_bytes_digests_and_financial_facts_remain_readable() {
    let bytes = include_str!("../../envelope/fixtures/channel_metered_v15.json")
        .trim_end()
        .as_bytes();
    let digest = "c21a59194df8169257b15645b75a77b2173706a5b31dd7febf6fd3d487c8b302";
    let history = EvidenceEnvelopeV15::decode(bytes, digest, 32 * 1024).unwrap();
    assert_eq!(history.canonical_bytes(), bytes);
    assert_eq!(history.content_sha256(), digest);
    let value: serde_json::Value = serde_json::from_slice(history.canonical_bytes()).unwrap();
    assert_eq!(value["cost_fact"]["schema_version"], 3);
    assert_eq!(value["cost_fact"]["context"]["schema_version"], 2);
    assert_eq!(value["cost_fact"]["calculated"]["amount_picos"], 5);
    assert_eq!(
        value["usd_initial_capture"]["valuation"]["usd_amount_picos"],
        5
    );
    assert_eq!(value["credit_transaction"]["amount_picos"], -5);
    assert_eq!(
        value["cost_fact"]["input_fingerprint"],
        "28b652be68af97fa3ea1c98a40e246c97176526ecc0370427fd96ed463bae43e"
    );
    assert!(EvidenceEnvelopeV15::decode(bytes, digest, 128).is_err());
    assert!(EvidenceEnvelopeV15::decode(bytes, &"0".repeat(64), 32 * 1024).is_err());

    let record = include_str!("../../record/fixtures/channel_record.json").trim_end();
    assert_eq!(
        format!("{:x}", Sha256::digest(record.as_bytes())),
        "76d1271cef047c27146291f050824eaffe57ffe4d09950723d80280a644948de"
    );
    let payload = include_str!("../../diagnostic/fixtures/channel_timeline_v2.json").trim_end();
    let timeline = DiagnosticTimelineV2::decode(2, payload).unwrap();
    assert_eq!(timeline.canonical_payload(), payload);
    assert_eq!(
        timeline.digest().to_hex(),
        "e5a362591e96b5fcdf9598d9495c16fa2265c61f90601bdbc6473f308ebe7216"
    );
    assert_eq!(timeline.events()[0].event_schema_version(), 4);
    let mut forged: serde_json::Value = serde_json::from_str(payload).unwrap();
    forged["events"][0]["detail"]["detail"]["identity"]["rules_version"] = 2.into();
    let codec = crate::canonical::CanonicalJsonCodec::try_new(
        crate::payload::MAX_DIAGNOSTIC_PAYLOAD_BYTES,
        32,
    )
    .unwrap();
    let forged = codec.encode(&forged).unwrap();
    assert!(
        DiagnosticTimelineV2::decode(2, std::str::from_utf8(forged.as_slice()).unwrap()).is_err()
    );
    assert_eq!(format!("{:x}", Sha256::digest(bytes)), digest);
}
