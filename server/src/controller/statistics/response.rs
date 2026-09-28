use std::collections::BTreeMap;

use cyder_database::statistics::{
    StatisticsMoneyRank, StatisticsMoneyTotals, StatisticsRequestRank, StatisticsRequestSnapshot,
    StatisticsTokenRank, StatisticsUserMoneyRank, StatisticsUserRequestRank,
    StatisticsUserTokenRank,
};
use cyder_domain::statistics::{
    KnownQuantity, RequestTotals, StatisticsGranularity, StatisticsRange, TokenTotals,
};
use serde_json::{Value, json};

use crate::service::metrics::statistics::StatisticsBucket;

fn request(totals: RequestTotals) -> Result<Value, String> {
    Ok(json!({
        "total_count": totals.total_count().map_err(|error| error.to_string())?,
        "success_count": totals.success_count,
        "error_count": totals.error_count,
        "cancelled_count": totals.cancelled_count,
        "failure_count": totals.failure_count().map_err(|error| error.to_string())?,
        "duration_ms": {"sum": totals.duration_ms.sum.to_string(), "count": totals.duration_ms.count},
        "ttft_ms": {"sum": totals.ttft_ms.sum.to_string(), "count": totals.ttft_ms.count},
    }))
}

fn quantity(value: KnownQuantity) -> Value {
    json!({
        "known_sum": value.known_sum.to_string(),
        "known_samples": value.known_samples,
        "unknown_samples": value.unknown_samples,
    })
}

fn tokens(value: TokenTotals) -> Result<Value, String> {
    Ok(json!({
        "uncached_input": quantity(value.uncached_input),
        "cache_write_input": quantity(value.cache_write_input),
        "cache_read_input": quantity(value.cache_read_input),
        "output": quantity(value.output),
        "input_known_lower_bound": value.input_known_lower_bound().map_err(|error| error.to_string())?.to_string(),
        "total_known_lower_bound": value.total_known_lower_bound().map_err(|error| error.to_string())?.to_string(),
        "cache_ratio": {
            "read_tokens": value.cache_ratio.read_tokens.to_string(),
            "total_input_tokens": value.cache_ratio.total_input_tokens.to_string(),
            "valid_components": value.cache_ratio.valid_components,
        },
    }))
}

fn money_currency(value: StatisticsMoneyTotals) -> Value {
    json!({
        "source_known_picos": value.source_known_picos.to_string(),
        "usd_known_picos": value.usd_known_picos.to_string(),
        "source_known_count": value.source_known_count,
        "usd_known_count": value.usd_known_count,
        "unknown_amount_count": value.unknown_amount_count,
        "missing_fx_count": value.missing_fx_count,
        "unclassified_count": value.unclassified_count,
        "pending_projection_count": value.pending_projection_count,
    })
}

fn money(values: &BTreeMap<String, StatisticsMoneyTotals>) -> Result<Value, String> {
    let mut by_currency = serde_json::Map::new();
    let mut known_usd_picos = 0_i128;
    let mut usd_known_count = 0_u64;
    let mut unknown_amount_count = 0_u64;
    let mut missing_fx_count = 0_u64;
    let mut unclassified_count = 0_u64;
    let mut pending_projection_count = 0_u64;
    for (currency, &value) in values {
        by_currency.insert(currency.clone(), money_currency(value));
        known_usd_picos = known_usd_picos
            .checked_add(value.usd_known_picos)
            .ok_or("statistics USD total overflow")?;
        for (total, add) in [
            (&mut usd_known_count, value.usd_known_count),
            (&mut unknown_amount_count, value.unknown_amount_count),
            (&mut missing_fx_count, value.missing_fx_count),
            (&mut unclassified_count, value.unclassified_count),
            (
                &mut pending_projection_count,
                value.pending_projection_count,
            ),
        ] {
            *total = total
                .checked_add(add)
                .ok_or("statistics coverage overflow")?;
        }
    }
    let incomplete = unknown_amount_count > 0
        || missing_fx_count > 0
        || unclassified_count > 0
        || pending_projection_count > 0;
    Ok(json!({
        "by_currency": by_currency,
        "known_usd_picos": known_usd_picos.to_string(),
        "usd_value_picos": if usd_known_count == 0 && incomplete { None } else { Some(known_usd_picos.to_string()) },
        "usd_known_count": usd_known_count,
        "unknown_amount_count": unknown_amount_count,
        "missing_fx_count": missing_fx_count,
        "unclassified_count": unclassified_count,
        "pending_projection_count": pending_projection_count,
        "complete": !incomplete,
    }))
}

