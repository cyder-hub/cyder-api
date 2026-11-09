use super::*;
use crate::request_evidence::facts::UsageFlags;
use crate::request_evidence::facts::{
    EvidenceError, FactId, RequestDataFact, RequestDetail, RequestToolFact, TerminalRecord,
    ToolDetail, ToolKind, TransformStatus, WalletSettlementStatus,
};

impl RatedRequest {
    /// Copies the one terminal calculation into ordinary columns. No rating or FX runs here.
    pub fn request_data(
        &self,
        record_id: FactId,
        first_response_body_after_ms: Option<i64>,
        first_token_after_ms: Option<i64>,
        detail_json: RequestDetail,
    ) -> RequestDataFact {
        let o = &self.primary;
        let u = o.usage;
        RequestDataFact {
            request_record_id: record_id,
            first_response_body_after_ms,
            first_token_after_ms,
            primary_usage_flags: u.flags.with_request_status(self.request_usage_status),
            primary_token_lower_bound: u.values[0],
            primary_input_tokens: u.values[1],
            primary_output_tokens: u.values[2],
            primary_uncached_input_tokens: u.values[3],
            primary_cache_read_input_tokens: u.values[4],
            primary_cache_write_input_tokens: u.values[5],
            primary_input_images: u.values[6],
            primary_output_images: u.values[7],
            primary_pricing_currency_code: o.money.pricing_currency,
            wallet_currency_code: o.money.wallet_currency,
            primary_amount_picos: o.money.amount_picos,
            primary_wallet_amount_picos: o.money.wallet_amount_picos,
            primary_usd_amount_picos: o.money.usd_amount_picos,
            primary_pricing_status: o.pricing_status,
            primary_cost_status: o.cost_status,
            primary_wallet_settlement_status: o.wallet_settlement_status,
            accounting_flags: o.money.accounting_flags,
            pricing_flags: self.primary_pricing_flags(),
            request_transform_status: TransformStatus::Unknown,
            response_transform_status: TransformStatus::Unknown,
            detail_json,
            billing_json: self.primary_billing(),
            diagnostic_json: None,
        }
    }
    pub fn tool_rows(&self, record_id: FactId) -> Vec<RequestToolFact> {
        self.tools
            .iter()
            .map(|t| {
                let o = &t.owner;
                let u = o.usage;
                RequestToolFact {
                    request_record_id: record_id,
                    tool_ordinal: t.tool_ordinal,
                    tool_kind: ToolKind::ImageModel,
                    model_version_id: Some(t.model_version_id),
                    upstream_reported_model: None,
                    call_count: t.call_count.unwrap_or_else(|| n(0)),
                    usage_flags: UsageFlags::try_new(
                        u.flags.bits()
                            | if t.call_count.is_some() {
                                UsageFlags::CALL_COUNT_KNOWN
                            } else {
                                0
                            },
                    )
                    .expect("defined flags"),
                    token_lower_bound: u.values[0],
                    input_tokens: u.values[1],
                    output_tokens: u.values[2],
                    uncached_input_tokens: u.values[3],
                    cache_read_input_tokens: u.values[4],
                    cache_write_input_tokens: u.values[5],
                    input_images: u.values[6],
                    output_images: u.values[7],
                    pricing_currency_code: o.money.pricing_currency,
                    amount_picos: o.money.amount_picos,
                    wallet_amount_picos: o.money.wallet_amount_picos,
                    usd_amount_picos: o.money.usd_amount_picos,
                    pricing_status: o.pricing_status,
                    cost_status: o.cost_status,
                    wallet_settlement_status: o.wallet_settlement_status,
                    accounting_flags: o.money.accounting_flags,
                    pricing_flags: o.pricing_flags,
                    detail_json: ToolDetail {
                        producer_profile: Some(t.producer_profile),
                    },
                    billing_json: o.billing.clone(),
                }
            })
            .collect()
    }
    pub fn verify_terminal(&self, terminal: &TerminalRecord) -> Result<(), RequestPricingError> {
        let i = terminal.input();
        let d = &i.data;
        let mut expected = self.request_data(
            d.request_record_id,
            d.first_response_body_after_ms,
            d.first_token_after_ms,
            d.detail_json.clone(),
        );
        expected.request_transform_status = d.request_transform_status;
        expected.response_transform_status = d.response_transform_status;
        expected.diagnostic_json = d.diagnostic_json.clone();
        if expected != *d
            || self.tool_rows(i.record.record_id) != i.tools
            || self.cost_debit_picos != terminal.cost_debit_picos()
        {
            return Err(RequestPricingError::Context(
                "terminal differs from its calculated owners",
            ));
        }
        Ok(())
    }
    pub fn wallet_status(&self) -> WalletSettlementStatus {
        aggregate_wallet_status(
            std::iter::once(self.primary.wallet_settlement_status)
                .chain(self.tools.iter().map(|t| t.owner.wallet_settlement_status)),
        )
    }
    pub fn owned_size_bytes(&self) -> Result<usize, EvidenceError> {
        let mut size = crate::request_evidence::facts::memory::OwnedBytes::new::<Self>();
        self.primary.billing.owned_bytes(&mut size)?;
        size.vec(&self.tools)?;
        for t in &self.tools {
            t.owner.billing.owned_bytes(&mut size)?;
        }
        size.vec(&self.fx)?;
        for f in &self.fx {
            size.vec(&f.uses)?;
            size.vec(&f.issues)?;
        }
        Ok(size.finish())
    }
}

/// A request contributes at most one uncertain exposure, independently of tool count.
pub fn aggregate_wallet_status(
    statuses: impl IntoIterator<Item = WalletSettlementStatus>,
) -> WalletSettlementStatus {
    use WalletSettlementStatus::*;
    let (mut required, mut known, mut unknown) = (false, false, false);
    for status in statuses {
        required |= status != NotRequired;
        known |= matches!(status, Settled | PartiallySettled);
        unknown |= matches!(status, Unsettled | PartiallySettled);
    }
    match (required, known, unknown) {
        (false, _, _) => NotRequired,
        (_, true, true) => PartiallySettled,
        (_, _, true) => Unsettled,
        _ => Settled,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn request_wallet_status_unions_actual_owner_exposure_once() {
        use WalletSettlementStatus::*;
        for (owners, expected) in [
            (vec![], NotRequired),
            (vec![NotRequired, NotRequired], NotRequired),
            (vec![NotRequired, Settled], Settled),
            (vec![Unsettled, Unsettled, Unsettled], Unsettled),
            (
                vec![NotRequired, PartiallySettled, PartiallySettled],
                PartiallySettled,
            ),
            (vec![Settled, Unsettled], PartiallySettled),
            (vec![Settled, Settled, Settled], Settled),
        ] {
            assert_eq!(aggregate_wallet_status(owners), expected);
        }
    }
}
