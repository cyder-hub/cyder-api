#![allow(dead_code, unused_imports)]
#[path = "phase1_cost_v7.rs"]
pub(super) mod fixture;
use cyder_database::{TestDatabase, runtime::DatabaseBackendKind, terminal_v21::*};
use cyder_domain::{
    channel::{ApiRequestContractId, ChannelApiId, ChannelApiIdentity, ChannelCredentialForm},
    enums::{DownstreamProtocol, RequestOperation},
    request_evidence::{v17::*, v21::*},
};
pub(super) use fixture::{AT, NOW};
pub(super) async fn setup(db: &TestDatabase) -> TerminalRequestInputV21 {
    setup_mode(db, cyder_domain::cost::accounting::AccountingMode::CostOnly).await
}
pub(super) async fn setup_mode(
    db: &TestDatabase,
    mode: cyder_domain::cost::accounting::AccountingMode,
) -> TerminalRequestInputV21 {
    use cyder_domain::cost::{
        rate_card::CurrencyCode,
        rating::{v4::FrozenFxConversionV2, v7::RatingContextV6},
    };
    let initial = fixture::setup(db, false).await;
    let context = if mode == cyder_domain::cost::accounting::AccountingMode::CostOnly {
        initial
    } else {
        let profile =
            cyder_database::catalog_v2::CatalogV2Repository::get_accounting_profile(db, 42)
                .await
                .unwrap();
        let plan = profile
            .plan_update(
                profile.root.revision,
                22601,
                NOW + 2,
                cyder_domain::model::ModelAccountingProfileDraft {
                    accounting_mode: mode,
                    rate_card_id: Some(22100),
                },
            )
            .unwrap();
        cyder_database::catalog_v2::CatalogV2Repository::commit_accounting_profile(
            db,
            plan,
            NOW + 2,
        )
        .await
        .unwrap();
        let mut component = initial.components()[0].clone();
        component.profile.profile_version_id = 22601;
        component.profile.accounting_mode = mode;
        component.wallet_fx = Some(FrozenFxConversionV2::identity(
            CurrencyCode::parse("USD").unwrap(),
        ));
        RatingContextV6::try_new(
            initial.request_id(),
            AT,
            Some(CurrencyCode::parse("USD").unwrap()),
            vec![component],
        )
        .unwrap()
    };
    let usage = fixture::usage(&context, false);
    let cost = cyder_domain::cost::rating::v7::rate_cost_fact_v7(&usage, &context).unwrap();
    let rows = |query: &str| fixture::fixture::rows(db, query);
    let user_id = rows("SELECT CAST(user_id AS TEXT) AS value FROM api_key WHERE id=90")[0]
        .parse()
        .unwrap();
    let username = rows(
        "SELECT u.username AS value FROM users u JOIN api_key k ON k.user_id=u.id WHERE k.id=90",
    )[0]
    .clone();
    let provider = context.components()[0].identity.provider_id;
    let provider_version = rows(&format!(
        "SELECT CAST(current_version_id AS TEXT) AS value FROM provider WHERE id={provider}"
    ))[0]
        .parse()
        .unwrap();
    let provider_credential=rows(&format!("SELECT CAST(id AS TEXT) AS value FROM provider_credential WHERE provider_id={provider} ORDER BY id LIMIT 1"))[0].parse().unwrap();
    let channel_type = serde_json::from_value(serde_json::Value::String(
        rows(&format!(
            "SELECT channel_type AS value FROM provider_version WHERE id={provider_version}"
        ))[0]
            .clone(),
    ))
    .unwrap();
    let credit=mode.requires_wallet().then(|| {
        let account=rows(&format!("SELECT CAST(id AS TEXT) AS value FROM credit_account WHERE user_id={user_id} AND currency_code='USD'"))[0].parse().unwrap();
        CreditAccountSnapshotV17{api_key_id:90,credit_account_id:account,account_currency:cyder_domain::enums::AccountCurrency::Usd,verified_at:AT}
    });
    let terminal_credit =
        cyder_domain::credit::settlement_v3::TerminalCreditSettlementDraftV3::from_cost_fact_v7(
            &cost,
            &context,
            credit.as_ref().map(|c| {
                cyder_domain::credit::settlement_v3::CreditSettlementAccountV3 {
                    api_key_id: 90,
                    credit_account_id: c.credit_account_id,
                    account_currency: c.account_currency,
                }
            }),
        )
        .unwrap();
    let profile_version = context.components()[0].profile.profile_version_id;
    let envelope = EvidenceEnvelopeV21::try_new(EvidenceEnvelopeV21Input {
        user_identity: cyder_domain::user::UserIdentity::try_new(user_id, username).unwrap(),
        credentials: CapturedCredentialIdentityV21 {
            api_key_credential_id: 92,
            provider: Some(CapturedProviderCredentialV21 {
                provider_id: provider,
                provider_version_id: provider_version,
                provider_credential_id: provider_credential,
                credential_form: ChannelCredentialForm::ApiKey,
            }),
        },
        request_record: RequestRecordV17 {
            request_id: cyder_domain::request_evidence::RequestRecordId::parse(
                context.request_id(),
            )
            .unwrap(),
            api_key_id: 90,
            operation: RequestOperation::Conversation,
            downstream_protocol: DownstreamProtocol::Openai,
            execution: Some(ExecutionSnapshotV17 {
                actual_api: ChannelApiIdentity {
                    channel_type,
                    api_id: ChannelApiId::ChatCompletions,
                },
                request_contract: ApiRequestContractId::ChatCompletions,
                components: context
                    .components()
                    .iter()
                    .map(|c| c.identity.clone())
                    .collect(),
                credit,
                dispatched_at: AT,
            }),
            terminal: EvidenceTerminalV17 {
                status: EvidenceTerminalStatusV17::Succeeded,
                stage: EvidenceTerminalStageV17::DownstreamDelivery,
                downstream_formed: true,
            },
        },
        usage_fact: usage,
        rating_context: Some(context),
        cost_fact: Some(cost),
        terminal_credit,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    TerminalRequestInputV21 {
        record_id: 23000,
        client_request_id: None,
        client_ip: None,
        logical_model_id: None,
        logical_model_version_id: None,
        requested_model_name: "model".into(),
        base_requested_model_name: Some("model".into()),
        resolved_patch_suffix: None,
        requested_model_namespace: "PHYSICAL".into(),
        requested_model_variant: "BASE".into(),
        visibility: "headers_committed".into(),
        upstream_outcome: "SUCCEEDED".into(),
        actual_response_mode: "NON_STREAMING".into(),
        error_code: None,
        received_at: AT - 1,
        persisted_at: AT + 1,
        total_duration_ms: 2,
        upstream_request_sent_after_ms: Some(1),
        first_response_body_after_ms: Some(2),
        first_token_after_ms: None,
        upstream_request_sent_at: Some(AT),
        upstream_response_headers_after_ms: Some(1),
        upstream_first_body_chunk_after_ms: Some(2),
        max_upstream_response_idle_ms: None,
        downstream_route_id: "openai.chat".into(),
        upstream_http_status: Some(200),
        downstream_http_status: Some(200),
        error_http_status: None,
        timeout_phase: None,
        retry_after_seconds: None,
        error_summary: None,
        error_summary_truncated: None,
        error_summary_original_bytes: None,
        channel: Some(ChannelSnapshotInputV21 {
            provider_version_id: provider_version,
            provider_credential_id: provider_credential,
            credential_form: "API_KEY".into(),
            selection_reason: "PROTOCOL_MATCH".into(),
            rules_version: 6,
            actual_upstream_method: "POST".into(),
            actual_upstream_url: "https://synthetic.invalid/v1/chat/completions".into(),
            actual_upstream_url_truncated: false,
            actual_upstream_url_original_bytes: 45,
        }),
        diagnostic_context: None,
        billing_profiles: vec![cyder_database::terminal_v17::BillingProfileSnapshotV17 {
            component_id: 1,
            profile_id: 42,
            profile_version_id: profile_version,
        }],
        envelope,
        sensitive_content_summary: None,
    }
}
pub(super) fn summary(
    input: &TerminalRequestInputV21,
    n: u64,
) -> cyder_database::sensitive_content::PreparedSensitiveContentSummaryV1 {
    use cyder_domain::sensitive_content::*;
    let value = SensitiveContentSummaryV1::try_new(SensitiveContentSummaryInputV1 {
        schema_version: 1,
        request_id: input.envelope.request_id().clone(),
        user_id: input.envelope.user_identity().user_id(),
        provider_id: input
            .envelope
            .credentials()
            .provider
            .as_ref()
            .map(|c| c.provider_id),
        policy_revision: Some(1),
        catalog_version: 1,
        status: EvaluationStatus::Evaluated,
        candidates: n,
        replacements: n,
        mappings: n,
        restorations: 0,
        failure_reason: None,
        rules: vec![RuleSummary {
            rule_id: RuleId::Preset(PresetId::OpenaiApiKey),
            action: RuleAction::Replace,
            candidates: n,
            replacements: n,
        }],
    })
    .unwrap();
    cyder_database::sensitive_content::PreparedSensitiveContentSummaryV1::try_new(&value).unwrap()
}

pub(super) fn fingerprints(
    db: &TestDatabase,
) -> std::collections::BTreeMap<String, serde_json::Value> {
    let result = fixture::fixture::source_fingerprints(db);
    assert_eq!(result.len(), 73);
    assert_eq!(
        result
            .values()
            .map(|v| v["columns"].as_array().unwrap().len())
            .sum::<usize>(),
        667
    );
    result
}

/// Another real request against the same immutable Current pricing fixture.
pub(super) fn reidentify(
    input: &TerminalRequestInputV21,
    record_id: i64,
    request_id: &str,
) -> TerminalRequestInputV21 {
    use cyder_domain::cost::rating::v7::{RatingContextV6, rate_cost_fact_v7};
    use cyder_domain::credit::settlement_v3::*;
    let old = &input.envelope;
    let prior = old.rating_context().unwrap();
    let context = RatingContextV6::try_new(
        request_id,
        prior.pricing_at(),
        prior.account_currency().cloned(),
        prior.components().to_vec(),
    )
    .unwrap();
    let usage = fixture::usage(&context, false);
    let cost = rate_cost_fact_v7(&usage, &context).unwrap();
    let credit = TerminalCreditSettlementDraftV3::from_cost_fact_v7(
        &cost,
        &context,
        old.request_record()
            .execution
            .as_ref()
            .unwrap()
            .credit
            .as_ref()
            .map(|c| CreditSettlementAccountV3 {
                api_key_id: c.api_key_id,
                credit_account_id: c.credit_account_id,
                account_currency: c.account_currency,
            }),
    )
    .unwrap();
    let mut record = old.request_record().clone();
    record.request_id = cyder_domain::request_evidence::RequestRecordId::parse(request_id).unwrap();
    let mut next = input.clone();
    next.record_id = record_id;
    next.sensitive_content_summary = None;
    next.envelope = EvidenceEnvelopeV21::try_new(EvidenceEnvelopeV21Input {
        user_identity: old.user_identity().clone(),
        credentials: old.credentials().clone(),
        request_record: record,
        usage_fact: usage,
        rating_context: Some(context),
        cost_fact: Some(cost),
        terminal_credit: credit,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    next
}
