use tokio::sync::oneshot;

#[cfg(test)]
use cyder_domain::usage::v2::{
    UsageAccountingRole, UsageDirection, UsageMeasure, UsageQuantityValue,
};
use cyder_domain::{
    cost::rate_card::CurrencyCode,
    enums::{CreditSettlementStatus, ExecutionStage, RequestRecordStatus},
    model_diagnostics::{CostCompleteness, ExactPicos},
    request_evidence::{EvidenceErrorCategory, EvidenceGapReason, RequestRecordId},
};
#[cfg(test)]
use cyder_domain::{
    cost::rating::v4::{CostComponentStatusV4, CostFactStatusV4},
    request_evidence::{v17::EvidenceEnvelopeV17, v18::EvidenceEnvelopeV18},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequestCompletionCostApplicability {
    NotApplicable,
    Applicable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RequestCompletionCost {
    pub(crate) applicability: RequestCompletionCostApplicability,
    pub(crate) currency: Option<CurrencyCode>,
    pub(crate) amount_picos: Option<ExactPicos>,
    pub(crate) completeness: CostCompleteness,
    pub(crate) component_count: u16,
    pub(crate) unknown_component_count: u16,
    pub(crate) incomplete_component_count: u16,
    pub(crate) settlement_status: Option<CreditSettlementStatus>,
}

impl RequestCompletionCost {
    fn not_applicable() -> Self {
        Self {
            applicability: RequestCompletionCostApplicability::NotApplicable,
            currency: None,
            amount_picos: None,
            completeness: CostCompleteness::Complete,
            component_count: 0,
            unknown_component_count: 0,
            incomplete_component_count: 0,
            settlement_status: None,
        }
    }

    fn unknown() -> Self {
        Self {
            applicability: RequestCompletionCostApplicability::Applicable,
            currency: None,
            amount_picos: None,
            completeness: CostCompleteness::Unknown,
            component_count: 0,
            unknown_component_count: 0,
            incomplete_component_count: 0,
            settlement_status: None,
        }
    }

    #[cfg(test)]
    fn from_envelope(envelope: &EvidenceEnvelopeV17) -> Self {
        Self::from_parts(
            envelope.request_record().execution.is_some(),
            envelope
                .rating_context()
                .map(|context| context.account_currency().clone()),
            envelope.cost_fact(),
            envelope
                .terminal_credit()
                .map(|terminal| &terminal.settlement),
        )
    }

    #[cfg(test)]
    fn from_envelope_v18(envelope: &EvidenceEnvelopeV18) -> Self {
        Self::from_parts(
            envelope.request_record().execution.is_some(),
            envelope
                .rating_context()
                .map(|context| context.account_currency().clone()),
            envelope.cost_fact().map(|cost| cost.calculation_fact()),
            envelope
                .terminal_credit()
                .map(|terminal| &terminal.settlement),
        )
    }

    #[cfg(test)]
    fn from_envelope_v19(
        envelope: &cyder_domain::request_evidence::v19::EvidenceEnvelopeV19,
    ) -> Self {
        use cyder_domain::cost::rating::v6::CostComponentStatusV6;
        if envelope.request_record().execution.is_none() {
            return Self::not_applicable();
        }
        let Some(cost) = envelope.cost_fact() else {
            return Self::unknown();
        };
        let single_currency = match cost.original_currency_subtotals() {
            [subtotal] => Some(subtotal),
            _ => None,
        };
        let amount_picos = single_currency
            .and_then(|subtotal| ExactPicos::try_new(i128::from(subtotal.amount_picos)).ok());
        let unknown_component_count = u16::try_from(
            cost.components()
                .iter()
                .filter(|component| component.adjusted_amount_picos.is_none())
                .count(),
        )
        .unwrap_or(u16::MAX);
        let incomplete_component_count = u16::try_from(
            cost.components()
                .iter()
                .filter(|component| component.status != CostComponentStatusV6::Rated)
                .count(),
        )
        .unwrap_or(u16::MAX);
        Self {
            applicability: RequestCompletionCostApplicability::Applicable,
            currency: single_currency.map(|subtotal| subtotal.currency.clone()),
            amount_picos,
            completeness: if amount_picos.is_none() {
                CostCompleteness::Unknown
            } else if incomplete_component_count == 0 {
                CostCompleteness::Complete
            } else {
                CostCompleteness::Partial
            },
            component_count: u16::try_from(cost.components().len()).unwrap_or(u16::MAX),
            unknown_component_count,
            incomplete_component_count,
            settlement_status: envelope
                .terminal_credit()
                .map(|terminal| terminal.settlement.status),
        }
    }
    #[cfg(test)]
    fn from_envelope_v21(
        envelope: &cyder_domain::request_evidence::v21::EvidenceEnvelopeV21,
    ) -> Self {
        use cyder_domain::cost::rating::v7::CostComponentStatusV7;
        if envelope.request_record().execution.is_none() {
            return Self::not_applicable();
        }
        let Some(cost) = envelope.cost_fact() else {
            return Self::unknown();
        };
        let single_currency = match cost.original_currency_subtotals() {
            [subtotal] => Some(subtotal),
            _ => None,
        };
        let amount_picos = single_currency
            .and_then(|subtotal| ExactPicos::try_new(i128::from(subtotal.amount_picos)).ok());
        let unknown_component_count = u16::try_from(
            cost.components()
                .iter()
                .filter(|component| component.adjusted_amount_picos.is_none())
                .count(),
        )
        .unwrap_or(u16::MAX);
        let incomplete_component_count = u16::try_from(
            cost.components()
                .iter()
                .filter(|component| component.status != CostComponentStatusV7::Rated)
                .count(),
        )
        .unwrap_or(u16::MAX);
        Self {
            applicability: RequestCompletionCostApplicability::Applicable,
            currency: single_currency.map(|subtotal| subtotal.currency.clone()),
            amount_picos,
            completeness: if amount_picos.is_none() {
                CostCompleteness::Unknown
            } else if incomplete_component_count == 0 {
                CostCompleteness::Complete
            } else {
                CostCompleteness::Partial
            },
            component_count: u16::try_from(cost.components().len()).unwrap_or(u16::MAX),
            unknown_component_count,
            incomplete_component_count,
            settlement_status: envelope
                .terminal_credit()
                .map(|terminal| terminal.settlement.status),
        }
    }

    #[cfg(test)]
    fn from_parts(
        dispatched: bool,
        currency: Option<cyder_domain::cost::rate_card::CurrencyCode>,
        cost: Option<&cyder_domain::cost::rating::v4::CostFactV4>,
        settlement: Option<&cyder_domain::credit::settlement_v2::CreditSettlementDraftV2>,
    ) -> Self {
        if !dispatched {
            return Self::not_applicable();
        }
        let Some(currency) = currency else {
            return Self::unknown();
        };
        let Some(cost) = cost else {
            return Self {
                currency: Some(currency),
                ..Self::unknown()
            };
        };
        let component_count = u16::try_from(cost.components().len()).unwrap_or(u16::MAX);
        let unknown_component_count = u16::try_from(
            cost.components()
                .iter()
                .filter(|component| component.adjusted_amount_picos.is_none())
                .count(),
        )
        .unwrap_or(u16::MAX);
        let incomplete_component_count = u16::try_from(
            cost.components()
                .iter()
                .filter(|component| {
                    !matches!(
                        component.status,
                        CostComponentStatusV4::Rated | CostComponentStatusV4::Free
                    )
                })
                .count(),
        )
        .unwrap_or(u16::MAX);
        let amount_picos = settlement
            .and_then(|settlement| settlement.converted_amount_picos)
            .or_else(|| (cost.status() == CostFactStatusV4::NotBillable).then_some(0))
            .and_then(|amount| ExactPicos::try_new(i128::from(amount)).ok());
        let settlement_status = settlement.map(|settlement| settlement.status);
        let completeness = match (cost.status(), settlement_status, amount_picos) {
            (CostFactStatusV4::NotBillable, None, Some(_))
            | (CostFactStatusV4::Rated, Some(CreditSettlementStatus::Settled), Some(_)) => {
                CostCompleteness::Complete
            }
            (_, _, Some(_)) => CostCompleteness::Partial,
            _ => CostCompleteness::Unknown,
        };
        Self {
            applicability: RequestCompletionCostApplicability::Applicable,
            currency: Some(currency),
            amount_picos,
            completeness,
            component_count,
            unknown_component_count,
            incomplete_component_count,
            settlement_status,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequestCompletionPersistence {
    Inserted,
    AlreadyPersisted,
    Failed {
        reason: EvidenceGapReason,
        error_category: Option<EvidenceErrorCategory>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RequestCompletionReceipt {
    pub(crate) request_id: RequestRecordId,
    pub(crate) request_status: RequestRecordStatus,
    pub(crate) terminal_stage: ExecutionStage,
    pub(crate) cost: RequestCompletionCost,
    pub(crate) usage: RequestCompletionUsage,
    pub(crate) persistence: RequestCompletionPersistence,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct RequestCompletionUsage {
    pub(crate) input_tokens: Option<u64>,
    pub(crate) output_tokens: Option<u64>,
}

impl RequestCompletionUsage {
    #[cfg(test)]
    fn from_envelope(envelope: &EvidenceEnvelopeV17) -> Self {
        Self::from_usage_fact(envelope.usage_fact())
    }

    #[cfg(test)]
    fn from_usage_fact(fact: &cyder_domain::usage::v2::RequestUsageFact) -> Self {
        fn total(
            fact: &cyder_domain::usage::v2::RequestUsageFact,
            direction: UsageDirection,
        ) -> Option<u64> {
            let mut seen = false;
            let mut sum = 0_u64;
            for quantity in fact
                .components()
                .iter()
                .flat_map(|component| component.quantities())
                .filter(|quantity| {
                    quantity.accounting_role == UsageAccountingRole::Chargeable
                        && quantity.key.measure == UsageMeasure::Token
                        && quantity.key.direction == direction
                })
            {
                seen = true;
                match quantity.value {
                    UsageQuantityValue::Known { quantity, .. } => {
                        sum = sum.checked_add(quantity)?
                    }
                    UsageQuantityValue::Unknown { .. } => return None,
                    UsageQuantityValue::NotApplicable => {}
                }
            }
            seen.then_some(sum)
        }
        Self {
            input_tokens: total(fact, UsageDirection::Input),
            output_tokens: total(fact, UsageDirection::Output),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum RequestCompletionSubscriptionError {
    #[error("request is not a formal diagnostic")]
    NotDiagnostic,
    #[error("request completion receipt is already subscribed")]
    AlreadySubscribed,
    #[error("request is already terminal")]
    AlreadyTerminal,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub(crate) enum RequestCompletionWaitError {
    #[error("request completion receipt deadline exceeded")]
    DeadlineExceeded,
    #[error("request completion receipt sender was dropped")]
    SenderDropped,
}

#[derive(Debug)]
pub(crate) struct RequestCompletionReceiver {
    receiver: oneshot::Receiver<RequestCompletionReceipt>,
}

impl RequestCompletionReceiver {
    pub(super) fn new(receiver: oneshot::Receiver<RequestCompletionReceipt>) -> Self {
        Self { receiver }
    }

    pub(crate) async fn wait_until(
        self,
        deadline: tokio::time::Instant,
    ) -> Result<RequestCompletionReceipt, RequestCompletionWaitError> {
        match tokio::time::timeout_at(deadline, self.receiver).await {
            Ok(Ok(receipt)) => Ok(receipt),
            Ok(Err(_)) => Err(RequestCompletionWaitError::SenderDropped),
            Err(_) => Err(RequestCompletionWaitError::DeadlineExceeded),
        }
    }
}

pub(crate) struct RequestCompletionNotifier {
    sender: Option<oneshot::Sender<RequestCompletionReceipt>>,
    request_id: RequestRecordId,
    request_status: RequestRecordStatus,
    terminal_stage: ExecutionStage,
    cost: RequestCompletionCost,
    usage: RequestCompletionUsage,
    fallback_reason: EvidenceGapReason,
    fallback_category: Option<EvidenceErrorCategory>,
}

impl RequestCompletionNotifier {
    pub(super) fn new(
        sender: oneshot::Sender<RequestCompletionReceipt>,
        request_id: RequestRecordId,
        request_status: RequestRecordStatus,
        terminal_stage: ExecutionStage,
        dispatched: bool,
    ) -> Self {
        Self {
            sender: Some(sender),
            request_id,
            request_status,
            terminal_stage,
            cost: if dispatched {
                RequestCompletionCost::unknown()
            } else {
                RequestCompletionCost::not_applicable()
            },
            usage: RequestCompletionUsage::default(),
            fallback_reason: EvidenceGapReason::FreezeInvalid,
            fallback_category: Some(EvidenceErrorCategory::Validation),
        }
    }

    #[cfg(test)]
    pub(super) fn set_envelope(&mut self, envelope: &EvidenceEnvelopeV17) {
        self.cost = RequestCompletionCost::from_envelope(envelope);
        self.usage = RequestCompletionUsage::from_envelope(envelope);
        self.fallback_reason = EvidenceGapReason::WorkerPanicked;
        self.fallback_category = Some(EvidenceErrorCategory::Invariant);
    }

    #[cfg(test)]
    pub(super) fn set_envelope_v18(&mut self, envelope: &EvidenceEnvelopeV18) {
        self.cost = RequestCompletionCost::from_envelope_v18(envelope);
        self.usage = RequestCompletionUsage::from_usage_fact(envelope.usage_fact());
        self.fallback_reason = EvidenceGapReason::WorkerPanicked;
        self.fallback_category = Some(EvidenceErrorCategory::Invariant);
    }

    #[cfg(test)]
    pub(super) fn set_envelope_v19(
        &mut self,
        envelope: &cyder_domain::request_evidence::v19::EvidenceEnvelopeV19,
    ) {
        self.cost = RequestCompletionCost::from_envelope_v19(envelope);
        self.usage = RequestCompletionUsage::from_usage_fact(envelope.usage_fact());
        self.fallback_reason = EvidenceGapReason::WorkerPanicked;
        self.fallback_category = Some(EvidenceErrorCategory::Invariant);
    }
    #[cfg(test)]
    pub(super) fn set_envelope_v21(
        &mut self,
        envelope: &cyder_domain::request_evidence::v21::EvidenceEnvelopeV21,
    ) {
        self.cost = RequestCompletionCost::from_envelope_v21(envelope);
        self.usage = RequestCompletionUsage::from_usage_fact(envelope.usage_fact());
        self.fallback_reason = EvidenceGapReason::WorkerPanicked;
        self.fallback_category = Some(EvidenceErrorCategory::Invariant);
    }

    pub(super) fn set_terminal_v24(
        &mut self,
        terminal: &cyder_domain::request_evidence::v24::TerminalRecordV24,
    ) {
        use cyder_domain::{
            cost::rating::v24::aggregate_wallet_status_v24,
            request_evidence::v22::{PricingStatusV22 as P, WalletSettlementStatusV22 as W},
            statistics::v24::{MoneyTotalsV24, UsageTotalsV24},
        };
        let input = terminal.input();
        let data = &input.data;
        let statuses = std::iter::once(data.primary_cost_status)
            .chain(input.tools.iter().map(|t| t.cost_status))
            .collect::<Vec<_>>();
        let mut money = MoneyTotalsV24::default();
        for owner in std::iter::once(data.money()).chain(
            input
                .tools
                .iter()
                .map(|t| t.money(data.wallet_currency_code)),
        ) {
            money.observe(owner).expect("bounded validated owner sums");
        }
        let subtotal = if money.cost.len() == 1 {
            money.cost.first_key_value()
        } else {
            None
        };
        let incomplete = statuses
            .iter()
            .filter(|s| !matches!(s, P::Rated | P::NotBillable))
            .count();
        let unknown = statuses
            .iter()
            .filter(|s| matches!(s, P::Unrated | P::RatingFailed))
            .count();
        let wallet = aggregate_wallet_status_v24(
            std::iter::once(data.primary_wallet_settlement_status)
                .chain(input.tools.iter().map(|t| t.wallet_settlement_status)),
        );
        self.cost = if input.record.upstream_request_sent_after_ms.is_none() {
            RequestCompletionCost::not_applicable()
        } else {
            RequestCompletionCost {
                applicability: RequestCompletionCostApplicability::Applicable,
                currency: subtotal.map(|(c, _)| {
                    CurrencyCode::parse(match c {
                        cyder_domain::request_evidence::v22::MoneyCurrencyV22::Usd => "USD",
                        cyder_domain::request_evidence::v22::MoneyCurrencyV22::Cny => "CNY",
                    })
                    .expect("native currency")
                }),
                amount_picos: subtotal.map(|(_, a)| {
                    ExactPicos::try_new(a.original_picos).expect("bounded native picos")
                }),
                completeness: if incomplete == 0 {
                    CostCompleteness::Complete
                } else if unknown == statuses.len() {
                    CostCompleteness::Unknown
                } else {
                    CostCompleteness::Partial
                },
                component_count: u16::try_from(statuses.len()).unwrap_or(u16::MAX),
                unknown_component_count: u16::try_from(unknown).unwrap_or(u16::MAX),
                incomplete_component_count: u16::try_from(incomplete).unwrap_or(u16::MAX),
                settlement_status: match wallet {
                    W::NotRequired => None,
                    W::Settled => Some(CreditSettlementStatus::Settled),
                    W::PartiallySettled => Some(CreditSettlementStatus::PartiallySettled),
                    W::Unsettled => Some(CreditSettlementStatus::Unsettled),
                },
            }
        };
        let owners = std::iter::once(data.usage())
            .chain(input.tools.iter().map(|t| t.usage()))
            .collect::<Vec<_>>();
        let usage = UsageTotalsV24::observe_request(&owners).expect("bounded owner quantities");
        let quantity = |index: usize| {
            let q = usage.quantities[index];
            (q.known_samples > 0)
                .then(|| u64::try_from(q.known_sum).ok())
                .flatten()
        };
        self.usage = RequestCompletionUsage {
            input_tokens: quantity(1),
            output_tokens: quantity(2),
        };
        self.fallback_reason = EvidenceGapReason::WorkerPanicked;
        self.fallback_category = Some(EvidenceErrorCategory::Invariant);
    }

    pub(super) fn complete(mut self, persistence: RequestCompletionPersistence) {
        self.send(persistence);
    }

    fn send(&mut self, persistence: RequestCompletionPersistence) {
        let Some(sender) = self.sender.take() else {
            return;
        };
        let _ = sender.send(RequestCompletionReceipt {
            request_id: self.request_id.clone(),
            request_status: self.request_status,
            terminal_stage: self.terminal_stage,
            cost: self.cost.clone(),
            usage: self.usage,
            persistence,
        });
    }
}

impl Drop for RequestCompletionNotifier {
    fn drop(&mut self) {
        self.send(RequestCompletionPersistence::Failed {
            reason: self.fallback_reason,
            error_category: self.fallback_category,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cyder_domain::{
        channel::{ApiRequestContractId, ChannelApiId, ChannelApiIdentity, ChannelType},
        cost::{
            rate_card::v2::{
                PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2, PricingPayloadV2,
                UnitPriceV2, ValidatedPricingPayloadV2,
            },
            rating::v4::{
                ComponentBillingContextV3, ComponentRatingContextV3, FrozenFxConversionV2,
                FrozenRateCardV2, RatingContextV3, rate_cost_fact_v4,
            },
        },
        credit::settlement_v2::TerminalCreditSettlementDraftV2,
        enums::{AccountCurrency, DownstreamProtocol, RequestOperation},
        model::BillingScene,
        request_evidence::v17::{
            CreditAccountSnapshotV17, EvidenceEnvelopeV17Input, EvidenceTerminalStageV17,
            EvidenceTerminalStatusV17, EvidenceTerminalV17, ExecutionSnapshotV17, RequestRecordV17,
        },
        usage::v2::{
            IMAGE_OUTPUT_FINAL, RequestUsageObservation, TOKEN_INPUT_STANDARD,
            TOKEN_OUTPUT_STANDARD, UsageAccountingRole, UsageComponentIdentity,
            UsageComponentObservation, UsageComponentRole, UsageFactFinality,
            UsageObservationSemantics, UsageProducerProfileV2, UsageQuantityKey,
            UsageQuantitySource,
        },
    };

    fn flat_rate_card(
        rate_card_id: i64,
        scene: BillingScene,
        items: &[(UsageQuantityKey, i64)],
    ) -> FrozenRateCardV2 {
        let pricing = ValidatedPricingPayloadV2::try_new(
            scene,
            PricingPayloadV2 {
                standard: Some(PriceProfileV2 {
                    tier_basis: None,
                    base: PriceBandV2 {
                        min_basis_quantity: 0,
                        items: items
                            .iter()
                            .map(|(key, amount_picos)| PriceItemV2 {
                                selector: PriceSelectorV2::Usage { key: *key },
                                unit_price: UnitPriceV2::Flat {
                                    amount_picos: *amount_picos,
                                    pricing_quantity: 1,
                                },
                                charge_trigger: None,
                            })
                            .collect(),
                    },
                    tiers: Vec::new(),
                }),
                scheduled: None,
            },
        )
        .unwrap();
        FrozenRateCardV2::try_new(
            rate_card_id,
            rate_card_id + 1,
            1,
            0,
            CurrencyCode::parse("CNY").unwrap(),
            pricing,
            scene,
        )
        .unwrap()
    }

    #[test]
    fn completion_cost_uses_the_single_settlement_for_primary_and_hosted_tool_components() {
        let request_id = "14000000-0000-4000-8000-000000000001";
        let primary_identity = UsageComponentIdentity::new(
            1,
            UsageComponentRole::Primary,
            BillingScene::Conversation,
            1,
            10,
            11,
            "host",
            "host-upstream",
        )
        .unwrap();
        let tool_identity = UsageComponentIdentity::new(
            2,
            UsageComponentRole::HostedImageTool,
            BillingScene::HostedImageTool,
            1,
            20,
            21,
            "tool",
            "tool-upstream",
        )
        .unwrap();
        let mut primary = UsageComponentObservation::new(
            primary_identity.clone(),
            UsageProducerProfileV2::OpenAiConversation,
        )
        .unwrap();
        for (key, quantity) in [(TOKEN_INPUT_STANDARD, 2), (TOKEN_OUTPUT_STANDARD, 3)] {
            primary
                .observe_quantity(
                    key,
                    quantity,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        }
        primary.observe_terminal();
        let mut tool = UsageComponentObservation::new(
            tool_identity.clone(),
            UsageProducerProfileV2::HostedImageTool,
        )
        .unwrap();
        tool.observe_quantity(
            IMAGE_OUTPUT_FINAL,
            1,
            UsageQuantitySource::GatewayObserved,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
        tool.observe_terminal();
        let mut observation = RequestUsageObservation::default();
        observation.add_component(primary).unwrap();
        observation.add_component(tool).unwrap();
        let usage = observation.freeze(UsageFactFinality::Final).unwrap();

        let currency = CurrencyCode::parse("CNY").unwrap();
        let primary_context = ComponentRatingContextV3::try_new(
            primary_identity.clone(),
            ComponentBillingContextV3::Metered {
                rate_card: Some(flat_rate_card(
                    100,
                    BillingScene::Conversation,
                    &[(TOKEN_INPUT_STANDARD, 2), (TOKEN_OUTPUT_STANDARD, 3)],
                )),
                adjustment: None,
            },
            Some(FrozenFxConversionV2::identity(currency.clone())),
            &currency,
            100,
        )
        .unwrap();
        let tool_context = ComponentRatingContextV3::try_new(
            tool_identity.clone(),
            ComponentBillingContextV3::Metered {
                rate_card: Some(flat_rate_card(
                    200,
                    BillingScene::HostedImageTool,
                    &[(IMAGE_OUTPUT_FINAL, 7)],
                )),
                adjustment: None,
            },
            Some(FrozenFxConversionV2::identity(currency.clone())),
            &currency,
            100,
        )
        .unwrap();
        let rating = RatingContextV3::try_new(
            request_id,
            100,
            currency,
            vec![primary_context, tool_context],
        )
        .unwrap();
        let cost = rate_cost_fact_v4(&usage, &rating).unwrap();
        let terminal_credit = TerminalCreditSettlementDraftV2::from_cost_fact(
            50,
            60,
            AccountCurrency::Cny,
            &cost,
            &rating,
        )
        .unwrap();
        let record = RequestRecordV17::try_new(RequestRecordV17 {
            request_id: RequestRecordId::parse(request_id).unwrap(),
            api_key_id: 50,
            operation: RequestOperation::Conversation,
            downstream_protocol: DownstreamProtocol::Responses,
            execution: Some(ExecutionSnapshotV17 {
                actual_api: ChannelApiIdentity {
                    channel_type: ChannelType::Openai,
                    api_id: ChannelApiId::Responses,
                },
                request_contract: ApiRequestContractId::Responses,
                components: vec![primary_identity, tool_identity],
                credit: Some(CreditAccountSnapshotV17 {
                    api_key_id: 50,
                    credit_account_id: 60,
                    account_currency: AccountCurrency::Cny,
                    verified_at: 90,
                }),
                dispatched_at: 100,
            }),
            terminal: EvidenceTerminalV17 {
                status: EvidenceTerminalStatusV17::Succeeded,
                stage: EvidenceTerminalStageV17::DownstreamDelivery,
                downstream_formed: true,
            },
        })
        .unwrap();
        let envelope = EvidenceEnvelopeV17::try_new(EvidenceEnvelopeV17Input {
            request_record: record,
            usage_fact: usage,
            rating_context: Some(rating),
            cost_fact: Some(cost),
            terminal_credit,
            diagnostics: Vec::new(),
            artifact_initial_manifests: Vec::new(),
        })
        .unwrap();

        let projected = RequestCompletionCost::from_envelope(&envelope);
        assert_eq!(projected.currency.unwrap().as_str(), "CNY");
        assert_eq!(projected.amount_picos.unwrap().get(), 20);
        assert_eq!(projected.completeness, CostCompleteness::Complete);
        assert_eq!(projected.component_count, 2);
        assert_eq!(projected.unknown_component_count, 0);
        assert_eq!(projected.incomplete_component_count, 0);
        assert_eq!(
            projected.settlement_status,
            Some(CreditSettlementStatus::Settled)
        );
        let usage = RequestCompletionUsage::from_envelope(&envelope);
        assert_eq!(usage.input_tokens, Some(2));
        assert_eq!(usage.output_tokens, Some(3));
    }
}
