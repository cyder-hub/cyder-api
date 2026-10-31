use super::*;

impl RatedRequestV24 {
    /// Copies the one terminal calculation into ordinary columns. No rating or FX runs here.
    pub fn request_data(
        &self,
        record_id: FactIdV22,
        first_response_body_after_ms: Option<i64>,
        first_token_after_ms: Option<i64>,
        detail_json: DetailV22,
    ) -> RequestRecordDataV24 {
        let o = &self.primary;
        let u = o.usage;
        RequestRecordDataV24 {
            request_record_id: record_id,
            record_format_version: RECORD_FORMAT_VERSION_V24,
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
            request_transform_status: TransformStatusV23::Unknown,
            response_transform_status: TransformStatusV23::Unknown,
            detail_json,
            billing_json: self.primary_billing(),
            diagnostic_json: None,
        }
    }
    pub fn tool_rows(&self, record_id: FactIdV22) -> Vec<RequestRecordToolV24> {
        self.tools
            .iter()
            .map(|t| {
                let o = &t.owner;
                let u = o.usage;
                RequestRecordToolV24 {
                    request_record_id: record_id,
                    tool_ordinal: t.tool_ordinal,
                    tool_kind: ToolKindV24::ImageModel,
                    model_version_id: Some(t.model_version_id),
                    upstream_reported_model: None,
                    call_count: t.call_count.unwrap_or_else(|| n(0)),
                    usage_flags: UsageFlagsV24::try_new(
                        u.flags.bits()
                            | if t.call_count.is_some() {
                                UsageFlagsV24::CALL_COUNT_KNOWN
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
                    detail_json: ToolDetailV24 {
                        producer_profile: Some(t.producer_profile),
                    },
                    billing_json: o.billing.clone(),
                }
            })
            .collect()
    }
    pub fn verify_terminal(&self, terminal: &TerminalRecordV24) -> Result<(), PricingV24Error> {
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
            return Err(PricingV24Error::Context(
                "terminal differs from its calculated owners",
            ));
        }
        Ok(())
    }
    pub fn wallet_status(&self) -> WalletSettlementStatusV22 {
        aggregate_wallet_status_v24(
            std::iter::once(self.primary.wallet_settlement_status)
                .chain(self.tools.iter().map(|t| t.owner.wallet_settlement_status)),
        )
    }
    pub fn owned_size_bytes(&self) -> Result<usize, EvidenceV24Error> {
        let mut size = crate::request_evidence::v22::memory::OwnedBytesV22::new::<Self>();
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
pub fn aggregate_wallet_status_v24(
    statuses: impl IntoIterator<Item = WalletSettlementStatusV22>,
) -> WalletSettlementStatusV22 {
    use WalletSettlementStatusV22::*;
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
        use WalletSettlementStatusV22::*;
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
            assert_eq!(aggregate_wallet_status_v24(owners), expected);
        }
    }
}
