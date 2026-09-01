use cyder_domain::request_evidence::{
    ArtifactContentEncodingV4, ArtifactContentTypeV4, ArtifactFailureCodeV4,
    ArtifactInitialManifestV4, ArtifactKindV4, ArtifactObjectKeyV1, ArtifactObjectStateV4,
    CompleteArtifactManifestInputV4, DiagnosticCollectorV3, ErrorFacts,
    FailedArtifactManifestInputV4, MAX_DIAGNOSTIC_EVENTS_V3, RequestRecord, RequestRecordId,
    TerminalOutcome,
};
use std::sync::Arc;

use futures::future::join_all;

use super::*;
use super::{
    error::{classify_diesel_error, outcome_for_receipt},
    persist::{DiagnosticDetailTable, PersistEnvelopeFailpoint},
    query::{CursorCodecError, KeysetCursor, decode_cursor, encode_cursor, filters_fingerprint},
};
use {
    crate::{
        TestDatabase,
        api_key::CreateApiKeyPayload,
        api_key_rollup::ApiKeyRollupRepository,
        cost_fact::CostFactRepository,
        credit_account::{CREDIT_PROJECTION_AUDIT_QUERY_COUNT, CreditAccountRepository},
        reported_cost_evidence::ReportedCostEvidenceRepository,
    },
    cyder_domain::cost::{
        rate_card::{
            CurrencyCode, PriceBandCandidate, PriceItemCandidate, RateCardConfigCandidate,
        },
        rating::{
            RateCardBindingSnapshot, RateCardVersionSnapshot, RatingContextSnapshot,
            RatingContextState, RatingEngineInput, RatingRequestOutcome, ReportedCostEvidence,
            ReportedCostProfile, ReportedCostState, rate_cost_fact, rate_model_free_cost_fact,
        },
    },
    cyder_domain::enums::{
        Action, BillingMode, CostNonBillableReason, CreditAccountStatus, FxRateDerivation,
        FxRateProvider,
    },
    cyder_domain::fx::FxRatio,
    cyder_domain::request_evidence::{
        BILLING_CONTEXT_SCHEMA_VERSION, BillingContextSnapshot, BillingCreditFacts,
        BillingCreditRevision, BillingCreditSnapshot, BillingFxSnapshot, EvidenceEnvelopeV11,
        EvidenceEnvelopeV12, LogicalModelSnapshot, VersionedEvidenceEnvelope,
    },
    cyder_domain::usage::{
        UsageEvidenceSource, UsageFact, UsageFinality, UsageMeter, UsageObservation,
        UsageProducerProfile,
    },
};

#[derive(Debug, PartialEq, Eq)]
struct EvidenceStorageFacts {
    record_count: i64,
    usage_fact_count: i64,
    cost_fact_count: i64,
    cost_fact_line_count: i64,
    cost_fact_issue_count: i64,
    reported_cost_evidence_count: i64,
    receipt_count: i64,
    artifact_count: i64,
    receipt_schema_version: Option<i32>,
    receipt_artifact_count: Option<i32>,
    receipt_usage_fact_present: Option<bool>,
    receipt_cost_fact_present: Option<bool>,
    receipt_credit_settlement_present: Option<bool>,
    receipt_credit_transaction_count: Option<i32>,
    record_persisted_at: Option<i64>,
    receipt_persisted_at: Option<i64>,
}

#[derive(Debug, PartialEq, Eq)]
struct DiagnosticStorageFacts {
    event_count: i64,
    detail_count: i64,
    source_count: i64,
    acl_count: i64,
    governance_count: i64,
    usage_count: i64,
    provider_key_count: i64,
    patch_evaluation_count: i64,
    patch_layer_count: i64,
    patch_rule_count: i64,
    patch_conflict_count: i64,
    transform_segment_count: i64,
    transform_issue_count: i64,
    truncation_count: i64,
    receipt_event_count: Option<i32>,
    minimum_sequence: Option<i32>,
    maximum_sequence: Option<i32>,
}

