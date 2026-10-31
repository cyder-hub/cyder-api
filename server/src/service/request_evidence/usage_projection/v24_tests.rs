use super::*;
use cyder_domain::{
    model::BillingScene,
    request_evidence::v24::*,
    usage::{v2::*, v24::UsageQuantityV24},
};
use cyder_transform::wire_usage::*;

fn identities() -> Vec<UsageComponentIdentity> {
    (1..=3)
        .map(|index| {
            UsageComponentIdentity::new(
                index,
                if index == 1 {
                    UsageComponentRole::Primary
                } else {
                    UsageComponentRole::HostedImageTool
                },
                if index == 1 {
                    BillingScene::Conversation
                } else {
                    BillingScene::HostedImageTool
                },
                10,
                20 + i64::from(index),
                30 + i64::from(index),
                "public",
                "native",
            )
            .unwrap()
        })
        .collect()
}
fn wire() -> WireUsageObservation {
    let mut wire = WireUsageObservation::dispatched(WireUsageProfile::OpenAiConversation);
    for (meter, value) in [
        (WireMeter::ImageInputCount, 0),
        (WireMeter::TokenUncachedInput, 60),
        (WireMeter::TokenCacheRead, 40),
        (WireMeter::TokenOutput, 50),
    ] {
        wire.observe_meter(meter, value, WireEvidenceSource::ProviderReported)
            .unwrap();
    }
    wire.observe_detail(
        WireDetail::ReasoningOutputTokens,
        5,
        WireEvidenceSource::ProviderReported,
    )
    .unwrap();
    wire
}
fn image(identity: UsageComponentIdentity, executed: bool) -> UsageComponentObservation {
    let mut native =
        UsageComponentObservation::new(identity, UsageProducerProfileV2::HostedImageTool).unwrap();
    if executed {
        native.observe_execution();
        native
            .observe_quantity(
                IMAGE_OUTPUT_FINAL,
                1,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
        native
            .observe_image_result(
                ImageResultIdentity::new("provider.output", "actual-result").unwrap(),
                ImageResultClass::Final,
                ImageResultSource::ProviderResponse,
                None,
                true,
                false,
            )
            .unwrap();
    }
    native.observe_terminal();
    native
}
#[test]
fn v24_configured_and_unexecuted_image_tools_do_not_create_rows_or_partial_request_usage() {
    let ids = identities();
    for native in [vec![], vec![image(ids[1].clone(), false)]] {
        let usage =
            project_request_usage_v24(Some(&wire()), WireFinality::Final, &ids, native, true, true)
                .unwrap();
        assert!(usage.tools().is_empty());
        let primary = usage.primary().unwrap();
        assert_eq!(primary.summary().known(UsageQuantityV24::Input), Some(100));
        assert_eq!(primary.summary().known(UsageQuantityV24::Output), Some(50));
        assert_eq!(
            primary.summary().known(UsageQuantityV24::LowerBound),
            Some(150)
        );
        assert_eq!(
            primary.summary().known(UsageQuantityV24::CacheRead),
            Some(40)
        );
        assert!(
            primary
                .summary()
                .flags
                .contains(UsageFlagsV24::SPEED_OUTPUT_COMPLETE)
        );
        assert!(primary.body().usage().iter().any(|q| q.accounting_role
            == Some(cyder_domain::request_evidence::v22::BillingUsageRoleV22::Detail)));
        assert_eq!(usage.status(), Some(UsageStatusV22::FinalComplete));
    }
}
#[test]
fn v24_multiple_actual_image_owners_preserve_identity_and_materialization_without_placeholder_calls()
 {
    let ids = identities();
    let native = ids[1..].iter().cloned().map(|id| image(id, true)).collect();
    let usage =
        project_request_usage_v24(Some(&wire()), WireFinality::Final, &ids, native, true, true)
            .unwrap();
    assert_eq!(usage.tools().len(), 2);
    for (owner, identity) in usage.tools().iter().zip(&ids[1..]) {
        assert_eq!(owner.identity(), identity);
        assert_eq!(
            owner.summary().known(UsageQuantityV24::OutputImages),
            Some(1)
        );
        assert_eq!(owner.body().images().len(), 1);
        assert!(owner.body().images()[0].downstream_materialized);
    }
}
#[test]
fn v24_final_failed_request_keeps_primary_tps_eligibility_and_rejects_foreign_native_identity() {
    let ids = identities();
    let usage = project_request_usage_v24(
        Some(&wire()),
        WireFinality::Final,
        &ids,
        vec![],
        false,
        true,
    )
    .unwrap();
    assert!(
        usage
            .primary()
            .unwrap()
            .summary()
            .flags
            .contains(UsageFlagsV24::SPEED_OUTPUT_COMPLETE)
    );
    let mut foreign = ids[1].clone();
    foreign.model_version_id = 999;
    assert!(
        project_request_usage_v24(
            Some(&wire()),
            WireFinality::Final,
            &ids,
            vec![image(foreign, true)],
            true,
            true
        )
        .is_err()
    );
}
