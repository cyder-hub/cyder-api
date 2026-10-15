//! A real V19/Cost V6/Settlement V3 source receipt. The candidate migration
//! treats its original bytes as opaque retained history.

use cyder_database::{
    TestDatabase,
    catalog_v2::accounting_historical::SourceAccountingRepository as CatalogV2Repository,
    terminal_v18::TerminalRequestInputV18,
    terminal_v19::{
        BillingProfileSnapshotV17, TerminalPersistOutcomeV19, TerminalRequestInputV19,
        TerminalStoreV19,
    },
};
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        rating::{
            v5::ComponentBillingContextV4,
            v6::{
                ComponentRatingContextV5, FrozenAccountingProfileV1, FrozenComponentPricingV1,
                FrozenValuationPrice, RatingContextV5, rate_cost_fact_v6,
            },
        },
    },
    credit::{
        AccountCurrency,
        settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
    },
    model::accounting_historical::VersionedModelAccountingProfile,
    request_evidence::{
        RequestRecordId,
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
    },
};

pub fn input(
    source: &TerminalRequestInputV18,
    profile: &VersionedModelAccountingProfile,
    record_id: i64,
) -> TerminalRequestInputV19 {
    let mode = profile.current.accounting_mode;
    assert_eq!(mode, AccountingMode::WalletAndCost);
    let old = source.envelope.rating_context().unwrap();
    let component = &old.components()[0];
    let ComponentBillingContextV4::Metered {
        rate_card: Some(card),
        adjustment,
    } = &component.billing
    else {
        panic!("scheduled sample has a real card")
    };
    let mut record = source.envelope.request_record().clone();
    record.request_id =
        RequestRecordId::parse(&format!("00000000-0000-0000-0000-{record_id:012}")).unwrap();
    let rating = RatingContextV5::try_new(
        record.request_id.as_str(),
        old.pricing_at(),
        Some(old.account_currency().clone()),
        vec![ComponentRatingContextV5 {
            identity: component.identity.clone(),
            profile: FrozenAccountingProfileV1 {
                profile_id: profile.root.id,
                profile_version_id: profile.current.id,
                model_id: profile.root.model_id,
                scene: profile.root.scene,
                accounting_mode: mode,
                rate_card_id: profile.current.rate_card_id,
            },
            pricing: FrozenComponentPricingV1::Ready(FrozenValuationPrice {
                rate_card: card.clone(),
                adjustment: adjustment.clone(),
                dispatch_price_issues: vec![],
            }),
            wallet_fx: component.fx.clone(),
        }],
    )
    .unwrap();
    let usage = source.envelope.usage_fact().clone();
    let cost = rate_cost_fact_v6(&usage, &rating).unwrap();
    let settlement = TerminalCreditSettlementDraftV3::from_cost_fact(
        &cost,
        &rating,
        Some(CreditSettlementAccountV3 {
            api_key_id: 50,
            credit_account_id: 70,
            account_currency: AccountCurrency::Usd,
        }),
    )
    .unwrap();
    let envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: usage,
        rating_context: Some(rating),
        cost_fact: Some(cost),
        terminal_credit: settlement,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    TerminalRequestInputV19 {
        record_id,
        billing_profiles: vec![BillingProfileSnapshotV17 {
            component_id: component.identity.component_id,
            profile_id: profile.root.id,
            profile_version_id: profile.current.id,
        }],
        envelope,
        api_key_version_id: source.api_key_version_id.clone(),
        api_key_credential_id: source.api_key_credential_id.clone(),
        client_request_id: source.client_request_id.clone(),
        client_ip: source.client_ip.clone(),
        logical_model_id: source.logical_model_id.clone(),
        logical_model_version_id: source.logical_model_version_id.clone(),
        requested_model_name: source.requested_model_name.clone(),
        base_requested_model_name: source.base_requested_model_name.clone(),
        resolved_patch_suffix: source.resolved_patch_suffix.clone(),
        requested_model_namespace: source.requested_model_namespace.clone(),
        requested_model_variant: source.requested_model_variant.clone(),
        visibility: source.visibility.clone(),
        upstream_outcome: source.upstream_outcome.clone(),
        actual_response_mode: source.actual_response_mode.clone(),
        error_code: source.error_code.clone(),
        received_at: source.received_at.clone(),
        persisted_at: source.persisted_at.clone(),
        total_duration_ms: source.total_duration_ms.clone(),
        upstream_request_sent_after_ms: source.upstream_request_sent_after_ms.clone(),
        first_response_body_after_ms: source.first_response_body_after_ms.clone(),
        first_token_after_ms: source.first_token_after_ms.clone(),
        upstream_request_sent_at: source.upstream_request_sent_at.clone(),
        upstream_response_headers_after_ms: source.upstream_response_headers_after_ms.clone(),
        upstream_first_body_chunk_after_ms: source.upstream_first_body_chunk_after_ms.clone(),
        max_upstream_response_idle_ms: source.max_upstream_response_idle_ms.clone(),
        downstream_route_id: source.downstream_route_id.clone(),
        upstream_http_status: source.upstream_http_status.clone(),
        downstream_http_status: source.downstream_http_status.clone(),
        error_http_status: source.error_http_status.clone(),
        timeout_phase: source.timeout_phase.clone(),
        retry_after_seconds: source.retry_after_seconds.clone(),
        error_summary: source.error_summary.clone(),
        error_summary_truncated: source.error_summary_truncated.clone(),
        error_summary_original_bytes: source.error_summary_original_bytes.clone(),
        channel: source.channel.clone(),
        diagnostic_context: source.diagnostic_context.clone(),
    }
}