#[derive(Debug, PartialEq, Eq)]
struct ApiKeyRollupStorageFacts {
    daily_request_count: i64,
    daily_known_token_lower_bound: i64,
    daily_token_usage_gap_count: i64,
    monthly_request_count: i64,
    monthly_known_token_lower_bound: i64,
    monthly_token_usage_gap_count: i64,
}

fn success_record(request_id: &str, received_at: i64) -> RequestRecord {
    success_record_fixture(request_id, received_at)
}

fn envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
    EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
        .expect("test RequestRecord should form a valid Envelope")
}

fn envelope_v12(record: RequestRecord) -> EvidenceEnvelopeV12 {
    EvidenceEnvelopeV12::try_new(record.request_id.clone(), record, Vec::new(), Vec::new())
        .expect("test RequestRecord should form a valid V12 Envelope")
}

async fn create_rollup_api_key(database: &TestDatabase) -> i64 {
    crate::api_key::ApiKeyRepository::create_test_aggregate(
        database.runtime().as_ref(),
        &CreateApiKeyPayload {
            name: "usage-fact-rollup-key".to_string(),
            description: None,
            default_action: Some(Action::Allow),
            is_enabled: Some(true),
            expires_at: None,
            rate_limit_rpm: None,
            max_concurrent_requests: None,
            quota_daily_requests: None,
            quota_daily_tokens: None,
            quota_monthly_tokens: None,
            acl_rules: None,
            credit_account: crate::api_key::CreateApiKeyCreditAccountPayload::zero_balance_for_test(
                cyder_domain::credit::AccountCurrency::Cny,
            ),
        },
    )
    .await
    .expect("rollup test API key should be created")
    .detail
    .id
}

fn record_for_api_key(request_id: &str, received_at: i64, api_key_id: i64) -> RequestRecord {
    let mut record = success_record(request_id, received_at);
    record.api_key.id = api_key_id;
    record
}

fn usage_fact(
    profile: UsageProducerProfile,
    meters: &[(UsageMeter, i64)],
    finality: UsageFinality,
) -> UsageFact {
    let mut observation = UsageObservation::dispatched(profile);
    for (meter, quantity) in meters {
        observation
            .observe_meter(*meter, *quantity, UsageEvidenceSource::ProviderReported)
            .expect("usage meter fixture should be valid");
    }
    UsageFact::freeze(observation, finality)
        .expect("usage fixture should freeze")
        .fact
}

fn envelope_with_usage(record: RequestRecord, fact: Option<UsageFact>) -> EvidenceEnvelopeV11 {
    EvidenceEnvelopeV11::try_new_with_usage_fact(
        record.request_id.clone(),
        record,
        fact,
        Vec::new(),
        Vec::new(),
    )
    .expect("usage settlement fixture should form a valid Envelope")
}

