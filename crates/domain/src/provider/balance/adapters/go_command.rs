//! Fixed Go usage and Command alpha credits shapes; no account identity is inferred.
use super::*;

fn unavailable_window(id: &str, error: Option<AllowanceError>) -> AllowanceMetric {
    let mut metric = AllowanceMetric::unavailable(
        id,
        AllowanceScope::Subscription,
        AllowanceKind::Window,
        AllowanceState::Unknown,
    )
    .expect("fixed window scope");
    metric.error = error;
    metric
}

fn window(
    id: &str,
    code: &str,
    remaining_percent: ProviderBalanceAmount,
    reset: AllowanceReset,
    upstream_limited: Option<bool>,
) -> Parsed<AllowanceMetric> {
    AllowanceMetric::available(
        id,
        AllowanceScope::Subscription,
        AllowanceData::Window(Some(AllowanceWindow {
            window_code: code.into(),
            remaining_percent,
            resets_at: reset.resets_at,
            reset_state: reset.reset_state,
            upstream_limited,
        })),
    )
}

pub fn parse_opencode_go_allowance(raw: &str, status: u16) -> Parsed<Vec<AllowanceMetric>> {
    if !(200..300).contains(&status) {
        // Only this exact tagged 403 contract establishes the upstream's no-subscription conclusion.
        let entitlement = (|| {
            let row = object(raw)?;
            Ok::<_, AllowanceError>(
                string(required(&row, "type")?)? == "error"
                    && string(required(&object(required(&row, "error")?.get())?, "type")?)?
                        == "EntitlementError",
            )
        })()
        .unwrap_or(false);
        if status == 403 && entitlement {
            return ["rolling", "weekly", "monthly"]
                .into_iter()
                .map(|code| {
                    AllowanceMetric::unavailable(
                        &format!("opencode_go.{code}"),
                        AllowanceScope::Subscription,
                        AllowanceKind::Window,
                        AllowanceState::NotSubscribed,
                    )
                })
                .collect();
        }
        return Err(AllowanceError::upstream_status(status));
    }
    let usage = object(required(&root(raw)?, "usage")?.get())?;
    ["rolling", "weekly", "monthly"]
        .into_iter()
        .map(|code| {
            let id = format!("opencode_go.{code}");
            let Some(value) = usage.get(code) else {
                return Ok(unavailable_window(&id, None));
            };
            let metric = (|| {
                let row = object(value.get())?;
                let limited = match string(required(&row, "status")?)?.as_str() {
                    "ok" => false,
                    "rate-limited" => true,
                    _ => return Err(invalid()),
                };
                let Some(value) = row.get("percent") else {
                    return Ok(unavailable_window(&id, None));
                };
                let percent = allowance_remaining_from_used_percent(number(value)?)?;
                let reset = match row.get("resetsAt").filter(|value| value.get() != "null") {
                    None => AllowanceReset::NOT_PROVIDED,
                    Some(value) => string(value)
                        .map(|value| AllowanceReset::from_rfc3339(Some(&value)))
                        .unwrap_or(AllowanceReset::INVALID),
                };
                window(&id, code, percent, reset, Some(limited))
            })();
            Ok(component(
                metric,
                &id,
                AllowanceScope::Subscription,
                AllowanceKind::Window,
            ))
        })
        .collect()
}

pub fn parse_command_allowance(raw: &str) -> Parsed<Vec<AllowanceMetric>> {
    let value = root(raw)?;
    let mut metrics = Vec::new();
    match value.get("credits").map(|value| object(value.get())) {
        Some(Ok(credits)) => {
            for (field, id, pool) in [
                ("monthlyCredits", "command.monthly_credits", "monthly"),
                ("purchasedCredits", "command.purchased_credits", "purchased"),
                ("freeCredits", "command.free_credits", "free"),
            ] {
                if let Some(value) = credits.get(field) {
                    metrics.push(component(
                        number(value).and_then(|remaining| {
                            points(
                                id,
                                AllowanceScope::Account,
                                AllowancePointUnit::CommandCredits,
                                pool,
                                remaining,
                            )
                        }),
                        id,
                        AllowanceScope::Account,
                        AllowanceKind::Points,
                    ));
                }
            }
            if metrics.is_empty() {
                metrics.push(unknown_credits(None));
            }
        }
        Some(Err(error)) => metrics.push(unknown_credits(Some(error))),
        None => metrics.push(unknown_credits(None)),
    }
    let limits = value.get("windowLimits").map(|value| object(value.get()));
    let limits = match limits {
        Some(Ok(limits)) => limits,
        Some(Err(error)) => {
            metrics.push(unavailable_window("command.windows", Some(error)));
            return Ok(metrics);
        }
        None => {
            metrics.push(unavailable_window("command.windows", None));
            return Ok(metrics);
        }
    };
    match limits.get("limited").map(|value| boolean(value)) {
        Some(Ok(false)) => return Ok(metrics),
        Some(Ok(true)) => {}
        Some(Err(error)) => {
            metrics.push(unavailable_window("command.windows", Some(error)));
            return Ok(metrics);
        }
        None => {
            metrics.push(unavailable_window("command.windows", None));
            return Ok(metrics);
        }
    }
    for (field, code) in [("fiveHour", "five_hour"), ("weekly", "weekly")] {
        let id = format!("command.window.{code}");
        let Some(value) = limits.get(field) else {
            metrics.push(unavailable_window(&id, None));
            continue;
        };
        let metric = (|| {
            let row = object(value.get())?;
            let (Some(used), Some(cap)) = (row.get("used"), row.get("cap")) else {
                return Ok(unavailable_window(&id, None));
            };
            let Some(percent) = allowance_remaining_percent(number(used)?, number(cap)?)? else {
                return Ok(unavailable_window(&id, None));
            };
            let limited = row
                .get("exceeded")
                .filter(|value| value.get() != "null")
                .map(|value| boolean(value))
                .transpose()?;
            let reset = match row.get("resetAt").filter(|value| value.get() != "null") {
                None => AllowanceReset::NOT_PROVIDED,
                Some(value) => serde_json::from_str::<i64>(value.get())
                    .map(|value| AllowanceReset::from_epoch_millis(Some(value)))
                    .unwrap_or(AllowanceReset::INVALID),
            };
            window(&id, code, percent, reset, limited)
        })();
        metrics.push(component(
            metric,
            &id,
            AllowanceScope::Subscription,
            AllowanceKind::Window,
        ));
    }
    Ok(metrics)
}

fn unknown_credits(error: Option<AllowanceError>) -> AllowanceMetric {
    let mut metric = AllowanceMetric::unavailable(
        "command.credits",
        AllowanceScope::Account,
        AllowanceKind::Points,
        AllowanceState::Unknown,
    )
    .expect("fixed points scope");
    metric.error = error;
    metric
}
