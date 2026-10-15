use crate::cost::rate_card::CurrencyCode;
use std::str::FromStr;

use rust_decimal::Decimal;

use super::*;

fn evaluate(expression: &str, response: &str) -> Result<String, ProviderBalanceExpressionError> {
    CompiledBalanceExpression::compile(expression)
        .and_then(|compiled| compiled.evaluate(response))
        .map(ProviderBalanceAmount::normalized_string)
}

fn balanced_addition(leaf_count: usize) -> String {
    if leaf_count == 1 {
        return "1".to_string();
    }
    let left_count = leaf_count / 2;
    format!(
        "({} + {})",
        balanced_addition(left_count),
        balanced_addition(leaf_count - left_count)
    )
}

#[test]
fn config_accepts_complete_http_urls_and_all_supported_auth_types() {
    for auth_type in ProviderBalanceAuthType::ALL {
        let config = ProviderBalanceQueryConfig {
            url: "https://balance.example.test/v1/credits?scope=all".to_string(),
            auth_type,
            currency: CurrencyCode::parse("USD").unwrap(),
            use_proxy: false,
            expression: "num(\"/balance\")".to_string(),
        };
        assert_eq!(config.validate(), Ok(()));
    }
    let uppercase_scheme = ProviderBalanceQueryConfig {
        url: "HTTPS://balance.example.test/value".to_string(),
        auth_type: ProviderBalanceAuthType::BearerApiKey,
        currency: CurrencyCode::parse("CNY").unwrap(),
        use_proxy: false,
        expression: "1".to_string(),
    };
    assert_eq!(uppercase_scheme.validate(), Ok(()));
}

#[test]
fn config_rejects_unsafe_or_incomplete_urls() {
    for url in [
        "",
        "/v1/balance",
        "ftp://balance.example.test/value",
        "https:///value",
        "https://user@balance.example.test/value",
        "https://@balance.example.test/value",
        "https://user:pass@balance.example.test/value",
        "https://balance.example.test/value#secret",
        "https://balance.example.test/value\n",
    ] {
        let config = ProviderBalanceQueryConfig {
            url: url.to_string(),
            auth_type: ProviderBalanceAuthType::BearerApiKey,
            currency: CurrencyCode::parse("CNY").unwrap(),
            use_proxy: false,
            expression: "num(\"/balance\")".to_string(),
        };
        assert_eq!(
            config.validate(),
            Err(ProviderBalanceConfigError::InvalidUrl),
            "{url:?}"
        );
    }
    let mut too_long = "https://balance.example.test/".to_string();
    too_long.push_str(&"a".repeat(BALANCE_QUERY_URL_MAX_BYTES));
    let config = ProviderBalanceQueryConfig {
        url: too_long,
        auth_type: ProviderBalanceAuthType::BearerApiKey,
        currency: CurrencyCode::parse("CNY").unwrap(),
        use_proxy: false,
        expression: "num(\"/balance\")".to_string(),
    };
    assert_eq!(
        config.validate(),
        Err(ProviderBalanceConfigError::InvalidUrl)
    );
}