fn rated_envelope_with_children(
    record: RequestRecord,
    diagnostics: Vec<cyder_domain::request_evidence::DiagnosticEventV3>,
    artifacts: Vec<ArtifactInitialManifestV4>,
) -> EvidenceEnvelopeV11 {
    let usage = usage_fact(
        UsageProducerProfile::OpenAiGeneration,
        &[(UsageMeter::TokenUncachedInput, 7)],
        UsageFinality::Final,
    );
    let target = record.target.as_ref().expect("rated fixture target");
    let source = target.source.as_ref().expect("rated fixture source");
    let pricing_at = record
        .timing
        .received_at
        .saturating_add(record.timing.upstream_request_sent_after_ms.unwrap_or(0));
    let rate_card_id = 701;
    let context = RatingContextSnapshot::try_new(
        pricing_at,
        target.provider.id,
        target.model.id,
        source.id,
        Some(
            RateCardBindingSnapshot::try_new(target.model.id, 3, rate_card_id)
                .expect("binding fixture"),
        ),
        Some(
            RateCardVersionSnapshot::try_new(
                rate_card_id,
                702,
                1,
                4,
                target.model.model_kind,
                CurrencyCode::parse("USD").expect("currency fixture"),
                record.timing.received_at,
                RateCardConfigCandidate {
                    effective_from: Some(record.timing.received_at),
                    base: Some(PriceBandCandidate {
                        min_total_input_tokens: 0,
                        items: vec![
                            PriceItemCandidate {
                                meter: UsageMeter::TokenUncachedInput,
                                amount_picos: 11,
                                pricing_quantity: 1,
                                charge_trigger: None,
                            },
                            PriceItemCandidate {
                                meter: UsageMeter::TokenOutput,
                                amount_picos: 13,
                                pricing_quantity: 1,
                                charge_trigger: None,
                            },
                        ],
                    }),
                    tiers: Vec::new(),
                    tou_windows: Vec::new(),
                },
            )
            .expect("version fixture"),
        ),
        None,
        RatingContextState::Resolved,
    )
    .expect("context fixture");
    let cost = rate_cost_fact(RatingEngineInput {
        request_outcome: RatingRequestOutcome::Succeeded,
        usage: &usage,
        context: Some(&context),
    })
    .expect("initial rating fixture");
    assert!(
        !cost.lines().is_empty(),
        "fixture must include a CostFact line"
    );
    assert!(
        !cost.issues().is_empty(),
        "fixture must include a CostFact issue"
    );
    let reported = ReportedCostEvidence::try_new(
        ReportedCostProfile::None,
        ReportedCostState::Absent,
        None,
        None,
        None,
        None,
        None,
        record.timing.completed_at,
    )
    .expect("reported-cost fixture");
    EvidenceEnvelopeV11::try_new_with_cost_evidence(
        record.request_id.clone(),
        record,
        Some(usage),
        Some(context),
        Some(cost),
        Some(reported),
        diagnostics,
        artifacts,
    )
    .expect("rated V11 fixture")
}

async fn metered_credit_envelope(
    database: &TestDatabase,
    record: RequestRecord,
) -> (EvidenceEnvelopeV11, CreditAccountSnapshot) {
    let base = rated_envelope_with_children(record, Vec::new(), Vec::new());
    let rating_context = base
        .rating_context()
        .expect("metered credit fixture rating context")
        .clone();
    let pricing_at = rating_context.pricing_at();
    let observed_at = pricing_at - 20;
    database
        .execute_unbounded_fixture_batch(format!(
            "INSERT INTO api_key (
                    id, api_key_hash, key_prefix, key_last4, name, default_action,
                    is_enabled, created_at, updated_at
                 ) VALUES (
                    101, 'credit-hash-101', 'cyde', 'last', 'credit-envelope',
                    'ALLOW', TRUE, 100, 100
                 );
                 INSERT INTO credit_account (
                    id, api_key_id, currency, status, revision, created_at, updated_at, closed_at
                 ) VALUES (901, 101, 'CNY', 'OPEN', 0, 100, 100, NULL);
                 INSERT INTO credit_transaction (
                    id, credit_account_id, kind, amount_picos, operation_id, reason,
                    request_record_id, replenishment_cycle_id, created_at
                 ) VALUES (902, 901, 'OPENING_GRANT', 100000, NULL, NULL, NULL, NULL, 100);
                 INSERT INTO credit_balance_projection (
                    credit_account_id, revision, available_amount_picos,
                    consumed_amount_picos, unknown_exposure_count,
                    last_transaction_id, updated_at
                 ) VALUES (901, 1, 100000, 0, 0, 902, 100);
                 INSERT INTO fx_rate_observation (
                    id, kind, provider, provider_date, published_at, fetched_at,
                    effective_at, server_local_date, fingerprint, raw_sha256,
                    manual_reason, created_at
                 ) VALUES (
                    911, 'AUTOMATIC', 'ECB', '2023-11-14', {observed_at}, {observed_at},
                    {observed_at}, '2023-11-14', '{observation_fingerprint}', NULL, NULL,
                    {observed_at}
                 );
                 INSERT INTO fx_rate_fact (
                    id, observation_id, base_currency, quote_currency,
                    rate_numerator, rate_denominator, derivation,
                    parent_fact_id_a, parent_fact_id_b, provider_date,
                    published_at, effective_at, fingerprint, created_at
                 ) VALUES (
                    912, 911, 'USD', 'CNY', 7, 1, 'DIRECT', NULL, NULL,
                    '2023-11-14', {observed_at}, {observed_at}, '{fact_fingerprint}',
                    {observed_at}
                 );",
            observation_fingerprint = format!("{:064x}", 911),
            fact_fingerprint = format!("{:064x}", 912),
        ))
        .await;
    let account = CreditAccountRepository::load(database.runtime().as_ref(), 901)
        .await
        .expect("metered credit fixture account should load")
        .expect("metered credit fixture account should exist");
    let envelope = attach_metered_credit_context(base, &account, observed_at);
    (envelope, account)
}