fn request_rank(value: &StatisticsRequestRank) -> Result<Value, String> {
    Ok(json!({
        "stable_id": value.stable_id,
        "provider_id": value.provider_id,
        "provider_name": value.provider_name,
        "name": value.name,
        "deleted": value.deleted,
        "request": request(value.totals)?,
    }))
}

fn request_ranks(values: &[StatisticsRequestRank]) -> Result<Vec<Value>, String> {
    values.iter().map(request_rank).collect()
}

fn token_ranks(values: &[StatisticsTokenRank]) -> Result<Vec<Value>, String> {
    values
        .iter()
        .map(|value| {
            Ok(json!({
                "stable_id": value.stable_id,
                "provider_id": value.provider_id,
                "provider_name": value.provider_name,
                "name": value.name,
                "deleted": value.deleted,
                "token": tokens(value.tokens)?,
            }))
        })
        .collect()
}

fn money_ranks(values: &[StatisticsMoneyRank]) -> Result<Vec<Value>, String> {
    values
        .iter()
        .map(|value| {
            Ok(json!({
                "stable_id": value.stable_id,
                "provider_id": value.provider_id,
                "provider_name": value.provider_name,
                "name": value.name,
                "deleted": value.deleted,
                "coverage": {
                    "known_usd_picos": value.coverage.known_usd_picos.to_string(),
                    "usd_known_count": value.coverage.usd_known_count,
                    "unknown_amount_count": value.coverage.unknown_amount_count,
                    "missing_fx_count": value.coverage.missing_fx_count,
                    "unclassified_count": value.coverage.unclassified_count,
                    "pending_projection_count": value.coverage.pending_projection_count,
                },
                "money": money(&value.by_currency)?,
            }))
        })
        .collect()
}

fn user_request_ranks(values: &[StatisticsUserRequestRank]) -> Result<Vec<Value>, String> {
    values
        .iter()
        .map(|value| {
            Ok(json!({
                "stable_id": value.user_id,
                "provider_id": null,
                "provider_name": null,
                "name": value.nickname,
                "deleted": !value.enabled,
                "request": request(value.totals)?,
            }))
        })
        .collect()
}

fn user_token_ranks(values: &[StatisticsUserTokenRank]) -> Result<Vec<Value>, String> {
    values
        .iter()
        .map(|value| {
            Ok(json!({
                "stable_id": value.user_id,
                "provider_id": null,
                "provider_name": null,
                "name": value.nickname,
                "deleted": !value.enabled,
                "token": tokens(value.tokens)?,
            }))
        })
        .collect()
}

fn user_money_ranks(values: &[StatisticsUserMoneyRank]) -> Result<Vec<Value>, String> {
    values
        .iter()
        .map(|value| {
            Ok(json!({
                "stable_id": value.user_id,
                "provider_id": null,
                "provider_name": null,
                "name": value.nickname,
                "deleted": !value.enabled,
                "coverage": {
                    "known_usd_picos": value.coverage.known_usd_picos.to_string(),
                    "usd_known_count": value.coverage.usd_known_count,
                    "unknown_amount_count": value.coverage.unknown_amount_count,
                    "missing_fx_count": value.coverage.missing_fx_count,
                    "unclassified_count": value.coverage.unclassified_count,
                    "pending_projection_count": value.coverage.pending_projection_count,
                },
                "money": money(&value.by_currency)?,
            }))
        })
        .collect()
}

