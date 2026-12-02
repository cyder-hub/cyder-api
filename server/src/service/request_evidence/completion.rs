use tokio::sync::oneshot;

use cyder_domain::{
    cost::rate_card::CurrencyCode,
    enums::{CreditSettlementStatus, ExecutionStage, RequestRecordStatus},
    model_diagnostics::{CostCompleteness, ExactPicos},
    request_evidence::{EvidenceErrorCategory, EvidenceGapReason, RequestRecordId},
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

    pub(super) fn set_terminal(
        &mut self,
        terminal: &cyder_domain::request_evidence::facts::TerminalRecord,
    ) {
        use cyder_domain::{
            cost::rating::request::aggregate_wallet_status,
            request_evidence::facts::{PricingStatus as P, WalletSettlementStatus as W},
            statistics::request::{MoneyTotals, UsageTotals},
        };
        let input = terminal.input();
        let data = &input.data;
        let statuses = std::iter::once(data.primary_cost_status)
            .chain(input.tools.iter().map(|t| t.cost_status))
            .collect::<Vec<_>>();
        let mut money = MoneyTotals::default();
        for owner in std::iter::once(data.money()).chain(
            input
                .tools
                .iter()
                .map(|t| t.money(data.wallet_currency_code)),
        ) {
            if owner
                .accounting_flags
                .contains(cyder_domain::request_evidence::facts::AccountingFlags::COST_INCLUDED)
            {
                if let Some(currency) = owner.pricing_currency {
                    // Receipts retain known zero costs when statistics omit the empty series.
                    money.cost.entry(currency).or_default();
                }
            }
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
        let wallet = aggregate_wallet_status(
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
                        cyder_domain::request_evidence::facts::MoneyCurrency::Usd => "USD",
                        cyder_domain::request_evidence::facts::MoneyCurrency::Cny => "CNY",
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
        let usage = UsageTotals::observe_request(&owners).expect("bounded owner quantities");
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
    use cyder_database::test_support::terminal as fixture;
    use cyder_domain::{
        cost::{accounting::AccountingMode, rate_card::*, rating::request::*, rating::*},
        model::BillingScene,
        request_evidence::facts::*,
        usage::{observation::*, owners::normalize_request_usage},
    };
    #[test]
    fn completion_cost_uses_saved_primary_and_tool_money_with_one_wallet_settlement() {
        let base = fixture::input_with_tools(42000, AccountingMode::WalletAndCost, 1);
        let original = base.pricing().unwrap();
        let quantities = [
            (TOKEN_INPUT_STANDARD, 2_u64),
            (TOKEN_OUTPUT_STANDARD, 3_u64),
        ];
        let pricing = ValidatedPricingPayload::try_new(
            BillingScene::Conversation,
            None,
            PricingPayload {
                standard: Some(PriceProfile {
                    tier_mode: TierMode::None,
                    base: PriceBand {
                        min_basis_quantity: 0,
                        items: quantities
                            .iter()
                            .map(|(key, amount)| PriceItem {
                                selector: PriceSelector::Usage { key: *key },
                                unit_price: UnitPrice::Flat {
                                    amount_picos: i64::try_from(*amount).unwrap() * 1_000_000,
                                },
                                charge_trigger: None,
                            })
                            .collect(),
                    },
                    tiers: vec![],
                }),
                scheduled: None,
            },
        )
        .unwrap();
        let mut primary = original.primary().draft().clone();
        primary.card = Some(
            FrozenRateCard::try_new(
                FactId::try_new(101).unwrap(),
                MoneyCurrency::Cny,
                pricing,
                1,
                None,
                100,
            )
            .unwrap(),
        );
        let context = FrozenRequestPricing::try_new(
            100,
            FrozenOwnerPricing::try_new(primary).unwrap(),
            [(2, original.tool(2).unwrap().clone())].into(),
            Some(MoneyCurrency::Cny),
            original.fx(),
        )
        .unwrap();
        let identity = |id, role, scene, model| {
            UsageComponentIdentity::new(id, role, scene, 1, model, model + 1, "model", "upstream")
                .unwrap()
        };
        let mut primary = UsageComponentObservation::new(
            identity(
                1,
                UsageComponentRole::Primary,
                BillingScene::Conversation,
                10,
            ),
            UsageProducerProfile::OpenAiConversation,
        )
        .unwrap();
        for (key, n) in quantities {
            primary
                .observe_quantity(
                    key,
                    n,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        }
        primary.observe_terminal();
        let mut tool = UsageComponentObservation::new(
            identity(
                2,
                UsageComponentRole::HostedImageTool,
                BillingScene::HostedImageTool,
                20,
            ),
            UsageProducerProfile::HostedImageTool,
        )
        .unwrap();
        tool.observe_quantity(
            IMAGE_OUTPUT_FINAL,
            1,
            UsageQuantitySource::ProviderReported,
            UsageAccountingRole::Chargeable,
            UsageObservationSemantics::TerminalAbsolute,
        )
        .unwrap();
        tool.observe_image_result(
            ImageResultIdentity::new("actual-call", "actual-result").unwrap(),
            ImageResultClass::Final,
            ImageResultSource::ProviderResponse,
            None,
            true,
            true,
        )
        .unwrap();
        tool.observe_execution();
        tool.observe_terminal();
        let mut observation = RequestUsageObservation::default();
        observation.add_component(primary).unwrap();
        observation.add_component(tool).unwrap();
        let usage = normalize_request_usage(&observation.freeze(UsageFactFinality::Final).unwrap())
            .unwrap();
        let input = fixture::rated_input(base.terminal().input().clone(), usage, Some(context));
        assert_eq!(input.cost_debit_picos(), Some(-20));
        let (sender, _receiver) = oneshot::channel();
        let mut completion = RequestCompletionNotifier::new(
            sender,
            input.terminal().input().record.request_id.clone(),
            RequestRecordStatus::Success,
            ExecutionStage::DownstreamSend,
            true,
        );
        completion.set_terminal(input.terminal());
        let projected = &completion.cost;
        assert_eq!(projected.currency.as_ref().unwrap().as_str(), "CNY");
        assert_eq!(projected.amount_picos.unwrap().get(), 20);
        assert_eq!(projected.completeness, CostCompleteness::Complete);
        assert_eq!(projected.component_count, 2);
        assert_eq!(projected.unknown_component_count, 0);
        assert_eq!(projected.incomplete_component_count, 0);
        assert_eq!(
            projected.settlement_status,
            Some(CreditSettlementStatus::Settled)
        );
        assert_eq!(completion.usage.input_tokens, Some(2));
        assert_eq!(completion.usage.output_tokens, Some(3));
    }
}
