use super::*;
use crate::{
    channel::{
        ApiRequestContractId, ChannelApiId, ChannelApiIdentity, ChannelCredentialForm, ChannelType,
    },
    cost::{
        accounting::AccountingMode,
        rating::{
            v6::tests::{PRICING_AT, REQUEST_ID, usage},
            v7::tests::context,
        },
    },
    enums::{AccountCurrency, DownstreamProtocol, RequestOperation},
    request_evidence::v17::{
        CreditAccountSnapshotV17, EvidenceTerminalStageV17, EvidenceTerminalV17,
        ExecutionSnapshotV17,
    },
};
fn input(mode: AccountingMode) -> EvidenceEnvelopeV21Input {
    let context = context(mode, 101);
    let usage = usage(Some(7), Some(3));
    let cost = rate_cost_fact_v7(&usage, &context).unwrap();
    let credit = mode.requires_wallet().then_some(CreditAccountSnapshotV17 {
        api_key_id: 7,
        credit_account_id: 8,
        account_currency: AccountCurrency::Usd,
        verified_at: PRICING_AT,
    });
    let terminal_credit = TerminalCreditSettlementDraftV3::from_cost_fact_v7(
        &cost,
        &context,
        credit.as_ref().map(|c| CreditSettlementAccountV3 {
            api_key_id: 7,
            credit_account_id: 8,
            account_currency: c.account_currency,
        }),
    )
    .unwrap();
    EvidenceEnvelopeV21Input {
        user_identity: crate::user::UserIdentity::try_new(5, "synthetic_user").unwrap(),
        credentials: CapturedCredentialIdentityV21 {
            api_key_credential_id: 9,
            provider: Some(CapturedProviderCredentialV21 {
                provider_id: context.components()[0].identity.provider_id,
                provider_version_id: 11,
                provider_credential_id: 12,
                credential_form: ChannelCredentialForm::ApiKey,
            }),
        },
        request_record: RequestRecordV17 {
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
                    .map(|c| c.identity.clone())
                    .collect(),
                credit,
                dispatched_at: PRICING_AT,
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
    }
}
#[test]
fn v21_four_modes_freeze_actual_credentials_cost7_and_unchanged_settlement3() {
    let mut hashes = BTreeSet::new();
    for mode in AccountingMode::ALL {
        let initial = input(mode);
        let value = EvidenceEnvelopeV21::try_new(initial.clone()).unwrap();
        assert_eq!(value, EvidenceEnvelopeV21::try_new(initial).unwrap());
        assert!(hashes.insert(value.content_digest().to_owned()));
        let json: serde_json::Value = serde_json::from_slice(value.canonical_bytes()).unwrap();
        assert_eq!(json["schema_version"], 21);
        assert_eq!(json["rating_context"]["schema_version"], 6);
        assert_eq!(json["cost_fact"]["schema_version"], 7);
        assert_eq!(json["credentials"]["api_key_credential_id"], 9);
        assert_eq!(
            json["credentials"]["provider"]["provider_credential_id"],
            12
        );
        assert!(
            !String::from_utf8(value.canonical_bytes().to_vec())
                .unwrap()
                .contains("version_no")
        );
        if mode.requires_wallet() {
            let credit = value.terminal_credit().unwrap();
            assert_eq!(credit.settlement.schema_version, 3);
            assert_eq!(credit.settlement.converted_amount_picos, Some(7));
            assert_eq!(credit.transaction.unwrap().amount_picos, -7);
            assert_eq!(credit.projection.available_amount_delta_picos, -7);
            assert_eq!(credit.projection.consumed_amount_delta_picos, 7);
        } else {
            assert!(value.terminal_credit().is_none());
        }
        let mut streamed = vec![];
        value.write_canonical(&mut streamed).unwrap();
        assert_eq!(streamed, value.canonical_bytes());
    }
}
#[test]
fn v21_actual_credential_versions_user_and_cost_participate_in_identity() {
    let source = input(AccountingMode::WalletAndCost);
    let base = EvidenceEnvelopeV21::try_new(source.clone()).unwrap();
    for change in 0..5 {
        let mut next = source.clone();
        match change {
            0 => next.credentials.api_key_credential_id += 1,
            1 => {
                next.credentials
                    .provider
                    .as_mut()
                    .unwrap()
                    .provider_credential_id += 1
            }
            2 => {
                next.credentials
                    .provider
                    .as_mut()
                    .unwrap()
                    .provider_version_id += 1
            }
            3 => {
                next.user_identity = crate::user::UserIdentity::try_new(6, "another_user").unwrap()
            }
            _ => {
                next.rating_context = Some(context(AccountingMode::WalletAndCost, 102));
                next.cost_fact = Some(
                    rate_cost_fact_v7(&next.usage_fact, next.rating_context.as_ref().unwrap())
                        .unwrap(),
                );
            }
        }
        assert_ne!(
            base.content_digest(),
            EvidenceEnvelopeV21::try_new(next).unwrap().content_digest()
        );
    }
    let mut bad = source.clone();
    bad.credentials.api_key_credential_id = 0;
    assert_eq!(
        EvidenceEnvelopeV21::try_new(bad),
        Err(EvidenceV21Error::CredentialIdentityMismatch)
    );
    let mut bad = source.clone();
    bad.credentials.provider.as_mut().unwrap().provider_id += 1;
    assert_eq!(
        EvidenceEnvelopeV21::try_new(bad),
        Err(EvidenceV21Error::CredentialIdentityMismatch)
    );
    let mut bad = source.clone();
    bad.credentials.provider = None;
    assert_eq!(
        EvidenceEnvelopeV21::try_new(bad),
        Err(EvidenceV21Error::CredentialIdentityMismatch)
    );
    let mut bad = source;
    bad.terminal_credit
        .as_mut()
        .unwrap()
        .transaction
        .as_mut()
        .unwrap()
        .amount_picos -= 1;
    assert_eq!(
        EvidenceEnvelopeV21::try_new(bad),
        Err(EvidenceV21Error::CreditSettlementMismatch)
    );
}
#[test]
fn v21_rejects_partial_or_reinterpreted_cost_graph() {
    let source = input(AccountingMode::CostOnly);
    let mut bad = source.clone();
    bad.cost_fact = None;
    assert_eq!(
        EvidenceEnvelopeV21::try_new(bad),
        Err(EvidenceV21Error::DispatchedGraphInvalid)
    );
    let mut bad = source.clone();
    bad.cost_fact = input(AccountingMode::ValuationOnly).cost_fact;
    assert_eq!(
        EvidenceEnvelopeV21::try_new(bad),
        Err(EvidenceV21Error::CostFactMismatch)
    );
    let mut bad = source.clone();
    bad.request_record.execution.as_mut().unwrap().components[0].model_version_id += 1;
    assert_eq!(
        EvidenceEnvelopeV21::try_new(bad),
        Err(EvidenceV21Error::ComponentGraphMismatch)
    );
    let mut bad = source;
    bad.request_record.execution = None;
    bad.request_record.terminal.status = EvidenceTerminalStatusV17::Rejected;
    bad.request_record.terminal.stage = EvidenceTerminalStageV17::PreDispatch;
    bad.request_record.terminal.downstream_formed = false;
    assert_eq!(
        EvidenceEnvelopeV21::try_new(bad),
        Err(EvidenceV21Error::CredentialIdentityMismatch)
    );
}