pub(super) fn page(
    page: &'static str,
    timezone: &'static str,
    snapshot_ms: i64,
    range: StatisticsRange,
    granularity: StatisticsGranularity,
    buckets: &[StatisticsBucket],
    metric: &'static str,
    snapshot: &StatisticsRequestSnapshot,
) -> Result<Value, String> {
    let user = snapshot
        .user
        .as_ref()
        .ok_or("User statistics projection is unavailable")?;
    let trend = buckets
        .iter()
        .zip(&snapshot.request_trend)
        .zip(&snapshot.usage_trend)
        .zip(&snapshot.money_trend)
        .map(|(((bucket, requests), usage), money_values)| {
            Ok(json!({
                "bucket": bucket,
                "request": request(*requests)?,
                "token": tokens(*usage)?,
                "money": money(money_values)?,
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if trend.len() != buckets.len()
        || snapshot.request_trend.len() != buckets.len()
        || snapshot.usage_trend.len() != buckets.len()
        || snapshot.money_trend.len() != buckets.len()
    {
        return Err("statistics trend length mismatch".into());
    }
    Ok(json!({
        "page": page,
        "timezone": timezone,
        "snapshot_ms": snapshot_ms,
        "range": range,
        "granularity": granularity,
        "snapshot_revision": snapshot.snapshot_revision,
        "projection": {
            "mode": snapshot.projection.mode(),
            "rebuild_status": snapshot.projection.rebuild_status,
            "schema_epoch": snapshot.projection.schema_epoch,
            "pending_count": snapshot.projection.pending_count,
            "awaiting_usd_count": snapshot.projection.awaiting_usd_count,
            "cursor_received_at": snapshot.projection.cursor_received_at,
            "cursor_request_record_id": snapshot.projection.cursor_request_record_id,
            "upper_received_at": snapshot.projection.upper_received_at,
            "upper_request_record_id": snapshot.projection.upper_request_record_id,
            "last_success_at": snapshot.projection.last_success_at,
            "data_updated_at": snapshot.projection.data_updated_at,
        },
        "resources": {
            "providers": snapshot.resources.providers,
            "models": snapshot.resources.models,
            "users": user.resources.users,
            "enabled_users": user.resources.enabled_users,
        },
        "lifetime": {
            "request_count": snapshot.lifetime.request_count,
            "success_count": snapshot.lifetime.success_count,
            "error_count": snapshot.lifetime.error_count,
            "cancelled_count": snapshot.lifetime.cancelled_count,
            "uncached_input_sum": snapshot.lifetime.uncached_input_sum.to_string(),
            "cache_write_input_sum": snapshot.lifetime.cache_write_input_sum.to_string(),
            "cache_read_input_sum": snapshot.lifetime.cache_read_input_sum.to_string(),
            "output_sum": snapshot.lifetime.output_sum.to_string(),
            "cache_ratio_read_sum": snapshot.lifetime.cache_ratio_read_sum.to_string(),
            "cache_ratio_input_sum": snapshot.lifetime.cache_ratio_input_sum.to_string(),
            "cache_ratio_valid_count": snapshot.lifetime.cache_ratio_valid_count,
        },
        "request": request(snapshot.requests)?,
        "token": tokens(snapshot.usage)?,
        "money": {"metric": metric, "totals": money(&snapshot.money)?},
        "trend": trend,
        "ranks": {
            "request": {
                "combination_count": request_ranks(&snapshot.request_ranks.combination_count)?,
                "combination_ttft": request_ranks(&snapshot.request_ranks.combination_ttft)?,
                "user_count": user_request_ranks(&user.ranks.request_count)?,
            },
            "token": {
                "combination": token_ranks(&snapshot.token_ranks.combination)?,
                "user": user_token_ranks(&user.ranks.token)?,
            },
            "money": {
                "combination": money_ranks(&snapshot.money_ranks.combination)?,
                "user": user_money_ranks(&user.ranks.money)?,
            },
        },
    }))
}
