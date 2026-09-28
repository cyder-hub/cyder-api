use super::*;
use crate::{
    channel::{ApiRequestContractId, ChannelApiId, ChannelApiIdentity, ChannelType},
    cost::{
        accounting::AccountingMode,
        rating::v6::{
            FrozenComponentPricingV1, PricingUnavailableReason,
            tests::{self as fixture, PRICING_AT, REQUEST_ID},
        },
    },
    enums::{AccountCurrency, DownstreamProtocol, RequestOperation},
    request_evidence::v17::{
        CreditAccountSnapshotV17, EvidenceDiagnosticCodeV17, EvidenceTerminalStageV17,
        EvidenceTerminalV17, ExecutionSnapshotV17,
    },
};

pub(crate) fn input(primary: AccountingMode, tool: AccountingMode) -> EvidenceEnvelopeV19Input {
    let (usage, context) = fixture::mixed_context(primary, tool);
    let cost = rate_cost_fact_v6(&usage, &context).unwrap();
    let credit = context
        .requires_wallet()
        .then_some(CreditAccountSnapshotV17 {
            api_key_id: 7,
            credit_account_id: 8,
            account_currency: AccountCurrency::Usd,
            verified_at: PRICING_AT,
        });
    let terminal_credit = TerminalCreditSettlementDraftV3::from_cost_fact(
        &cost,
        &context,
        credit.as_ref().map(|v| CreditSettlementAccountV3 {
            api_key_id: v.api_key_id,
            credit_account_id: v.credit_account_id,
            account_currency: v.account_currency,
        }),
    )
    .unwrap();
    let request_record = RequestRecordV17 {
        request_id: RequestRecordId::parse(REQUEST_ID).unwrap(),
        api_key_id: 7,
        operation: RequestOperation::Conversation,
        downstream_protocol: DownstreamProtocol::Responses,
        execution: Some(ExecutionSnapshotV17 {
            actual_api: ChannelApiIdentity {
                channel_type: ChannelType::Openai,
                api_id: ChannelApiId::Responses,
            },
            request_contract: ApiRequestContractId::Responses,
            components: context
                .components()
                .iter()
                .map(|v| v.identity.clone())
                .collect(),
            credit,
            dispatched_at: PRICING_AT,
        }),
        terminal: EvidenceTerminalV17 {
            status: EvidenceTerminalStatusV17::Succeeded,
            stage: EvidenceTerminalStageV17::DownstreamDelivery,
            downstream_formed: true,
        },
    };
    EvidenceEnvelopeV19Input {
        request_record,
        usage_fact: usage,
        rating_context: Some(context),
        cost_fact: Some(cost),
        terminal_credit,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    }
}

#[test]
fn v19_freezes_each_policy_pair_with_deterministic_accounting_and_settlement() {
    let mut digests = BTreeSet::new();
    for primary in AccountingMode::ALL {
        for tool in AccountingMode::ALL {
            let input = input(primary, tool);
            let envelope = EvidenceEnvelopeV19::try_new(input.clone()).unwrap();
            let repeated = EvidenceEnvelopeV19::try_new(input).unwrap();
            assert_eq!(envelope.canonical_bytes(), repeated.canonical_bytes());
            assert_eq!(envelope.content_digest(), repeated.content_digest());
            assert!(digests.insert(envelope.content_digest().to_owned()));
            let decoded: serde_json::Value =
                serde_json::from_slice(envelope.canonical_bytes()).unwrap();
            assert_eq!(decoded["schema_version"], 19);
            assert_eq!(decoded["cost_fact"]["schema_version"], 6);
            assert_eq!(decoded["rating_context"]["schema_version"], 5);
            assert_eq!(
                envelope.cost_fact().unwrap().original_currency_subtotals()[0].amount_picos,
                7
            );
            let wallet = (if primary.requires_wallet() { 5 } else { 0 })
                + (if tool.requires_wallet() { 2 } else { 0 });
            if wallet == 0 {
                assert!(envelope.terminal_credit().is_none());
            } else {
                assert_eq!(
                    envelope
                        .terminal_credit()
                        .unwrap()
                        .settlement
                        .converted_amount_picos,
                    Some(wallet)
                );
            }
            let mut streamed = Vec::new();
            envelope.write_canonical(&mut streamed).unwrap();
            assert_eq!(streamed, envelope.canonical_bytes());
        }
    }
}