fn attach_metered_credit_context(
    base: EvidenceEnvelopeV11,
    account: &CreditAccountSnapshot,
    observed_at: i64,
) -> EvidenceEnvelopeV11 {
    let rating_context = base
        .rating_context()
        .expect("metered credit fixture rating context")
        .clone();
    let pricing_at = rating_context.pricing_at();
    let billing_context = BillingContextSnapshot {
        schema_version: BILLING_CONTEXT_SCHEMA_VERSION,
        pricing_at,
        billing_mode: BillingMode::Metered,
        rating_context: Some(rating_context.clone()),
        fx: Some(BillingFxSnapshot {
            source_currency: CurrencyCode::parse("USD").unwrap(),
            account_currency: CurrencyCode::parse("CNY").unwrap(),
            ratio: FxRatio::try_new(7, 1).unwrap(),
            fact_id: 912,
            observation_id: 911,
            derivation: Some(FxRateDerivation::Direct),
            readiness_anchor_only: false,
            provider: FxRateProvider::Ecb,
            provider_date: "2023-11-14".to_string(),
            published_at: observed_at,
            fetched_at: observed_at,
            effective_at: observed_at,
            created_at: observed_at,
        }),
        credit: Some(BillingCreditSnapshot {
            facts: BillingCreditFacts {
                account_id: account.id,
                api_key_id: account.api_key_id,
                currency: account.currency,
                status: CreditAccountStatus::Open,
                revision: BillingCreditRevision {
                    projection: account.projection.revision,
                    account: account.revision,
                },
                available_amount_picos: account.projection.available_amount_picos,
                consumed_amount_picos: account.projection.consumed_amount_picos,
                unknown_exposure_count: account.projection.unknown_exposure_count,
                updated_at: account.updated_at.max(account.projection.updated_at),
            },
            verified_at: pricing_at,
            in_flight_count: 1,
        }),
    };
    let envelope = EvidenceEnvelopeV11::try_new_with_billing_evidence(
        base.request_id().clone(),
        base.request_record().clone(),
        base.usage_fact().cloned(),
        Some(billing_context),
        Some(rating_context),
        base.initial_cost_fact().cloned(),
        base.reported_cost_evidence().cloned(),
        base.diagnostic_events().to_vec(),
        base.artifact_initial_manifests().to_vec(),
    )
    .expect("metered credit fixture should form a valid V11 envelope");
    envelope
}

fn model_free_envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
    let usage = usage_fact(
        UsageProducerProfile::OpenAiGeneration,
        &[(UsageMeter::TokenUncachedInput, 7)],
        UsageFinality::Final,
    );
    let cost = rate_model_free_cost_fact(&usage, RatingRequestOutcome::Succeeded)
        .expect("model-free CostFact fixture");
    let reported = ReportedCostEvidence::try_new(
        ReportedCostProfile::None,
        ReportedCostState::Absent,
        None,
        None,
        None,
        None,
        None,
        record.timing.completed_at,
    )
    .expect("model-free reported-cost fixture");
    EvidenceEnvelopeV11::try_new_with_cost_evidence(
        record.request_id.clone(),
        record,
        Some(usage),
        None,
        Some(cost),
        Some(reported),
        Vec::new(),
        Vec::new(),
    )
    .expect("model-free V11 fixture")
}

