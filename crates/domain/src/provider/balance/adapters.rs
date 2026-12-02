//! Fixed upstream contracts. Raw JSON numbers reach the exact decimal parser unchanged.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::value::RawValue;

use super::*;
use crate::{channel::ChannelType, cost::rate_card::CurrencyCode};

mod go_command;
pub use go_command::{parse_command_allowance, parse_opencode_go_allowance};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllowanceStrategy {
    Deepseek,
    Openrouter,
    Clinepass,
    NewApi,
    OpencodeGo,
    CommandCode,
    OllamaCloud,
}

impl AllowanceStrategy {
    pub const fn for_channel(channel: ChannelType) -> Option<Self> {
        match channel {
            ChannelType::Deepseek => Some(Self::Deepseek),
            ChannelType::Openrouter => Some(Self::Openrouter),
            ChannelType::Clinepass => Some(Self::Clinepass),
            ChannelType::NewApi => Some(Self::NewApi),
            ChannelType::OpencodeGo => Some(Self::OpencodeGo),
            ChannelType::CommandCode => Some(Self::CommandCode),
            ChannelType::OllamaCloud => Some(Self::OllamaCloud),
            _ => None,
        }
    }
}

type Object = BTreeMap<String, Box<RawValue>>;
type Parsed<T> = Result<T, AllowanceError>;

fn invalid() -> AllowanceError {
    AllowanceError::new(AllowanceErrorCode::InvalidResponse)
}

fn object(raw: &str) -> Parsed<Object> {
    serde_json::from_str(raw).map_err(|_| invalid())
}

fn root(raw: &str) -> Parsed<Object> {
    let raw: Box<RawValue> = serde_json::from_str(raw)
        .map_err(|_| AllowanceError::new(AllowanceErrorCode::InvalidJson))?;
    let value = object(raw.get())?;
    if value
        .get("error")
        .is_some_and(|error| error.get() != "null")
    {
        return Err(AllowanceError::new(
            AllowanceErrorCode::UpstreamBusinessError,
        ));
    }
    Ok(value)
}

fn required<'a>(value: &'a Object, field: &str) -> Parsed<&'a RawValue> {
    value.get(field).map(Box::as_ref).ok_or_else(invalid)
}

fn string(value: &RawValue) -> Parsed<String> {
    serde_json::from_str(value.get()).map_err(|_| invalid())
}

fn boolean(value: &RawValue) -> Parsed<bool> {
    serde_json::from_str(value.get()).map_err(|_| invalid())
}

fn number(value: &RawValue) -> Parsed<ProviderBalanceAmount> {
    let text = value.get();
    let text = if text.starts_with('"') {
        string(value)?
    } else if text.starts_with(|ch: char| ch == '-' || ch.is_ascii_digit()) {
        text.to_owned()
    } else {
        return Err(invalid());
    };
    ProviderBalanceAmount::parse_exact(&text).map_err(|_| invalid())
}

fn data(value: &Object) -> Parsed<Object> {
    object(required(value, "data")?.get())
}

fn success(value: &Object, field: &str) -> Parsed<()> {
    if boolean(required(value, field)?)? {
        Ok(())
    } else {
        Err(AllowanceError::new(
            AllowanceErrorCode::UpstreamBusinessError,
        ))
    }
}

fn account(raw: &str) -> Parsed<Object> {
    let value = root(raw)?;
    if value.contains_key("success") {
        success(&value, "success")?;
        data(&value)
    } else {
        Ok(value)
    }
}

pub fn parse_ollama_cloud_allowance(raw: &str) -> Parsed<Vec<AllowanceMetric>> {
    let balance = root(raw)?;
    let metrics = [
        ("included", "ollama_cloud.included.USD"),
        ("purchased", "ollama_cloud.purchased.USD"),
    ]
    .map(|(pool, id)| {
        let read_pool = || {
            let pool = balance.get(pool).map(|raw| object(raw.get())).transpose()?;
            let Some(amount) = pool.as_ref().and_then(|pool| pool.get("balance_usd")) else {
                return AllowanceMetric::unavailable(
                    id,
                    AllowanceScope::Account,
                    AllowanceKind::Money,
                    AllowanceState::Unknown,
                );
            };
            let remaining =
                ProviderBalanceAmount::parse_exact(amount.get()).map_err(|_| invalid())?;
            AllowanceMetric::available(
                id,
                AllowanceScope::Account,
                AllowanceData::Money(Some(AllowanceMoney {
                    currency: CurrencyCode::parse("USD").expect("known currency"),
                    remaining,
                    categories: vec![],
                })),
            )
        };
        component(
            read_pool(),
            id,
            AllowanceScope::Account,
            AllowanceKind::Money,
        )
    });
    Ok(metrics.into())
}

