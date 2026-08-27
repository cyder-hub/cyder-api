use std::{collections::BTreeMap, str::FromStr};

use super::*;

pub(super) fn encode_card_state(state: CardState) -> &'static str {
    match state {
        CardState::Active => "ACTIVE",
        CardState::Archived => "ARCHIVED",
    }
}

fn encode_trigger(trigger: Option<ChargeTrigger>) -> Option<String> {
    trigger.map(|trigger| match trigger {
        ChargeTrigger::UpstreamSuccess => "UPSTREAM_SUCCESS".to_string(),
        ChargeTrigger::UpstreamDispatched => "UPSTREAM_DISPATCHED".to_string(),
    })
}

fn decode_trigger(value: Option<&str>) -> Result<Option<ChargeTrigger>, RateCardLifecycleError> {
    match value {
        None => Ok(None),
        Some("UPSTREAM_SUCCESS") => Ok(Some(ChargeTrigger::UpstreamSuccess)),
        Some("UPSTREAM_DISPATCHED") => Ok(Some(ChargeTrigger::UpstreamDispatched)),
        Some(_) => Err(RateCardLifecycleError::StateConflict {
            operation: "decode persisted configuration",
            reason: "unknown charge trigger",
        }),
    }
}

pub(super) struct ConfigChildRows {
    pub(super) bands: Vec<RateCardPriceBandRow>,
    pub(super) items: Vec<RateCardPriceItemRow>,
    pub(super) windows: Vec<RateCardTouWindowRow>,
}

pub(super) fn build_child_rows(
    version_id: i64,
    config: &RateCardConfigCandidate,
    now: i64,
) -> ConfigChildRows {
    let mut bands = Vec::new();
    let mut items = Vec::new();
    for candidate in config.base.iter().chain(config.tiers.iter()) {
        let band_id = ID_GENERATOR.generate_id();
        bands.push(RateCardPriceBandRow {
            id: band_id,
            version_id,
            min_total_input_tokens: candidate.min_total_input_tokens,
            created_at: now,
            updated_at: now,
        });
        items.extend(candidate.items.iter().map(|item| RateCardPriceItemRow {
            id: ID_GENERATOR.generate_id(),
            price_band_id: band_id,
            meter: item.meter.as_str().to_string(),
            amount_picos: item.amount_picos,
            pricing_quantity: item.pricing_quantity,
            charge_trigger: encode_trigger(item.charge_trigger),
            created_at: now,
            updated_at: now,
        }));
    }
    let windows = config
        .tou_windows
        .iter()
        .map(|window| RateCardTouWindowRow {
            id: ID_GENERATOR.generate_id(),
            version_id,
            weekday: window.weekday,
            start_minute: window.start_minute,
            end_minute: window.end_minute,
            multiplier_ppm: window.multiplier_ppm,
            created_at: now,
            updated_at: now,
        })
        .collect();
    ConfigChildRows {
        bands,
        items,
        windows,
    }
}

pub(super) fn config_from_rows(
    effective_from: Option<i64>,
    bands: Vec<RateCardPriceBandRow>,
    items: Vec<RateCardPriceItemRow>,
    windows: Vec<RateCardTouWindowRow>,
) -> Result<RateCardConfigCandidate, RateCardLifecycleError> {
    let mut items_by_band = BTreeMap::<i64, Vec<_>>::new();
    for item in items {
        let meter = UsageMeter::from_str(&item.meter).map_err(|_| {
            RateCardLifecycleError::StateConflict {
                operation: "decode persisted configuration",
                reason: "unknown usage meter",
            }
        })?;
        items_by_band.entry(item.price_band_id).or_default().push(
            crate::domain::cost::rate_card::PriceItemCandidate {
                meter,
                amount_picos: item.amount_picos,
                pricing_quantity: item.pricing_quantity,
                charge_trigger: decode_trigger(item.charge_trigger.as_deref())?,
            },
        );
    }
    let mut base = None;
    let mut tiers = Vec::new();
    for band in bands {
        let candidate = crate::domain::cost::rate_card::PriceBandCandidate {
            min_total_input_tokens: band.min_total_input_tokens,
            items: items_by_band.remove(&band.id).unwrap_or_default(),
        };
        if band.min_total_input_tokens == 0 {
            base = Some(candidate);
        } else {
            tiers.push(candidate);
        }
    }
    Ok(RateCardConfigCandidate {
        effective_from,
        base,
        tiers,
        tou_windows: windows
            .into_iter()
            .map(
                |window| crate::domain::cost::rate_card::TouWindowCandidate {
                    weekday: window.weekday,
                    start_minute: window.start_minute,
                    end_minute: window.end_minute,
                    multiplier_ppm: window.multiplier_ppm,
                },
            )
            .collect(),
    })
}