async fn api_key_rollup_storage_facts(
    database: &TestDatabase,
    api_key_id: i64,
    occurred_at: i64,
) -> ApiKeyRollupStorageFacts {
    let daily = ApiKeyRollupRepository::list_daily_by_bucket(
        database.runtime().as_ref(),
        api_key_id,
        day_bucket_start(occurred_at),
    )
    .await
    .expect("daily rollup should load");
    let monthly = ApiKeyRollupRepository::list_monthly_by_bucket(
        database.runtime().as_ref(),
        api_key_id,
        month_bucket_start(occurred_at),
    )
    .await
    .expect("monthly rollup should load");
    let daily = daily.first();
    let monthly = monthly.first();
    ApiKeyRollupStorageFacts {
        daily_request_count: daily.map_or(0, |row| row.request_count),
        daily_known_token_lower_bound: daily.map_or(0, |row| row.known_token_lower_bound),
        daily_token_usage_gap_count: daily.map_or(0, |row| row.token_usage_gap_count),
        monthly_request_count: monthly.map_or(0, |row| row.request_count),
        monthly_known_token_lower_bound: monthly.map_or(0, |row| row.known_token_lower_bound),
        monthly_token_usage_gap_count: monthly.map_or(0, |row| row.token_usage_gap_count),
    }
}

fn artifact_manifests(request_id: &RequestRecordId) -> Vec<ArtifactInitialManifestV4> {
    let downstream = ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
        request_id: request_id.clone(),
        artifact_kind: ArtifactKindV4::DownstreamRequest,
        content_type: ArtifactContentTypeV4::Json,
        content_encoding: ArtifactContentEncodingV4::Identity,
        original_size_bytes: 11,
        stored_size_bytes: 31,
        content_sha256: "a".repeat(64),
        object_sha256: "b".repeat(64),
        storage_backend: cyder_domain::request_evidence::ArtifactStorageBackendV4::Local,
        object_key: ArtifactObjectKeyV1::for_request(request_id, ArtifactKindV4::DownstreamRequest),
        captured_at: 1_700_000_000_030,
    })
    .expect("complete Artifact fixture should be valid");
    let upstream = ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
        request_id: request_id.clone(),
        artifact_kind: ArtifactKindV4::UpstreamRequest,
        failure_code: ArtifactFailureCodeV4::BodyReadFailed,
        content_type: ArtifactContentTypeV4::Unknown,
        content_encoding: ArtifactContentEncodingV4::Other,
        original_size_bytes: None,
        captured_at: 1_700_000_000_040,
    })
    .expect("failed Artifact fixture should be valid");
    vec![downstream, upstream]
}

fn four_artifact_manifests(request_id: &RequestRecordId) -> Vec<ArtifactInitialManifestV4> {
    let mut manifests = artifact_manifests(request_id);
    manifests.push(
        ArtifactInitialManifestV4::try_failed(FailedArtifactManifestInputV4 {
            request_id: request_id.clone(),
            artifact_kind: ArtifactKindV4::UpstreamResponse,
            failure_code: ArtifactFailureCodeV4::BodyDecodeFailed,
            content_type: ArtifactContentTypeV4::Unknown,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: None,
            captured_at: 1_700_000_000_050,
        })
        .expect("failed upstream response Artifact fixture should be valid"),
    );
    manifests.push(
        ArtifactInitialManifestV4::try_complete(CompleteArtifactManifestInputV4 {
            request_id: request_id.clone(),
            artifact_kind: ArtifactKindV4::DownstreamResponse,
            content_type: ArtifactContentTypeV4::Json,
            content_encoding: ArtifactContentEncodingV4::Identity,
            original_size_bytes: 13,
            stored_size_bytes: 33,
            content_sha256: "c".repeat(64),
            object_sha256: "d".repeat(64),
            storage_backend: cyder_domain::request_evidence::ArtifactStorageBackendV4::Local,
            object_key: ArtifactObjectKeyV1::for_request(
                request_id,
                ArtifactKindV4::DownstreamResponse,
            ),
            captured_at: 1_700_000_000_060,
        })
        .expect("complete downstream response Artifact fixture should be valid"),
    );
    manifests
}

fn full_diagnostic_envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
    full_diagnostic_envelope_with_target(record, &"诊断路径.".repeat(256))
}

fn full_rated_diagnostic_envelope(record: RequestRecord) -> EvidenceEnvelopeV11 {
    let diagnostics = DiagnosticCollectorV3::full_contract_for_test(
        record.request_id.clone(),
        &"诊断路径.".repeat(256),
    )
    .into_events();
    let artifacts = artifact_manifests(&record.request_id);
    rated_envelope_with_children(record, diagnostics, artifacts)
}

