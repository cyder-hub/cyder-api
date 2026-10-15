use super::*;

#[test]
fn phase1_balance_strategy_registration_is_closed() {
    for channel in ChannelType::ALL {
        let strategy = ProviderBalanceStrategy::for_channel(channel);
        assert_eq!(
            strategy.is_some(),
            matches!(
                channel,
                ChannelType::Deepseek | ChannelType::Openrouter | ChannelType::Siliconflow
            )
        );
        if let Some(strategy) = strategy {
            assert_eq!(strategy.channel(), channel);
            assert!(strategy.url().starts_with("https://"));
        }
    }
    assert_eq!(ProviderBalanceStrategy::ALL.len(), 3);
    assert_eq!(
        ProviderBalanceStrategy::Openrouter.currency().as_str(),
        "USD"
    );
    assert_eq!(ProviderBalanceStrategy::Deepseek.currency().as_str(), "CNY");
    assert_eq!(
        ProviderBalanceStrategy::Siliconflow.currency().as_str(),
        "CNY"
    );
}

#[test]
fn phase1_balance_strategy_deepseek_selects_unique_cny_in_any_position() {
    let parse = |body| ProviderBalanceStrategy::Deepseek.parse(body);
    assert_eq!(parse(r#"{"is_available":false,"balance_infos":[{"currency":"USD","total_balance":"88"},{"currency":"CNY","total_balance":"-0.1234567890123456789012345678"}]}"#).unwrap().normalized_string(), "-0.1234567890123456789012345678");
    for body in [
        r#"{"is_available":true,"balance_infos":[]}"#,
        r#"{"is_available":true,"balance_infos":[{"currency":"USD","total_balance":"1"}]}"#,
        r#"{"is_available":true,"balance_infos":[{"currency":"CNY","total_balance":"1"},{"currency":"CNY","total_balance":"2"}]}"#,
        r#"{"is_available":true,"balance_infos":[{"currency":"CNY","total_balance":0}]}"#,
    ] {
        assert!(parse(body).is_err(), "{body}");
    }
}

#[test]
fn phase1_balance_strategy_openrouter_preserves_numeric_lexemes() {
    let parse = |body| ProviderBalanceStrategy::Openrouter.parse(body);
    assert_eq!(
        parse(r#"{"data":{"total_credits":9007199254740993.123456789,"total_usage":0.123456789}}"#)
            .unwrap()
            .normalized_string(),
        "9007199254740993"
    );
    assert_eq!(
        parse(r#"{"data":{"total_credits":1e-28,"total_usage":2e-28}}"#)
            .unwrap()
            .normalized_string(),
        "-0.0000000000000000000000000001"
    );
    for body in [
        r#"{"data":{"total_credits":1e-29,"total_usage":0}}"#,
        r#"{"data":{"total_credits":79228162514264337593543950335,"total_usage":-1}}"#,
        r#"{"data":{"total_credits":"1","total_usage":0}}"#,
        r#"{"data":{"total_usage":0}}"#,
    ] {
        assert!(parse(body).is_err(), "{body}");
    }
}

#[test]
fn phase1_balance_strategy_siliconflow_requires_success_envelope() {
    let parse = |body| ProviderBalanceStrategy::Siliconflow.parse(body);
    assert_eq!(
        parse(r#"{"code":20000,"status":true,"data":{"totalBalance":"0"}}"#).unwrap(),
        ProviderBalanceAmount::ZERO
    );
    for body in [
        r#"{"code":20001,"status":true,"data":{"totalBalance":"999"}}"#,
        r#"{"code":20000,"status":false,"data":{"totalBalance":"999"}}"#,
        r#"{"code":20001,"status":false,"data":"upstream-private-error"}"#,
    ] {
        assert_eq!(
            parse(body),
            Err(ProviderBalanceParseError::UpstreamBusinessFailure)
        );
    }
    for body in [
        r#"{"code":20000,"status":true}"#,
        r#"{"code":20000,"status":true,"data":{}}"#,
        r#"{"code":20000,"status":true,"data":{"totalBalance":1}}"#,
    ] {
        assert!(parse(body).is_err());
    }
}

#[test]
fn phase1_balance_strategy_exact_decimal_rejects_rounding_and_overflow() {
    for (input, expected) in [
        ("1.2300", "1.23"),
        ("1.2300e2", "123"),
        ("10e-29", "0.0000000000000000000000000001"),
        (
            "79228162514264337593543950335",
            "79228162514264337593543950335",
        ),
    ] {
        assert_eq!(
            ProviderBalanceAmount::parse_exact(input)
                .unwrap()
                .normalized_string(),
            expected
        );
    }
    for input in [
        "1e-29",
        "0.12345678901234567890123456789",
        "79228162514264337593543950336",
        "1e999999999",
        "NaN",
        "inf",
        "1e2e3",
        " 1",
        ".",
        "",
    ] {
        assert!(
            ProviderBalanceAmount::parse_exact(input).is_err(),
            "{input}"
        );
    }
}

#[test]
fn phase1_balance_strategy_arithmetic_never_rounds_small_balances_away() {
    let large = ProviderBalanceAmount::parse_exact("79228162514264337593543950335").unwrap();
    let small = ProviderBalanceAmount::parse_exact("0.1").unwrap();
    assert_eq!(
        large.checked_add_exact(small),
        Err(ProviderBalanceAmountError::ArithmeticOverflow)
    );
    assert_eq!(
        large.checked_sub_exact(small),
        Err(ProviderBalanceAmountError::ArithmeticOverflow)
    );
    assert_eq!(
        small.checked_sub_exact(small).unwrap(),
        ProviderBalanceAmount::ZERO
    );
}