#[test]
fn provider_examples_preserve_exact_decimal_values() {
    assert_eq!(
        evaluate(
            "num(\"/balance_infos/0/total_balance\")",
            r#"{"balance_infos":[{"total_balance":"29.05"}]}"#,
        ),
        Ok("29.05".to_string())
    );
    assert_eq!(
        evaluate(
            "num(\"/data/total_credits\") - num(\"/data/total_usage\")",
            r#"{"data":{"total_credits":20,"total_usage":0.28406131}}"#,
        ),
        Ok("19.71593869".to_string())
    );
    assert_eq!(
        evaluate("num(\"/balance\")", r#"{"balance":29.05}"#),
        Ok("29.05".to_string())
    );
}

#[test]
fn pointers_numbers_unary_operators_and_division_use_decimal_semantics() {
    assert_eq!(
        evaluate(
            "-num(\"/a~1b/~0value/1\") + +num(\"/zero\") + 1 / 2",
            r#"{"a/b":{"~value":["1","-2.50"]},"zero":0}"#,
        ),
        Ok("3".to_string())
    );
    assert_eq!(evaluate("1 / 2", "null"), Ok("0.5".to_string()));
    assert_eq!(evaluate("-0.000", "null"), Ok("0".to_string()));
    assert_eq!(
        evaluate("num(\"\")", "12345678901234567890.12345678"),
        Ok("12345678901234567890.12345678".to_string())
    );
}

#[test]
fn amount_formatting_and_checked_arithmetic_cover_boundaries() {
    let one = ProviderBalanceAmount::parse("1").unwrap();
    let two = ProviderBalanceAmount::parse("2.000").unwrap();
    assert_eq!(two.normalized_string(), "2");
    assert_eq!(one.checked_div(two).unwrap().normalized_string(), "0.5");
    assert_eq!(
        ProviderBalanceAmount::parse("10")
            .unwrap()
            .checked_add(ProviderBalanceAmount::parse("20").unwrap())
            .unwrap()
            .normalized_string(),
        "30"
    );
    assert_eq!(
        one.checked_div(ProviderBalanceAmount::ZERO),
        Err(ProviderBalanceAmountError::DivisionByZero)
    );
    let max = ProviderBalanceAmount::from_decimal(Decimal::MAX);
    assert_eq!(
        max.checked_add(one),
        Err(ProviderBalanceAmountError::ArithmeticOverflow)
    );
    assert_eq!(
        max.checked_mul(two),
        Err(ProviderBalanceAmountError::ArithmeticOverflow)
    );
    assert_eq!(
        ProviderBalanceAmount::parse("0.0000000000000000000000000001")
            .unwrap()
            .normalized_string(),
        "0.0000000000000000000000000001"
    );
    assert_eq!(
        ProviderBalanceAmount::parse("79228162514264337593543950336"),
        Err(ProviderBalanceAmountError::InvalidDecimal)
    );
}

#[test]
fn expression_rejects_missing_non_numeric_invalid_and_division_failures() {
    let compiled = CompiledBalanceExpression::compile("num(\"/balance\")").unwrap();
    assert_eq!(
        compiled.evaluate(r#"{"other":1}"#),
        Err(ProviderBalanceExpressionError::JsonPointerNotFound)
    );
    for response in [
        r#"{"balance":null}"#,
        r#"{"balance":true}"#,
        r#"{"balance":{}}"#,
        r#"{"balance":[]}"#,
    ] {
        assert_eq!(
            compiled.evaluate(response),
            Err(ProviderBalanceExpressionError::NonNumericValue)
        );
    }
    assert_eq!(
        compiled.evaluate(r#"{"balance":"not-a-number"}"#),
        Err(ProviderBalanceExpressionError::InvalidDecimal)
    );
    assert_eq!(
        compiled
            .evaluate(r#"{"balance":1e-12}"#)
            .unwrap()
            .to_string(),
        "0.000000000001"
    );
    assert_eq!(
        compiled.evaluate(r#"{"balance":79228162514264337593543950336}"#),
        Err(ProviderBalanceExpressionError::InvalidDecimal)
    );
    assert_eq!(
        compiled.evaluate("not-json"),
        Err(ProviderBalanceExpressionError::InvalidJson)
    );
    assert_eq!(
        evaluate("1 / 0", "null"),
        Err(ProviderBalanceExpressionError::ArithmeticError)
    );
}

#[test]
fn expression_whitelist_rejects_every_script_capability() {
    for expression in [
        "value",
        "value = 1",
        "num(\"/balance\").field",
        "other(\"/balance\")",
        "num(\"/balance\"); 1",
        "if true { 1 } else { 2 }",
        "while true { 1 }",
        "for x in [1] { x }",
        "import \"module\"",
        "|| 1",
        "[1, 2]",
        "#{ value: 1 }",
        "num(variable)",
        "\"/balance\"",
        "num(\"/balance\", \"/other\")",
        "1 % 2",
        "2 ** 3",
        "1/**/+2",
        "1//2",
        "1 < 2",
    ] {
        assert!(
            CompiledBalanceExpression::compile(expression).is_err(),
            "{expression}"
        );
    }
}

#[test]
fn expression_limits_are_enforced() {
    assert!(matches!(
        CompiledBalanceExpression::compile(" "),
        Err(ProviderBalanceExpressionError::Empty)
    ));
    assert!(matches!(
        CompiledBalanceExpression::compile(&"1".repeat(BALANCE_EXPRESSION_MAX_BYTES + 1)),
        Err(ProviderBalanceExpressionError::TooLong)
    ));
    let too_many_calls = std::iter::repeat_n("num(\"/balance\")", 33)
        .collect::<Vec<_>>()
        .join(" + ");
    assert!(matches!(
        CompiledBalanceExpression::compile(&too_many_calls),
        Err(ProviderBalanceExpressionError::NumCallLimitExceeded)
    ));
    let too_deep = format!(
        "{}1{}",
        "(".repeat(BALANCE_EXPRESSION_MAX_DEPTH + 1),
        ")".repeat(BALANCE_EXPRESSION_MAX_DEPTH + 1)
    );
    assert!(matches!(
        CompiledBalanceExpression::compile(&too_deep),
        Err(ProviderBalanceExpressionError::InvalidSyntax)
            | Err(ProviderBalanceExpressionError::DepthLimitExceeded)
    ));

    let operation_heavy = balanced_addition(300);
    assert!(operation_heavy.len() <= BALANCE_EXPRESSION_MAX_BYTES);
    let compiled = CompiledBalanceExpression::compile(&operation_heavy).unwrap();
    assert_eq!(
        compiled.evaluate("null"),
        Err(ProviderBalanceExpressionError::OperationLimitExceeded)
    );
}

#[test]
fn response_depth_and_pointer_syntax_are_bounded() {
    let mut accepted = "1".to_string();
    for _ in 0..BALANCE_RESPONSE_MAX_JSON_DEPTH {
        accepted = format!("[{accepted}]");
    }
    assert_eq!(
        evaluate(
            &format!("num(\"{}\")", "/0".repeat(BALANCE_RESPONSE_MAX_JSON_DEPTH)),
            &accepted
        ),
        Ok("1".to_string())
    );
    let rejected = format!("[{accepted}]");
    assert_eq!(
        evaluate("num(\"/0\")", &rejected),
        Err(ProviderBalanceExpressionError::JsonDepthLimitExceeded)
    );
    assert_eq!(
        evaluate("num(\"not/a/pointer\")", r#"{"balance":1}"#),
        Err(ProviderBalanceExpressionError::InvalidJsonPointer)
    );
    assert_eq!(
        evaluate("num(\"/~2\")", r#"{"~2":1}"#),
        Err(ProviderBalanceExpressionError::InvalidJsonPointer)
    );
}

#[test]
fn compiled_expression_does_not_leak_response_context_between_keys() {
    let compiled = CompiledBalanceExpression::compile("num(\"/balance\")").unwrap();
    assert_eq!(
        compiled
            .evaluate(r#"{"balance":"10.25"}"#)
            .unwrap()
            .to_string(),
        "10.25"
    );
    assert_eq!(
        compiled
            .evaluate(r#"{"balance":"-3"}"#)
            .unwrap()
            .to_string(),
        "-3"
    );
    assert_eq!(
        compiled.evaluate(r#"{"missing":"10.25"}"#),
        Err(ProviderBalanceExpressionError::JsonPointerNotFound)
    );
}

#[test]
fn auth_and_config_serde_are_strict_and_stable() {
    let config: ProviderBalanceQueryConfig = serde_json::from_str(
        r#"{"url":"https://example.test/balance","auth_type":"VERTEX_OAUTH","currency":"xau","use_proxy":true,"expression":"num(\"/balance\")"}"#,
    )
    .unwrap();
    assert_eq!(config.auth_type, ProviderBalanceAuthType::VertexOauth);
    assert_eq!(config.currency.as_str(), "XAU");
    config.validate().unwrap();
    assert!(serde_json::from_str::<ProviderBalanceQueryConfig>(
        r#"{"url":"https://example.test/balance","auth_type":"BEARER_API_KEY","currency":"USD","use_proxy":false,"expression":"1","extra":true}"#,
    )
    .is_err());
    assert!(Decimal::from_str("29.05").is_ok());
}
