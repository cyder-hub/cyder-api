use super::*;
use rust_decimal::Decimal;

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