pub fn parse_deepseek_allowance(raw: &str) -> Parsed<Vec<AllowanceMetric>> {
    let value = root(raw)?;
    boolean(required(&value, "is_available")?)?;
    let rows: Vec<Object> =
        serde_json::from_str(required(&value, "balance_infos")?.get()).map_err(|_| invalid())?;
    if rows.is_empty() {
        return Err(invalid());
    }
    let mut seen = BTreeSet::new();
    rows.into_iter()
        .map(|row| {
            let currency = string(required(&row, "currency")?)?;
            let currency = CurrencyCode::parse(&currency).map_err(|_| invalid())?;
            if !seen.insert(currency.clone()) {
                return Err(invalid());
            }
            let mut categories = Vec::new();
            for (field, category_id) in [
                ("granted_balance", "granted"),
                ("topped_up_balance", "topped_up"),
            ] {
                if let Some(value) = row.get(field) {
                    categories.push(AllowanceCategory {
                        category_id: category_id.into(),
                        amount: number(value)?,
                    });
                }
            }
            AllowanceMetric::available(
                &format!("deepseek.wallet.{currency}"),
                AllowanceScope::Account,
                AllowanceData::Money(Some(AllowanceMoney {
                    currency,
                    remaining: number(required(&row, "total_balance")?)?,
                    categories,
                })),
            )
        })
        .collect()
}

pub fn parse_openrouter_allowance(raw: &str) -> Parsed<Vec<AllowanceMetric>> {
    let row = data(&root(raw)?)?;
    let id = "openrouter.key_budget.USD";
    let limit = required(&row, "limit")?;
    let metric = if limit.get() == "null" {
        if let Some(value) = row
            .get("limit_remaining")
            .filter(|value| value.get() != "null")
        {
            number(value)?;
        }
        AllowanceMetric::unavailable(
            id,
            AllowanceScope::Key,
            AllowanceKind::Money,
            AllowanceState::Unlimited,
        )?
    } else {
        number(limit)?;
        match row
            .get("limit_remaining")
            .filter(|value| value.get() != "null")
        {
            Some(value) => AllowanceMetric::available(
                id,
                AllowanceScope::Key,
                AllowanceData::Money(Some(AllowanceMoney {
                    currency: CurrencyCode::parse("USD").expect("known currency"),
                    remaining: number(value)?,
                    categories: vec![],
                })),
            )?,
            None => AllowanceMetric::unavailable(
                id,
                AllowanceScope::Key,
                AllowanceKind::Money,
                AllowanceState::Unknown,
            )?,
        }
    };
    Ok(vec![metric])
}

pub fn parse_openrouter_credits(raw: &str) -> Parsed<AllowanceMetric> {
    let row = data(&root(raw)?)?;
    let credits = number(required(&row, "total_credits")?)?;
    let usage = number(required(&row, "total_usage")?)?;
    if credits < ProviderBalanceAmount::ZERO || usage < ProviderBalanceAmount::ZERO {
        return Err(invalid());
    }
    let remaining = credits.checked_sub_exact(usage).map_err(|_| invalid())?;
    AllowanceMetric::available(
        "openrouter.account_balance.USD",
        AllowanceScope::Account,
        AllowanceData::Money(Some(AllowanceMoney {
            currency: CurrencyCode::parse("USD").expect("known currency"),
            remaining,
            categories: vec![],
        })),
    )
}

pub fn parse_cline_profile(raw: &str) -> Parsed<String> {
    let id = string(required(&account(raw)?, "id")?)?;
    if id.is_empty()
        || id.len() > 1024
        || id.chars().any(char::is_control)
        || matches!(id.as_str(), "." | "..")
    {
        return Err(invalid());
    }
    Ok(id)
}

pub fn parse_cline_wallet(raw: &str, owner: &str) -> Parsed<AllowanceMetric> {
    let row = account(raw)?;
    if string(required(&row, "userId")?)? != owner {
        return Err(invalid());
    }
    let remaining =
        scale_allowance_units(number(required(&row, "balance")?)?, 4).map_err(|_| invalid())?;
    points(
        "cline.credits",
        AllowanceScope::Account,
        AllowancePointUnit::ClineCredits,
        "personal",
        remaining,
    )
}