fn full_diagnostic_envelope_with_target(
    record: RequestRecord,
    target: &str,
) -> EvidenceEnvelopeV11 {
    let diagnostics =
        DiagnosticCollectorV3::full_contract_for_test(record.request_id.clone(), target)
            .into_events();
    assert_eq!(diagnostics.len(), MAX_DIAGNOSTIC_EVENTS_V3);
    let artifacts = artifact_manifests(&record.request_id);
    EvidenceEnvelopeV11::try_new(record.request_id.clone(), record, diagnostics, artifacts)
        .expect("full diagnostic fixture should form a valid Envelope")
}

fn conflicting_diagnostic_envelope(envelope: &EvidenceEnvelopeV11) -> EvidenceEnvelopeV11 {
    full_diagnostic_envelope_with_target(
        envelope.request_record().clone(),
        &"different-target.".repeat(128),
    )
}

fn conflicting_envelope(envelope: &EvidenceEnvelopeV11) -> EvidenceEnvelopeV11 {
    let mut record = envelope.request_record().clone();
    record.client_ip = Some("192.0.2.44".to_string());
    EvidenceEnvelopeV11::try_new(
        record.request_id.clone(),
        record,
        envelope.diagnostic_events().to_vec(),
        envelope.artifact_initial_manifests().to_vec(),
    )
    .expect("conflicting test Envelope should remain valid")
}

fn conflicting_usage_envelope(envelope: &EvidenceEnvelopeV11) -> EvidenceEnvelopeV11 {
    let mut observation = UsageObservation::dispatched(UsageProducerProfile::OpenAiGeneration);
    observation
        .observe_meter(
            UsageMeter::ImageInputCount,
            1,
            UsageEvidenceSource::DerivedExact,
        )
        .expect("conflicting exact image count should be valid");
    let fact = UsageFact::freeze(observation, UsageFinality::NonFinal)
        .expect("conflicting UsageFact should freeze")
        .fact;
    EvidenceEnvelopeV11::try_new_with_usage_fact(
        envelope.request_id().clone(),
        envelope.request_record().clone(),
        Some(fact),
        envelope.diagnostic_events().to_vec(),
        envelope.artifact_initial_manifests().to_vec(),
    )
    .expect("Usage-only conflicting Envelope should remain valid")
}

