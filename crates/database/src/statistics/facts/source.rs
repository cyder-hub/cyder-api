//! Native ordinary summaries plus explicitly selected owner usage. No legacy graph.
pub(in crate::statistics) mod batch;
pub(super) mod query;
use super::{
    FactSnapshot, PersistenceError, integrity,
    native::{NativeFactV22, NativeRowV22},
};
pub(in crate::statistics) use batch::load_batch;
use cyder_domain::{
    channel::ChannelApiId,
    cost::rate_card::CurrencyCode,
    credit::AccountCurrency,
    enums::*,
    request_evidence::v22::*,
    statistics::{
        KnownQuantity, TokenTotals, operations::*, quality::*,
        self_statistics::SelfStatisticsWalletObservation, v22::*,
    },
    usage::{
        v2::{UsageFactCompleteness, UsageFactFinality},
        v22::{UsageSummaryV22, summarize_billing_usage_v22},
    },
};
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
fn closed<T: DeserializeOwned>(value: &str) -> Result<T, PersistenceError> {
    serde_json::from_value(serde_json::Value::String(value.to_owned()))
        .map_err(|_| integrity("invalid closed native statistics dimension"))
}
fn amount(value: Option<i64>) -> Result<Option<NonnegativeV22>, PersistenceError> {
    value
        .map(|n| NonnegativeV22::try_new(n).map_err(integrity))
        .transpose()
}
fn observation(
    usd: Option<i64>,
    status: PricingStatusV22,
    flags: u8,
    uncertain: bool,
) -> Result<OperationsMoneyObservation, PersistenceError> {
    if flags > 3 {
        return Err(integrity("invalid native pricing flags"));
    }
    if status == PricingStatusV22::NotBillable && usd != Some(0) {
        return Err(integrity(
            "non-billable native USD summary must be explicit zero",
        ));
    }
    let result = OperationsMoneyObservation {
        amount: if status == PricingStatusV22::NotBillable {
            OperationsMoneyAmount::Excluded(OperationsMoneyExclusion::Policy)
        } else {
            OperationsMoneyAmount::RecordedUsd { picos: usd, status }
        },
        gaps: OperationsMoneyGaps {
            unpriced: flags & 1 != 0,
            unknown_usage: flags & 2 != 0,
            uncertain_settlement: uncertain,
            ..Default::default()
        },
    };
    result.validate().map_err(integrity)?;
    Ok(result)
}
fn split(
    total: Option<i64>,
    tool: Option<i64>,
    primary_status: PricingStatusV22,
) -> Result<Option<i64>, PersistenceError> {
    let primary = match primary_status {
        PricingStatusV22::NotBillable => Some(0),
        PricingStatusV22::Unrated | PricingStatusV22::RatingFailed => None,
        _ => total
            .map(|n| {
                n.checked_sub(tool.unwrap_or(0))
                    .filter(|n| *n >= 0)
                    .ok_or_else(|| integrity("native USD share exceeds request"))
            })
            .transpose()?,
    };
    let sum = primary
        .unwrap_or(0)
        .checked_add(tool.unwrap_or(0))
        .ok_or_else(|| integrity("native USD share overflow"))?;
    if total.is_some_and(|n| n != sum) || total.is_none() && sum != 0 {
        return Err(integrity("native USD shares do not conserve request total"));
    }
    Ok(primary)
}
fn wallet_status(status: WalletSettlementStatusV22, whole_request: bool) -> PricingStatusV22 {
    match status {
        WalletSettlementStatusV22::NotRequired => PricingStatusV22::NotBillable,
        WalletSettlementStatusV22::Settled => PricingStatusV22::Rated,
        WalletSettlementStatusV22::PartiallySettled => PricingStatusV22::PartiallyRated,
        WalletSettlementStatusV22::Unsettled => {
            if whole_request {
                PricingStatusV22::PartiallyRated
            } else {
                PricingStatusV22::Unrated
            }
        }
    }
}
fn uncertain(status: WalletSettlementStatusV22) -> bool {
    matches!(
        status,
        WalletSettlementStatusV22::PartiallySettled | WalletSettlementStatusV22::Unsettled
    )
}
fn request_money(
    source: Option<i64>,
    currency: Option<&str>,
    observation: &OperationsMoneyObservation,
) -> Result<OperationsMoneyTotals, PersistenceError> {
    let mut result = OperationsMoneyTotals::from_observations([observation]).map_err(integrity)?;
    if let Some(value) = source {
        if value < 0 {
            return Err(integrity("negative native monetary summary"));
        }
        if let Some(currency) = currency {
            result.source_picos.insert(
                CurrencyCode::parse(currency).map_err(integrity)?,
                i128::from(value),
            );
            result.known_source_components = u64::from(!matches!(
                observation.amount,
                OperationsMoneyAmount::Excluded(_)
            ));
        } else if value != 0 {
            return Err(integrity("native source amount has no currency"));
        }
    }
    Ok(result)
}
fn owner(
    model: OperationsFrozenIdentity,
    provider: OperationsFrozenIdentity,
    usage: Option<&[UsageV22]>,
    status: Option<UsageStatusV22>,
    valuation: OperationsMoneyObservation,
    cost: OperationsMoneyObservation,
    wallet_usd: OperationsMoneyObservation,
) -> Result<OwnerStatisticsV22, PersistenceError> {
    model.validate().map_err(integrity)?;
    provider.validate().map_err(integrity)?;
    let mut summary = None;
    let mut tokens = TokenTotals::default();
    let mut quantities = BTreeMap::new();
    if let Some((usage, status)) = usage.zip(status) {
        let value = summarize_billing_usage_v22(usage, status).map_err(integrity)?;
        tokens = billing_token_totals_v22(usage, &value).map_err(integrity)?;
        summary = Some(RequestUsageTotalsV22::observe(&value).map_err(integrity)?);
        for q in usage
            .iter()
            .filter(|q| q.accounting_role == Some(BillingUsageRoleV22::Chargeable))
        {
            quantities
                .entry(q.dimension())
                .or_insert_with(KnownQuantity::default)
                .add(q.quantity.map(|n| n.get() as u64))
                .map_err(integrity)?;
        }
    }
    Ok(OwnerStatisticsV22 {
        model,
        provider,
        usage: summary,
        tokens,
        quantities,
        valuation,
        cost,
        wallet_usd,
    })
}
pub(super) fn assemble(fact: NativeFactV22) -> Result<FactSnapshot, PersistenceError> {
    let _performance = crate::runtime::observation::DatabaseObservationScope::phase(
        crate::runtime::observation::DatabaseObservationPhase::SourceAssembly,
    );
    #[cfg(any(test, feature = "test-support"))]
    let _measurement = crate::runtime::measurement::measure_source_assembly();
    let NativeFactV22 { row, billing } = fact;
    let NativeRowV22 {
        summary: s,
        tool_provider_id,
        tool_provider_name,
        ..
    } = row;
    let r = &s.record;
    let d = &s.data;
    let t = &s.tool;
    let status: RequestRecordStatus = closed(&r.status)?;
    let mode: ActualResponseMode = closed(&r.actual_response_mode)?;
    let operation: RequestOperation = closed(&r.operation)?;
    let outcome: UpstreamOutcome = closed(&r.upstream_outcome)?;
    let api_id: Option<ChannelApiId> = r.api_id.as_deref().map(closed).transpose()?;
    let usage_status: Option<UsageStatusV22> = d.usage_status.as_deref().map(closed).transpose()?;
    let p_status: PricingStatusV22 = closed(
        t.primary_pricing_status
            .as_deref()
            .unwrap_or(&d.pricing_status),
    )?;
    let c_status: PricingStatusV22 =
        closed(t.primary_cost_status.as_deref().unwrap_or(&d.cost_status))?;
    let w_status: WalletSettlementStatusV22 = closed(
        t.primary_wallet_settlement_status
            .as_deref()
            .unwrap_or(&d.wallet_settlement_status),
    )?;
    let price_status: PricingStatusV22 = closed(&d.pricing_status)?;
    let cost_status: PricingStatusV22 = closed(&d.cost_status)?;
    let wallet: WalletSettlementStatusV22 = closed(&d.wallet_settlement_status)?;
    let p_flags = u8::try_from(d.primary_pricing_issue_flags)
        .map_err(|_| integrity("native pricing flags"))?;
    let t_flags = t
        .tool_pricing_issue_flags
        .map(u8::try_from)
        .transpose()
        .map_err(|_| integrity("native tool pricing flags"))?
        .unwrap_or(0);
    if p_flags > 3 || t_flags > 3 {
        return Err(integrity("invalid native pricing flags"));
    }
    let has_tool = t.tool_model_version_id.is_some();
    let primary_price = if has_tool {
        split(
            d.pricing_usd_amount_picos,
            t.tool_pricing_usd_amount_picos,
            p_status,
        )?
    } else {
        d.pricing_usd_amount_picos
    };
    let primary_cost = if has_tool {
        split(
            d.cost_usd_amount_picos,
            t.tool_cost_usd_amount_picos,
            c_status,
        )?
    } else {
        d.cost_usd_amount_picos
    };
    let primary_wallet = if has_tool {
        split(
            d.wallet_usd_amount_picos,
            t.tool_wallet_usd_amount_picos,
            wallet_status(w_status, false),
        )?
    } else {
        d.wallet_usd_amount_picos
    };
    let primary = if let Some(id) = r.model_id {
        Some(owner(
            OperationsFrozenIdentity {
                id,
                name: s.display.physical_model_name.clone(),
            },
            OperationsFrozenIdentity {
                id: r
                    .provider_id
                    .ok_or_else(|| integrity("primary provider identity missing"))?,
                name: s.display.provider_name.clone(),
            },
            billing.as_ref().map(|b| b.usage.as_slice()),
            usage_status,
            observation(
                primary_price,
                p_status,
                if p_status == PricingStatusV22::NotBillable {
                    0
                } else {
                    p_flags
                },
                false,
            )?,
            observation(
                primary_cost,
                c_status,
                if c_status == PricingStatusV22::NotBillable {
                    0
                } else {
                    p_flags
                },
                false,
            )?,
            observation(
                primary_wallet,
                if has_tool {
                    wallet_status(w_status, false)
                } else {
                    wallet_status(w_status, true)
                },
                if w_status == WalletSettlementStatusV22::NotRequired {
                    0
                } else {
                    p_flags
                },
                uncertain(w_status),
            )?,
        )?)
    } else {
        None
    };
    let tool_cost_status = t
        .tool_cost_status
        .as_deref()
        .map(closed::<PricingStatusV22>)
        .transpose()?;
    let tool_wallet_status = t
        .tool_wallet_settlement_status
        .as_deref()
        .map(closed::<WalletSettlementStatusV22>)
        .transpose()?;
    let tool = if has_tool {
        let ts: PricingStatusV22 = closed(
            t.tool_pricing_status
                .as_deref()
                .ok_or_else(|| integrity("tool price status missing"))?,
        )?;
        let cs = tool_cost_status.ok_or_else(|| integrity("tool cost status missing"))?;
        let ws = tool_wallet_status.ok_or_else(|| integrity("tool wallet status missing"))?;
        Some(owner(
            OperationsFrozenIdentity {
                id: s
                    .display
                    .tool_model_id
                    .ok_or_else(|| integrity("tool model missing"))?,
                name: s.display.tool_model_name.clone(),
            },
            OperationsFrozenIdentity {
                id: tool_provider_id.ok_or_else(|| integrity("tool provider missing"))?,
                name: tool_provider_name,
            },
            billing
                .as_ref()
                .and_then(|b| b.tool.as_ref())
                .map(|b| b.usage.as_slice()),
            usage_status,
            observation(
                t.tool_pricing_usd_amount_picos,
                ts,
                if ts == PricingStatusV22::NotBillable {
                    0
                } else {
                    t_flags
                },
                false,
            )?,
            observation(
                t.tool_cost_usd_amount_picos,
                cs,
                if cs == PricingStatusV22::NotBillable {
                    0
                } else {
                    t_flags
                },
                false,
            )?,
            observation(
                t.tool_wallet_usd_amount_picos,
                wallet_status(ws, false),
                if ws == WalletSettlementStatusV22::NotRequired {
                    0
                } else {
                    t_flags
                },
                uncertain(ws),
            )?,
        )?)
    } else {
        None
    };
    let summary = UsageSummaryV22 {
        usage_status,
        known_token_lower_bound: amount(d.known_token_lower_bound)?,
        known_input_tokens: amount(d.known_input_tokens)?,
        known_cache_read_input_tokens: amount(d.known_cache_read_input_tokens)?,
        known_output_tokens: amount(d.known_output_tokens)?,
        known_input_images: amount(d.known_input_images)?,
        known_output_images: amount(d.known_output_images)?,
        primary_output_tokens: amount(d.primary_output_tokens)?,
    };
    let mut totals = StatisticsTotalsV22::empty(OperationsView::Request);
    totals.requests = OperationsRequestCounts::one(status);
    totals.owner_count = u64::from(primary.is_some()) + u64::from(tool.is_some());
    totals.usage = RequestUsageTotalsV22::observe(&summary).map_err(integrity)?;
    for o in primary.iter().chain(tool.iter()) {
        totals.tokens.merge(o.tokens).map_err(integrity)?;
        for (key, value) in &o.quantities {
            totals
                .quantities
                .entry(*key)
                .or_default()
                .merge(*value)
                .map_err(integrity)?;
        }
    }
    // Default totals use the saved request values even when no JSON was selected.
    totals.tokens.output = totals.usage.output_tokens;
    totals.tokens.cache_ratio = totals.usage.cache_ratio;
    let flags = p_flags | t_flags;
    let cost_flags = (if c_status != PricingStatusV22::NotBillable {
        p_flags
    } else {
        0
    }) | (if tool_cost_status.is_some_and(|s| s != PricingStatusV22::NotBillable) {
        t_flags
    } else {
        0
    });
    let wallet_flags =
        (if w_status != WalletSettlementStatusV22::NotRequired {
            p_flags
        } else {
            0
        }) | (if tool_wallet_status.is_some_and(|s| s != WalletSettlementStatusV22::NotRequired) {
            t_flags
        } else {
            0
        });
    let valuation = observation(
        d.pricing_usd_amount_picos,
        price_status,
        if price_status == PricingStatusV22::NotBillable {
            0
        } else {
            flags
        },
        false,
    )?;
    let cost = observation(
        d.cost_usd_amount_picos,
        cost_status,
        if cost_status == PricingStatusV22::NotBillable {
            0
        } else {
            cost_flags
        },
        false,
    )?;
    let wallet_usd = observation(
        d.wallet_usd_amount_picos,
        wallet_status(wallet, true),
        if wallet == WalletSettlementStatusV22::NotRequired {
            0
        } else {
            wallet_flags
        },
        uncertain(wallet),
    )?;
    totals.valuation = request_money(
        d.pricing_amount_picos,
        d.pricing_currency_code.as_deref(),
        &valuation,
    )?;
    totals.cost = request_money(
        d.cost_amount_picos,
        d.pricing_currency_code.as_deref(),
        &cost,
    )?;
    totals.wallet_usd = request_money(
        Some(d.wallet_amount_picos),
        d.wallet_currency_code.as_deref(),
        &wallet_usd,
    )?;
    let personal_wallet = if let Some(currency) = s.integrity.account_currency.as_deref() {
        SelfStatisticsWalletObservation::from_posted_request(
            wallet,
            currency.parse::<AccountCurrency>().map_err(integrity)?,
            d.wallet_amount_picos,
            s.integrity.debit_amount_picos,
        )
        .map_err(integrity)?
    } else if d.wallet_amount_picos == 0 && wallet == WalletSettlementStatusV22::NotRequired {
        SelfStatisticsWalletObservation::Unknown
    } else {
        return Err(integrity("native wallet owner missing"));
    };
    totals.wallet = Some(if wallet == WalletSettlementStatusV22::NotRequired {
        OperationsWalletTotals {
            excluded_requests: 1,
            ..Default::default()
        }
    } else {
        OperationsWalletTotals::observe(personal_wallet)
    });
    let dispatched = d.upstream_request_sent_after_ms.is_some();
    let failure = classify_quality_failure(QualityFailureEvidence {
        status,
        code: r.error_code.as_deref().map(closed).transpose()?,
        dispatched: Some(dispatched),
        upstream_outcome: Some(outcome),
        upstream_http_status: r
            .upstream_http_status
            .map(u16::try_from)
            .transpose()
            .map_err(integrity)?,
        user_known: true,
        primary_model_known: primary.is_some(),
    });
    let dimensions = OperationsDimensions {
        request_record_id: r.record_id,
        received_at: r.received_at,
        user: Some(OperationsFrozenIdentity {
            id: r.user_id,
            name: Some(s.display.user_name.clone()),
        }),
        api_key: Some(OperationsFrozenIdentity {
            id: r.api_key_id,
            name: Some(s.display.api_key_name.clone()),
        }),
        logical_model: r.logical_model_id.map(|id| OperationsFrozenIdentity {
            id,
            name: s.display.logical_model_name.clone(),
        }),
        protocol: closed(&r.downstream_protocol)?,
        operation,
        status,
        response_mode: Some(mode),
        source: match s.display.request_source.as_str() {
            "STANDARD" => OperationsTrafficSource::Traffic,
            "ADMIN_DIAGNOSTIC" => OperationsTrafficSource::FormalDiagnostic,
            _ => OperationsTrafficSource::Unknown,
        },
        failure_category: failure.map(|f| f.category),
    };
    let timing = QualityTiming {
        total_duration_ms: Some(u64::try_from(r.total_duration_ms).map_err(integrity)?),
        upstream_request_sent_after_ms: d
            .upstream_request_sent_after_ms
            .map(u64::try_from)
            .transpose()
            .map_err(integrity)?,
        first_response_body_after_ms: d
            .first_response_body_after_ms
            .map(u64::try_from)
            .transpose()
            .map_err(integrity)?,
        first_token_after_ms: d
            .first_token_after_ms
            .map(u64::try_from)
            .transpose()
            .map_err(integrity)?,
    }
    .validate()
    .map_err(integrity)?;
    // Shared histograms interpret timing only; both rates use the saved all-modality N.
    let mut quality = OperationsQualityTotals::observe(
        &QualityRequestInput {
            status,
            operation,
            response_mode: Some(mode),
            dispatched: Some(dispatched),
            timing,
            primary: None,
            primary_finality: None,
        },
        QualitySelection {
            status: Some(status),
        },
    )
    .map_err(integrity)?;
    let rates = RequestOutputRatesV22::observe(
        status,
        mode,
        d.primary_output_tokens
            .map(u64::try_from)
            .transpose()
            .map_err(integrity)?,
        timing.total_duration_ms.unwrap(),
        timing.upstream_request_sent_after_ms,
        timing.first_token_after_ms,
    );
    quality.output_rate = rates.generation;
    quality.end_to_end_output_rate = rates.end_to_end;
    let mut usage_quantities = Vec::new();
    if let Some(billing) = billing {
        usage_quantities.extend(billing.usage);
        if let Some(tool) = billing.tool {
            usage_quantities.extend(tool.usage);
        }
    }
    Ok(FactSnapshot {
        request: RequestStatisticsV22 {
            dimensions,
            api_id,
            primary,
            tool,
            totals,
        },
        quality,
        failure,
        invalid_timing: false,
        personal_wallet,
        usage_quantities,
        usage_completeness: usage_status.map(|s| {
            if s == UsageStatusV22::FinalComplete {
                UsageFactCompleteness::Complete
            } else {
                UsageFactCompleteness::Partial
            }
        }),
        usage_finality: usage_status.map(|s| {
            if s == UsageStatusV22::NonFinal {
                UsageFactFinality::NonFinal
            } else {
                UsageFactFinality::Final
            }
        }),
    })
}