pub fn parse_cline_pass(raw: &str) -> Parsed<Vec<AllowanceMetric>> {
    let value = root(raw)?;
    success(&value, "success")?;
    let rows: Vec<Object> =
        serde_json::from_str(required(&data(&value)?, "limits")?.get()).map_err(|_| invalid())?;
    let mut windows = BTreeMap::new();
    for row in rows {
        let code = string(required(&row, "type")?)?;
        if !["five_hour", "weekly", "monthly"].contains(&code.as_str()) {
            continue;
        }
        if windows.insert(code, row).is_some() {
            return Err(invalid());
        }
    }
    ["five_hour", "weekly", "monthly"]
        .into_iter()
        .map(|code| {
            let id = format!("cline.pass.{code}");
            let Some(row) = windows.get(code) else {
                return AllowanceMetric::unavailable(
                    &id,
                    AllowanceScope::Subscription,
                    AllowanceKind::Window,
                    AllowanceState::Unknown,
                );
            };
            let Some(percent_used) = row.get("percentUsed") else {
                return AllowanceMetric::unavailable(
                    &id,
                    AllowanceScope::Subscription,
                    AllowanceKind::Window,
                    AllowanceState::Unknown,
                );
            };
            let remaining = number(percent_used).and_then(allowance_remaining_from_used_percent);
            match remaining {
                Ok(remaining_percent) => {
                    let reset = match row.get("resetsAt").filter(|value| value.get() != "null") {
                        None => AllowanceReset::NOT_PROVIDED,
                        Some(value) => string(value)
                            .map(|text| AllowanceReset::from_rfc3339(Some(&text)))
                            .unwrap_or(AllowanceReset::INVALID),
                    };
                    AllowanceMetric::available(
                        &id,
                        AllowanceScope::Subscription,
                        AllowanceData::Window(Some(AllowanceWindow {
                            window_code: code.into(),
                            remaining_percent,
                            resets_at: reset.resets_at,
                            reset_state: reset.reset_state,
                            upstream_limited: None,
                        })),
                    )
                }
                Err(error) => Ok(AllowanceMetric::unavailable(
                    &id,
                    AllowanceScope::Subscription,
                    AllowanceKind::Window,
                    AllowanceState::Failed,
                )?
                .with_error(error)),
            }
        })
        .collect()
}

fn points(
    id: &str,
    scope: AllowanceScope,
    unit_code: AllowancePointUnit,
    pool: &str,
    remaining: ProviderBalanceAmount,
) -> Parsed<AllowanceMetric> {
    AllowanceMetric::available(
        id,
        scope,
        AllowanceData::Points(Some(AllowancePoints {
            unit_code,
            pool_code: pool.into(),
            remaining,
        })),
    )
}

pub fn parse_new_api_allowance(raw: &str) -> Parsed<Vec<AllowanceMetric>> {
    let value = root(raw)?;
    success(&value, "code")?;
    let row = data(&value)?;
    let key = (|| {
        if boolean(required(&row, "unlimited_quota")?)? {
            if let Some(value) = row.get("total_available") {
                number(value)?;
            }
            AllowanceMetric::unavailable(
                "new_api.key_quota",
                AllowanceScope::Key,
                AllowanceKind::Points,
                AllowanceState::Unlimited,
            )
        } else {
            points(
                "new_api.key_quota",
                AllowanceScope::Key,
                AllowancePointUnit::NewApiQuota,
                "key",
                number(required(&row, "total_available")?)?,
            )
        }
    })();
    let mut metrics = vec![component(
        key,
        "new_api.key_quota",
        AllowanceScope::Key,
        AllowanceKind::Points,
    )];
    if let Some(value) = row.get("user_quota") {
        let account = object(value.get()).and_then(|row| {
            points(
                "new_api.account_quota",
                AllowanceScope::Account,
                AllowancePointUnit::NewApiQuota,
                "account",
                number(required(&row, "total_available")?)?,
            )
        });
        metrics.push(component(
            account,
            "new_api.account_quota",
            AllowanceScope::Account,
            AllowanceKind::Points,
        ));
    }
    Ok(metrics)
}

pub fn failed_allowance_metric(
    id: &str,
    scope: AllowanceScope,
    kind: AllowanceKind,
    error: AllowanceError,
) -> AllowanceMetric {
    AllowanceMetric::unavailable(id, scope, kind, AllowanceState::Failed)
        .expect("adapter-owned metric scope is valid")
        .with_error(error)
}

fn component(
    value: Parsed<AllowanceMetric>,
    id: &str,
    scope: AllowanceScope,
    kind: AllowanceKind,
) -> AllowanceMetric {
    value.unwrap_or_else(|error| failed_allowance_metric(id, scope, kind, error))
}

#[cfg(test)]
mod tests;