pub async fn mixed_input(
    database: &TestDatabase,
    mixed_source: &TerminalRequestInputV18,
    scheduled_source: &TerminalRequestInputV18,
    record_id: i64,
) -> TerminalRequestInputV19 {
    let scheduled_profile = CatalogV2Repository::get_accounting_profile(database, 42)
        .await
        .unwrap();
    let mut result = input(scheduled_source, &scheduled_profile, record_id);
    let old = mixed_source.envelope.rating_context().unwrap();
    let mut record = mixed_source.envelope.request_record().clone();
    record.request_id =
        RequestRecordId::parse(&format!("00000000-0000-0000-0000-{record_id:012}")).unwrap();
    let mut components = Vec::new();
    let mut billing_profiles = Vec::new();
    for (component, profile_row) in old.components().iter().zip(&mixed_source.billing_profiles) {
        assert_eq!(component.identity.component_id, profile_row.component_id);
        let (version_id, card_id) = match profile_row.profile_id {
            30 => (8002, 100),
            40 => (8003, 600),
            _ => panic!("unexpected mixed fixture profile"),
        };
        let ComponentBillingContextV4::Metered {
            rate_card: Some(card),
            adjustment,
        } = &component.billing
        else {
            panic!("mixed source must have metered components")
        };
        components.push(ComponentRatingContextV5 {
            identity: component.identity.clone(),
            profile: FrozenAccountingProfileV1 {
                profile_id: profile_row.profile_id,
                profile_version_id: version_id,
                model_id: component.identity.model_id,
                scene: component.identity.scene,
                accounting_mode: AccountingMode::WalletAndCost,
                rate_card_id: Some(card_id),
            },
            pricing: FrozenComponentPricingV1::Ready(FrozenValuationPrice {
                rate_card: card.clone(),
                adjustment: adjustment.clone(),
                dispatch_price_issues: vec![],
            }),
            wallet_fx: component.fx.clone(),
        });
        billing_profiles.push(BillingProfileSnapshotV17 {
            component_id: component.identity.component_id,
            profile_id: profile_row.profile_id,
            profile_version_id: version_id,
        });
    }
    let rating = RatingContextV5::try_new(
        record.request_id.as_str(),
        old.pricing_at(),
        Some(old.account_currency().clone()),
        components,
    )
    .unwrap();
    let usage = mixed_source.envelope.usage_fact().clone();
    let cost = rate_cost_fact_v6(&usage, &rating).unwrap();
    let settlement = TerminalCreditSettlementDraftV3::from_cost_fact(
        &cost,
        &rating,
        Some(CreditSettlementAccountV3 {
            api_key_id: record.api_key_id,
            credit_account_id: 70,
            account_currency: AccountCurrency::Usd,
        }),
    )
    .unwrap();
    result.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: usage,
        rating_context: Some(rating),
        cost_fact: Some(cost),
        terminal_credit: settlement,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    result.billing_profiles = billing_profiles;
    result.channel = mixed_source.channel.clone();
    result.requested_model_name = mixed_source.requested_model_name.clone();
    result.base_requested_model_name = mixed_source.base_requested_model_name.clone();
    result.resolved_patch_suffix = mixed_source.resolved_patch_suffix.clone();
    result.received_at = mixed_source.received_at;
    result.persisted_at = mixed_source.persisted_at;
    result.total_duration_ms = mixed_source.total_duration_ms;
    result.upstream_request_sent_after_ms = mixed_source.upstream_request_sent_after_ms;
    result.first_response_body_after_ms = mixed_source.first_response_body_after_ms;
    result.first_token_after_ms = mixed_source.first_token_after_ms;
    result.upstream_request_sent_at = mixed_source.upstream_request_sent_at;
    result.upstream_response_headers_after_ms = mixed_source.upstream_response_headers_after_ms;
    result.upstream_first_body_chunk_after_ms = mixed_source.upstream_first_body_chunk_after_ms;
    result.max_upstream_response_idle_ms = mixed_source.max_upstream_response_idle_ms;
    result
}

pub async fn seed(
    database: &TestDatabase,
    sources: &[TerminalRequestInputV18],
) -> TerminalRequestInputV19 {
    database.execute_batch("BEGIN; INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(8001,42,22,2,'WALLET_AND_COST',400,2); UPDATE model_billing_profile SET current_version_id=8001,revision=revision+1,updated_at=2 WHERE id=42; COMMIT;").await.unwrap();
    let profile = CatalogV2Repository::get_accounting_profile(database, 42)
        .await
        .unwrap();
    let source = sources
        .iter()
        .find(|source| source.record_id == 1004)
        .unwrap();
    let receipt = input(source, &profile, 2001);
    assert_eq!(
        TerminalStoreV19::persist(database, receipt.clone())
            .await
            .unwrap(),
        TerminalPersistOutcomeV19::Inserted
    );
    assert_eq!(
        TerminalStoreV19::persist(database, receipt.clone())
            .await
            .unwrap(),
        TerminalPersistOutcomeV19::Existing
    );
    receipt
}