#[test]
fn v19_rejects_changed_policy_cost_wallet_and_execution_graphs() {
    let mut forged = input(AccountingMode::WalletAndCost, AccountingMode::CostOnly);
    forged.cost_fact = input(AccountingMode::WalletOnly, AccountingMode::CostOnly).cost_fact;
    assert_eq!(
        EvidenceEnvelopeV19::try_new(forged),
        Err(EvidenceV19Error::CostFactMismatch)
    );
    let mut forged = input(AccountingMode::WalletAndCost, AccountingMode::CostOnly);
    forged
        .terminal_credit
        .as_mut()
        .unwrap()
        .transaction
        .as_mut()
        .unwrap()
        .amount_picos -= 1;
    assert_eq!(
        EvidenceEnvelopeV19::try_new(forged),
        Err(EvidenceV19Error::CreditSettlementMismatch)
    );
    let mut forged = input(AccountingMode::WalletAndCost, AccountingMode::CostOnly);
    forged.request_record.execution.as_mut().unwrap().credit = None;
    assert_eq!(
        EvidenceEnvelopeV19::try_new(forged),
        Err(EvidenceV19Error::CreditContextMismatch)
    );
    let mut forged = input(AccountingMode::CostOnly, AccountingMode::CostOnly);
    forged.request_record.execution.as_mut().unwrap().components[1].model_version_id += 1;
    assert_eq!(
        EvidenceEnvelopeV19::try_new(forged),
        Err(EvidenceV19Error::ComponentGraphMismatch)
    );
}

#[test]
fn v19_allows_unavailable_non_wallet_price_without_creating_credit_side_effects() {
    let mut input = input(AccountingMode::CostOnly, AccountingMode::ValuationOnly);
    let mut components = input.rating_context.as_ref().unwrap().components().to_vec();
    for component in &mut components {
        component.profile.rate_card_id = None;
        component.pricing =
            FrozenComponentPricingV1::Unavailable(PricingUnavailableReason::MissingBinding);
    }
    let context = RatingContextV5::try_new(REQUEST_ID, PRICING_AT, None, components).unwrap();
    input.cost_fact = Some(rate_cost_fact_v6(&input.usage_fact, &context).unwrap());
    input.rating_context = Some(context);
    let envelope = EvidenceEnvelopeV19::try_new(input).unwrap();
    assert!(envelope.terminal_credit().is_none());
    assert!(
        envelope
            .cost_fact()
            .unwrap()
            .components()
            .iter()
            .all(|c| c.adjusted_amount_picos.is_none())
    );
}

#[test]
fn v19_predispatch_and_diagnostic_bounds_preserve_terminal_contract() {
    let rejected = EvidenceEnvelopeV19Input {
        request_record: RequestRecordV17 {
            request_id: RequestRecordId::parse(REQUEST_ID).unwrap(),
            api_key_id: 7,
            operation: RequestOperation::Conversation,
            downstream_protocol: DownstreamProtocol::Responses,
            execution: None,
            terminal: EvidenceTerminalV17 {
                status: EvidenceTerminalStatusV17::Rejected,
                stage: EvidenceTerminalStageV17::PreDispatch,
                downstream_formed: false,
            },
        },
        usage_fact: RequestUsageFact::not_applicable(),
        rating_context: None,
        cost_fact: None,
        terminal_credit: None,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    };
    let envelope = EvidenceEnvelopeV19::try_new(rejected.clone()).unwrap();
    assert!(envelope.cost_fact().is_none());
    let mut forged = rejected;
    forged.rating_context = Some(fixture::context(AccountingMode::CostOnly));
    assert_eq!(
        EvidenceEnvelopeV19::try_new(forged),
        Err(EvidenceV19Error::PreDispatchGraphInvalid)
    );
    let mut bad = input(AccountingMode::CostOnly, AccountingMode::CostOnly);
    bad.diagnostics = vec![EvidenceDiagnosticV19 {
        sequence: 0,
        component_id: None,
        code: EvidenceDiagnosticCodeV17::UsageIncomplete,
        selector: None,
    }];
    assert_eq!(
        EvidenceEnvelopeV19::try_new(bad),
        Err(EvidenceV19Error::DiagnosticInvalid)
    );
    let mut excessive = input(AccountingMode::CostOnly, AccountingMode::CostOnly);
    excessive.diagnostics = (1..=MAX_EVIDENCE_DIAGNOSTICS_V19 + 1)
        .map(|sequence| EvidenceDiagnosticV19 {
            sequence: sequence as u16,
            code: EvidenceDiagnosticCodeV17::UsageIncomplete,
            component_id: None,
            selector: None,
        })
        .collect();
    assert_eq!(
        EvidenceEnvelopeV19::try_new(excessive),
        Err(EvidenceV19Error::DiagnosticLimitExceeded)
    );
}

#[test]
fn v19_canonical_golden_binds_valuation_cost_policy_and_actual_debit() {
    let envelope = EvidenceEnvelopeV19::try_new(input(
        AccountingMode::WalletAndCost,
        AccountingMode::CostOnly,
    ))
    .unwrap();
    assert_eq!(
        envelope.content_digest(),
        "a0f7dad50fdb19db5a446e95db8e4a4467dd1483d199c062aefefae608af9107"
    );
    assert!(envelope.canonical_size_bytes() < MAX_EVIDENCE_ENVELOPE_V19_BYTES);
}
