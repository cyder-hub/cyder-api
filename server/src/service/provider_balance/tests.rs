use super::*;

#[test]
fn provider_balance_limits_are_bounded() {
    let service = ProviderBalanceService::with_limits(2, Duration::from_millis(50));
    assert_eq!(service.available_permits(), 2);
}
