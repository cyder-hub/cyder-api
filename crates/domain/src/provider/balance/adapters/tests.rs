use super::*;

fn json<T: serde::Serialize>(value: T) -> serde_json::Value {
    serde_json::to_value(value).unwrap()
}

#[test]
fn allowance_deepseek_preserves_currency_categories_and_exact_signed_decimals() {
    let metrics = parse_deepseek_allowance(r#"{"is_available":true,"balance_infos":[{"currency":"CNY","total_balance":"110","granted_balance":"10","topped_up_balance":"100"},{"currency":"USD","total_balance":2.5}]}"#).unwrap();
    assert_eq!(json(&metrics)[0]["data"]["remaining"], "110");
    assert_eq!(json(&metrics)[0]["data"]["categories"][1]["amount"], "100");
    assert_eq!(json(&metrics)[1]["data"]["remaining"], "2.5");
    for (raw, expected) in [
        ("0", Some("0")),
        ("-1.25", Some("-1.25")),
        ("1e-28", Some("0.0000000000000000000000000001")),
        ("1e-29", None),
        ("\"NaN\"", None),
        ("{}", None),
        ("true", None),
    ] {
        let value = parse_deepseek_allowance(&format!(
            r#"{{"is_available":false,"balance_infos":[{{"currency":"CNY","total_balance":{raw}}}]}}"#
        ));
        match expected {
            Some(expected) => assert_eq!(json(value.unwrap())[0]["data"]["remaining"], expected),
            None => assert!(value.is_err(), "{raw}"),
        }
    }
    assert!(parse_deepseek_allowance(r#"{"is_available":true,"balance_infos":[{"currency":"CNY","total_balance":0},{"currency":"CNY","total_balance":0}]}"#).is_err());
}

#[test]
fn allowance_openrouter_is_only_key_budget_with_unknown_zero_and_unlimited_distinct() {
    for (body, state, amount) in [
        (
            r#"{"data":{"limit":100,"limit_remaining":25,"effective_budget":{"remaining_usd":0},"usage":75}}"#,
            "AVAILABLE",
            Some("25"),
        ),
        (
            r#"{"data":{"limit":null,"limit_remaining":null}}"#,
            "UNLIMITED",
            None,
        ),
        (
            r#"{"data":{"limit":100,"limit_remaining":0}}"#,
            "AVAILABLE",
            Some("0"),
        ),
        (r#"{"data":{"limit":100}}"#, "UNKNOWN", None),
    ] {
        let value = json(parse_openrouter_allowance(body).unwrap());
        assert_eq!(value[0]["state"], state);
        assert_eq!(value[0]["scope"], "KEY");
        if let Some(amount) = amount {
            assert_eq!(value[0]["data"]["remaining"], amount);
        } else {
            assert!(value[0]["data"].is_null());
        }
    }
    assert!(
        parse_openrouter_allowance(r#"{"error":{"message":"private"},"data":{"limit":null}}"#)
            .is_err()
    );
}

#[test]
fn allowance_openrouter_account_balance_subtracts_exact_totals_without_exposing_usage() {
    for (raw, remaining) in [
        (
            r#"{"data":{"total_credits":20,"total_usage":0.286026672}}"#,
            "19.713973328",
        ),
        (r#"{"data":{"total_credits":0,"total_usage":0}}"#, "0"),
        (r#"{"data":{"total_credits":1,"total_usage":2}}"#, "-1"),
        (
            r#"{"data":{"total_credits":"9007199254740993.000000000001","total_usage":"0.000000000001"}}"#,
            "9007199254740993",
        ),
    ] {
        let value = json(parse_openrouter_credits(raw).unwrap());
        assert_eq!(value["scope"], "ACCOUNT");
        assert_eq!(value["data"]["currency"], "USD");
        assert_eq!(value["data"]["remaining"], remaining);
        assert!(!value.to_string().contains("total_usage"));
    }
    for raw in [
        r#"{"data":{"total_credits":20}}"#,
        r#"{"data":{"total_credits":null,"total_usage":0}}"#,
        r#"{"data":{"total_credits":true,"total_usage":0}}"#,
        r#"{"data":{"total_credits":-1,"total_usage":0}}"#,
        r#"{"data":{"total_credits":20,"total_usage":-1}}"#,
        r#"{"data":{"total_credits":1,"total_usage":1e-29}}"#,
        r#"{"data":{"total_credits":"79228162514264337593543950335","total_usage":"0.1"}}"#,
        r#"{"error":{"message":"private"},"data":{"total_credits":20,"total_usage":0}}"#,
    ] {
        assert!(parse_openrouter_credits(raw).is_err(), "{raw}");
    }
}

#[test]
fn allowance_cline_account_envelopes_identity_and_native_credit_scale_are_strict() {
    for profile in [r#"{"id":"u_a"}"#, r#"{"success":true,"data":{"id":"u_a"}}"#] {
        assert_eq!(parse_cline_profile(profile).unwrap(), "u_a");
    }
    for wallet in [
        r#"{"userId":"u_a","balance":12345}"#,
        r#"{"success":true,"data":{"userId":"u_a","balance":12345}}"#,
    ] {
        assert_eq!(
            json(parse_cline_wallet(wallet, "u_a").unwrap())["data"]["remaining"],
            "1.2345"
        );
        assert!(parse_cline_wallet(wallet, "u_b").is_err());
    }
    for success in ["false", "0", "\"true\"", "null"] {
        assert!(
            parse_cline_profile(&format!(r#"{{"success":{success},"data":{{"id":"u_a"}}}}"#))
                .is_err()
        );
        assert!(
            parse_cline_wallet(
                &format!(r#"{{"success":{success},"data":{{"userId":"u_a","balance":12345}}}}"#),
                "u_a"
            )
            .is_err()
        );
    }
    assert!(parse_cline_profile(r#"{"data":{"id":"u_a"}}"#).is_err());
    assert!(parse_cline_wallet(r#"{"userId":"u_a","balance":1e-28}"#, "u_a").is_err());
}

#[test]
fn allowance_cline_pass_windows_keep_partial_data_and_nanosecond_resets() {
    let value = json(parse_cline_pass(r#"{"success":true,"data":{"limits":[{"type":"five_hour","percentUsed":82,"resetsAt":"2026-10-11T15:37:19.56967282Z"},{"type":"weekly","percentUsed":41,"resetsAt":false},{"type":"monthly","percentUsed":23}]}}"#).unwrap());
    for (i, expected) in ["18", "59", "77"].into_iter().enumerate() {
        assert_eq!(value[i]["data"]["remaining_percent"], expected);
    }
    assert_eq!(value[0]["data"]["resets_at"], 1791733039569_i64);
    assert_eq!(value[1]["data"]["reset_state"], "INVALID");
    assert_eq!(value[1]["error"]["code"], "INVALID_RESPONSE");
    assert_eq!(value[2]["data"]["reset_state"], "NOT_PROVIDED");
    for body in [
        r#"{"success":false,"data":{"limits":[]}}"#,
        r#"{"data":{"limits":[]}}"#,
        r#"{"success":true,"data":{"limits":null}}"#,
        r#"{"success":true,"data":{"limits":[{"type":"five_hour","percentUsed":0},{"type":"five_hour","percentUsed":0}]}}"#,
    ] {
        assert!(parse_cline_pass(body).is_err());
    }
    let empty = parse_cline_pass(r#"{"success":true,"data":{"limits":[]}}"#).unwrap();
    assert!(
        empty
            .iter()
            .all(|metric| metric.state() == AllowanceState::Unknown)
    );
    let missing =
        parse_cline_pass(r#"{"success":true,"data":{"limits":[{"type":"five_hour"}]}}"#).unwrap();
    assert!(
        missing
            .iter()
            .all(|metric| metric.state() == AllowanceState::Unknown)
    );
}

#[test]
fn allowance_new_api_boolean_code_native_precision_and_independent_account_quota() {
    let value = json(
        parse_new_api_allowance(
            r#"{"code":true,"data":{"total_available":9007199254740993,"unlimited_quota":false}}"#,
        )
        .unwrap(),
    );
    assert_eq!(value[0]["data"]["remaining"], "9007199254740993");
    assert_eq!(value[0]["data"]["unit_code"], "NEW_API_QUOTA");
    let value = json(parse_new_api_allowance(r#"{"code":true,"data":{"total_available":0,"unlimited_quota":true,"user_quota":{"total_available":1200}}}"#).unwrap());
    assert_eq!(value[0]["state"], "UNLIMITED");
    assert_eq!(value[1]["scope"], "ACCOUNT");
    assert_eq!(value[1]["data"]["remaining"], "1200");
    for code in ["0", "200", "false", "\"true\""] {
        assert!(
            parse_new_api_allowance(&format!(
                r#"{{"code":{code},"data":{{"total_available":1,"unlimited_quota":false}}}}"#
            ))
            .is_err()
        );
    }
    let value = parse_new_api_allowance(r#"{"code":true,"data":{"total_available":-1.25,"unlimited_quota":false,"user_quota":{"total_available":true}}}"#).unwrap();
    assert_eq!(json(&value)[0]["data"]["remaining"], "-1.25");
    assert_eq!(value[1].state(), AllowanceState::Failed);
}

// Synthetic fixtures, 2026-11-02. Go fields: anomalyco/opencode packages/core/src/usage-limits.ts
// and packages/console/app/src/routes/zen/go/v1/usage.ts; Command alpha shape:
// https://github.com/CommandCodeAI/command-code/issues/1081 (a first-hand report, not a full schema).
#[test]
fn allowance_go_three_windows_partial_fields_and_upstream_status_remain_independent() {
    let value = json(parse_opencode_go_allowance(r#"{"usage":{"rolling":{"status":"ok","percent":5,"resetsAt":"2026-09-19T19:10:07.880Z"},"weekly":{"status":"rate-limited","percent":46},"monthly":{"status":"ok","percent":41,"resetsAt":"invalid"}}}"#,200).unwrap());
    for (i, expected) in ["95", "54", "59"].into_iter().enumerate() {
        assert_eq!(value[i]["data"]["remaining_percent"], expected);
    }
    assert_eq!(value[0]["data"]["resets_at"], 1789845007880_i64);
    assert_eq!(value[1]["data"]["upstream_limited"], true);
    assert_eq!(value[2]["error"]["code"], "INVALID_RESPONSE");
    let value=parse_opencode_go_allowance(r#"{"usage":{"rolling":{"status":"ok"},"weekly":{"status":"unknown","percent":1},"monthly":{"status":"ok","percent":101}}}"#,200).unwrap();
    assert_eq!(value[0].state(), AllowanceState::Unknown);
    assert_eq!(value[1].state(), AllowanceState::Failed);
    assert_eq!(json(&value)[2]["data"]["remaining_percent"], "0");
}

#[test]
fn allowance_go_only_exact_tagged_403_establishes_no_subscription() {
    let body = r#"{"type":"error","error":{"type":"EntitlementError","message":"private"}}"#;
    let metrics = parse_opencode_go_allowance(body, 403).unwrap();
    assert_eq!(metrics.len(), 3);
    assert!(metrics.iter().all(|metric|metric.state()==AllowanceState::NotSubscribed && metric.error.is_none()));
    assert_eq!(
        parse_opencode_go_allowance(body, 200).unwrap_err().code,
        AllowanceErrorCode::UpstreamBusinessError
    );
    for body in [
        r#"{"error":{"type":"EntitlementError"}}"#,
        r#"{"type":"error","error":{"type":"AuthError"}}"#,
        r#"{"message":"subscription required"}"#,
        "<html>private</html>",
    ] {
        assert_eq!(
            parse_opencode_go_allowance(body, 403).unwrap_err().code,
            AllowanceErrorCode::QueryPermissionDenied
        );
    }
}

#[test]
fn allowance_command_three_pools_and_two_windows_keep_exact_values_and_millisecond_resets() {
    let value=json(parse_command_allowance(r#"{"credits":{"monthlyCredits":0.0840296077,"purchasedCredits":2,"freeCredits":0,"belowThreshold":false},"windowLimits":{"limited":true,"fiveHour":{"used":3,"cap":10,"exceeded":true,"resetAt":1790100955323},"weekly":{"used":12,"cap":40,"resetAt":0}}}"#).unwrap());
    assert_eq!(value.as_array().unwrap().len(), 5);
    for (i, expected) in ["0.0840296077", "2", "0"].into_iter().enumerate() {
        assert_eq!(value[i]["data"]["remaining"], expected);
        assert_eq!(value[i]["data"]["unit_code"], "COMMAND_CREDITS");
    }
    assert_eq!(value[3]["data"]["remaining_percent"], "70");
    assert_eq!(value[3]["data"]["upstream_limited"], true);
    assert_eq!(value[4]["data"]["remaining_percent"], "70");
    assert_eq!(value[3]["data"]["resets_at"], 1790100955323_i64);
    assert_eq!(value[4]["data"]["reset_state"], "NOT_PROVIDED");
    assert!(value[4]["data"]["resets_at"].is_null());
}

#[test]
fn allowance_command_missing_pools_payg_and_unknown_window_flag_do_not_invent_values() {
    let metrics=parse_command_allowance(r#"{"credits":{"monthlyCredits":1,"purchasedCredits":2},"windowLimits":{"limited":false,"fiveHour":{"used":1,"cap":2}}}"#).unwrap();
    assert_eq!(metrics.len(), 2);
    assert!(
        metrics
            .iter()
            .all(|metric| metric.data().kind() == AllowanceKind::Points)
    );
    for limits in [
        "",
        r#", "windowLimits":{}"#,
        r#", "windowLimits":{"limited":"true"}"#,
    ] {
        let metrics =
            parse_command_allowance(&format!(r#"{{"credits":{{"monthlyCredits":1}}{limits}}}"#))
                .unwrap();
        assert_eq!(metrics[0].state(), AllowanceState::Available);
        assert_eq!(metrics[1].state(), AllowanceState::Unknown);
    }
    let metrics = parse_command_allowance("{}").unwrap();
    assert_eq!(
        allowance_key_status(&metrics, None),
        AllowanceStatus::Failed
    );
    let metrics = parse_command_allowance(
        r#"{"credits":{"monthlyCredits":1,"freeCredits":false},"windowLimits":{"limited":false}}"#,
    )
    .unwrap();
    assert_eq!(metrics[0].state(), AllowanceState::Available);
    assert_eq!(metrics[1].state(), AllowanceState::Failed);
}

#[test]
fn allowance_command_window_ratio_denominator_errors_and_invalid_reset_stay_local() {
    for (used, cap, expected, state) in [
        ("4", "3", Some("0"), AllowanceState::Available),
        ("2", "3", Some("33.333"), AllowanceState::Available),
        ("1", "0", None, AllowanceState::Unknown),
        ("-1", "3", None, AllowanceState::Failed),
    ] {
        let metrics=parse_command_allowance(&format!(r#"{{"credits":{{"monthlyCredits":1}},"windowLimits":{{"limited":true,"fiveHour":{{"used":{used},"cap":{cap},"resetAt":"wrong"}}}}}}"#)).unwrap();
        assert_eq!(metrics[0].state(), AllowanceState::Available);
        assert_eq!(metrics[1].state(), state);
        if let Some(expected) = expected {
            let value = json(&metrics);
            assert_eq!(value[1]["data"]["remaining_percent"], expected);
            assert_eq!(value[1]["data"]["reset_state"], "INVALID");
            assert_eq!(value[1]["error"]["code"], "INVALID_RESPONSE");
        }
    }
    assert_eq!(
        parse_command_allowance(
            r#"{"error":{"message":"private"},"credits":{"monthlyCredits":1}}"#
        )
        .unwrap_err()
        .code,
        AllowanceErrorCode::UpstreamBusinessError
    );
}

#[test]
fn allowance_strategy_registry_has_exactly_the_seven_current_channels() {
    use crate::channel::ChannelType;
    let supported: Vec<_> = ChannelType::ALL
        .into_iter()
        .filter(|channel| AllowanceStrategy::for_channel(*channel).is_some())
        .collect();
    assert_eq!(
        supported,
        vec![
            ChannelType::Deepseek,
            ChannelType::Clinepass,
            ChannelType::Openrouter,
            ChannelType::NewApi,
            ChannelType::OpencodeGo,
            ChannelType::CommandCode,
            ChannelType::OllamaCloud,
        ]
    );
}

#[test]
fn ollama_cloud_balance_pools_keep_exact_values_and_independent_states() {
    for (body, states, balances, status) in [
        (
            r#"{"included":{"balance_usd":72.500000000000000001,"allowance_usd":100,"period":{"from":"ignored"}},"purchased":{"balance_usd":25}}"#,
            ["AVAILABLE", "AVAILABLE"],
            [Some("72.500000000000000001"), Some("25")],
            AllowanceStatus::Success,
        ),
        (
            r#"{"included":{"balance_usd":0},"purchased":{"balance_usd":0}}"#,
            ["AVAILABLE", "AVAILABLE"],
            [Some("0"), Some("0")],
            AllowanceStatus::Success,
        ),
        (
            r#"{"included":{"session":{"remaining_percent":75},"weekly":{"remaining_percent":40}},"purchased":{"balance_usd":3.125}}"#,
            ["UNKNOWN", "AVAILABLE"],
            [None, Some("3.125")],
            AllowanceStatus::Partial,
        ),
        (
            r#"{"included":{"balance_usd":1e-29},"purchased":{"balance_usd":18}}"#,
            ["FAILED", "AVAILABLE"],
            [None, Some("18")],
            AllowanceStatus::Partial,
        ),
        (
            r#"{"included":{"balance_usd":0},"purchased":{"balance_usd":null}}"#,
            ["AVAILABLE", "FAILED"],
            [Some("0"), None],
            AllowanceStatus::Partial,
        ),
        (
            r#"{"included":false,"purchased":{"balance_usd":"5"}}"#,
            ["FAILED", "FAILED"],
            [None, None],
            AllowanceStatus::Failed,
        ),
        (
            r#"{"purchased":{}}"#,
            ["UNKNOWN", "UNKNOWN"],
            [None, None],
            AllowanceStatus::Failed,
        ),
    ] {
        let metrics = parse_ollama_cloud_allowance(body).unwrap();
        assert_eq!(allowance_key_status(&metrics, None), status);
        assert_eq!(metrics.len(), 2);
        for ((metric, id), (state, amount)) in metrics
            .into_iter()
            .zip(["ollama_cloud.included.USD", "ollama_cloud.purchased.USD"])
            .zip(states.into_iter().zip(balances))
        {
            let value = json(metric);
            assert_eq!(value["metric_id"], id);
            assert_eq!(value["kind"], "MONEY");
            assert_eq!(value["scope"], "ACCOUNT");
            assert_eq!(value["state"], state);
            assert_eq!(value["data"]["remaining"].as_str(), amount);
            if amount.is_some() {
                assert_eq!(value["data"]["currency"], "USD");
                assert_eq!(value["data"]["categories"], serde_json::json!([]));
            }
            if state == "FAILED" {
                assert_eq!(value["error"]["code"], "INVALID_RESPONSE");
            } else {
                assert!(value["error"].is_null());
            }
        }
    }
    for (body, code) in [
        ("{", AllowanceErrorCode::InvalidJson),
        ("[]", AllowanceErrorCode::InvalidResponse),
        (
            r#"{"error":{"message":"synthetic private body"}}"#,
            AllowanceErrorCode::UpstreamBusinessError,
        ),
    ] {
        assert_eq!(parse_ollama_cloud_allowance(body).unwrap_err().code, code);
    }
}