async fn evidence_storage_facts(database: &TestDatabase, request_id: &str) -> EvidenceStorageFacts {
    let request_id = request_id.to_string();
    database
            .run_db(DatabaseWorkload::Foreground, move |connection| {
                Box::pin(async move {
                    async_db_execute!(connection as conn, {
                        use diesel::OptionalExtension;

                        let record_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            request_record::table
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let receipt_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let usage_fact_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            usage_fact::table
                                .inner_join(request_record::table)
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let cost_fact_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            cost_fact::table
                                .inner_join(request_record::table)
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let cost_fact_line_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            cost_fact_line::table
                                .inner_join(cost_fact::table.inner_join(request_record::table))
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let cost_fact_issue_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            cost_fact_issue::table
                                .inner_join(cost_fact::table.inner_join(request_record::table))
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let reported_cost_evidence_count =
                            diesel_async::RunQueryDsl::get_result::<i64>(
                                reported_cost_evidence::table
                                    .inner_join(request_record::table)
                                    .filter(request_record::dsl::request_id.eq(&request_id))
                                    .count(),
                                &mut **conn,
                            )
                            .await?;
                        let artifact_count = diesel_async::RunQueryDsl::get_result::<i64>(
                            request_artifact::table
                                .inner_join(request_record::table)
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .count(),
                            &mut **conn,
                        )
                        .await?;
                        let receipt_artifact_count = diesel_async::RunQueryDsl::first::<i32>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .select(request_evidence_envelope_receipt::dsl::artifact_count),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        let receipt_schema_version = diesel_async::RunQueryDsl::first::<i32>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .select(request_evidence_envelope_receipt::dsl::schema_version),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        let receipt_usage_fact_present = diesel_async::RunQueryDsl::first::<bool>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .select(request_evidence_envelope_receipt::dsl::usage_fact_present),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        let receipt_cost_fact_present = diesel_async::RunQueryDsl::first::<bool>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .select(request_evidence_envelope_receipt::dsl::cost_fact_present),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        let receipt_credit_settlement_present =
                            diesel_async::RunQueryDsl::first::<bool>(
                                request_evidence_envelope_receipt::table
                                    .filter(
                                        request_evidence_envelope_receipt::dsl::request_id
                                            .eq(&request_id),
                                    )
                                    .select(
                                        request_evidence_envelope_receipt::dsl::credit_settlement_present,
                                    ),
                                &mut **conn,
                            )
                            .await
                            .optional()?;
                        let receipt_credit_transaction_count =
                            diesel_async::RunQueryDsl::first::<i32>(
                                request_evidence_envelope_receipt::table
                                    .filter(
                                        request_evidence_envelope_receipt::dsl::request_id
                                            .eq(&request_id),
                                    )
                                    .select(
                                        request_evidence_envelope_receipt::dsl::credit_transaction_count,
                                    ),
                                &mut **conn,
                            )
                            .await
                            .optional()?;
                        let record_persisted_at = diesel_async::RunQueryDsl::first::<i64>(
                            request_record::table
                                .filter(request_record::dsl::request_id.eq(&request_id))
                                .select(request_record::dsl::persisted_at),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        let receipt_persisted_at = diesel_async::RunQueryDsl::first::<i64>(
                            request_evidence_envelope_receipt::table
                                .filter(
                                    request_evidence_envelope_receipt::dsl::request_id
                                        .eq(&request_id),
                                )
                                .select(request_evidence_envelope_receipt::dsl::persisted_at),
                            &mut **conn,
                        )
                        .await
                        .optional()?;
                        Ok(EvidenceStorageFacts {
                            record_count,
                            usage_fact_count,
                            cost_fact_count,
                            cost_fact_line_count,
                            cost_fact_issue_count,
                            reported_cost_evidence_count,
                            receipt_count,
                            artifact_count,
                            receipt_schema_version,
                            receipt_artifact_count,
                            receipt_usage_fact_present,
                            receipt_cost_fact_present,
                            receipt_credit_settlement_present,
                            receipt_credit_transaction_count,
                            record_persisted_at,
                            receipt_persisted_at,
                        })
                    })
                })
            })
            .await
            .expect("evidence storage facts should query")
}

async fn request_record_url_snapshot_count(database: &TestDatabase) -> i64 {
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    diesel_async::RunQueryDsl::get_result::<i64>(
                        request_record_url_snapshot::table.count(),
                        &mut **conn,
                    )
                    .await
                    .map_err(Into::into)
                })
            })
        })
        .await
        .expect("URL snapshot count should query")
}

async fn diagnostic_storage_facts(
    database: &TestDatabase,
    request_id: &str,
) -> DiagnosticStorageFacts {
    let request_id = request_id.to_string();
    database
        .run_db(DatabaseWorkload::Foreground, move |connection| {
            Box::pin(async move {
                async_db_execute!(connection as conn, {
                    use diesel::OptionalExtension;

                    macro_rules! count_for_request {
                        ($table:ident) => {
                            diesel_async::RunQueryDsl::get_result::<i64>(
                                $table::table
                                    .inner_join(request_diagnostic_event::table)
                                    .filter(
                                        request_diagnostic_event::dsl::request_id.eq(&request_id),
                                    )
                                    .count(),
                                &mut **conn,
                            )
                            .await?
                        };
                    }

                    let event_count = diesel_async::RunQueryDsl::get_result::<i64>(
                        request_diagnostic_event::table
                            .filter(request_diagnostic_event::dsl::request_id.eq(&request_id))
                            .count(),
                        &mut **conn,
                    )
                    .await?;
                    let source_count = count_for_request!(request_diagnostic_source);
                    let acl_count = count_for_request!(request_diagnostic_acl);
                    let governance_count = count_for_request!(request_diagnostic_governance);
                    let usage_count = count_for_request!(request_diagnostic_usage);
                    let provider_key_count = count_for_request!(request_diagnostic_provider_key);
                    let patch_evaluation_count =
                        count_for_request!(request_diagnostic_patch_evaluation);
                    let patch_layer_count = count_for_request!(request_diagnostic_patch_layer);
                    let patch_rule_count = count_for_request!(request_diagnostic_patch_rule);
                    let patch_conflict_count =
                        count_for_request!(request_diagnostic_patch_conflict);
                    let transform_segment_count =
                        count_for_request!(request_diagnostic_transform_segment);
                    let transform_issue_count =
                        count_for_request!(request_diagnostic_transform_issue);
                    let truncation_count = count_for_request!(request_diagnostic_truncation);
                    let detail_count = source_count
                        + acl_count
                        + governance_count
                        + usage_count
                        + provider_key_count
                        + patch_evaluation_count
                        + patch_layer_count
                        + patch_rule_count
                        + patch_conflict_count
                        + transform_segment_count
                        + transform_issue_count
                        + truncation_count;
                    let receipt_event_count = diesel_async::RunQueryDsl::first::<i32>(
                        request_evidence_envelope_receipt::table
                            .filter(
                                request_evidence_envelope_receipt::dsl::request_id.eq(&request_id),
                            )
                            .select(request_evidence_envelope_receipt::dsl::diagnostic_event_count),
                        &mut **conn,
                    )
                    .await
                    .optional()?;
                    let minimum_sequence = diesel_async::RunQueryDsl::first::<Option<i32>>(
                        request_diagnostic_event::table
                            .filter(request_diagnostic_event::dsl::request_id.eq(&request_id))
                            .select(diesel::dsl::min(request_diagnostic_event::dsl::sequence)),
                        &mut **conn,
                    )
                    .await?;
                    let maximum_sequence = diesel_async::RunQueryDsl::first::<Option<i32>>(
                        request_diagnostic_event::table
                            .filter(request_diagnostic_event::dsl::request_id.eq(&request_id))
                            .select(diesel::dsl::max(request_diagnostic_event::dsl::sequence)),
                        &mut **conn,
                    )
                    .await?;
                    Ok(DiagnosticStorageFacts {
                        event_count,
                        detail_count,
                        source_count,
                        acl_count,
                        governance_count,
                        usage_count,
                        provider_key_count,
                        patch_evaluation_count,
                        patch_layer_count,
                        patch_rule_count,
                        patch_conflict_count,
                        transform_segment_count,
                        transform_issue_count,
                        truncation_count,
                        receipt_event_count,
                        minimum_sequence,
                        maximum_sequence,
                    })
                })
            })
        })
        .await
        .expect("diagnostic storage facts should query")
}

fn full_diagnostic_storage_facts() -> DiagnosticStorageFacts {
    DiagnosticStorageFacts {
        event_count: 128,
        detail_count: 128,
        source_count: 1,
        acl_count: 1,
        governance_count: 1,
        usage_count: 6,
        provider_key_count: 1,
        patch_evaluation_count: 1,
        patch_layer_count: 4,
        patch_rule_count: 43,
        patch_conflict_count: 1,
        transform_segment_count: 2,
        transform_issue_count: 66,
        truncation_count: 1,
        receipt_event_count: Some(128),
        minimum_sequence: Some(1),
        maximum_sequence: Some(128),
    }
}

fn empty_diagnostic_storage_facts() -> DiagnosticStorageFacts {
    DiagnosticStorageFacts {
        event_count: 0,
        detail_count: 0,
        source_count: 0,
        acl_count: 0,
        governance_count: 0,
        usage_count: 0,
        provider_key_count: 0,
        patch_evaluation_count: 0,
        patch_layer_count: 0,
        patch_rule_count: 0,
        patch_conflict_count: 0,
        transform_segment_count: 0,
        transform_issue_count: 0,
        truncation_count: 0,
        receipt_event_count: None,
        minimum_sequence: None,
        maximum_sequence: None,
    }
}

mod artifact;
mod contract;
mod diagnostic;
mod persist;
mod query;

use contract::assert_insert_and_idempotent;
