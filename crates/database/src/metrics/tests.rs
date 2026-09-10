use super::*;

#[test]
fn metric_addition_is_checked_at_i64_boundary() {
    assert_eq!(
        checked_metric_add(i64::MAX - 1, 1, "test").unwrap(),
        i64::MAX
    );
    assert!(checked_metric_add(i64::MAX, 1, "test").is_err());
    assert!(checked_metric_add(-1, 0, "test").is_err());
}

#[test]
fn usage_aggregate_checked_add_rejects_overflow() {
    let mut aggregate = MetricUsageAggregate::default();
    aggregate.token_output.known_sum = i64::MAX;
    let mut delta = MetricUsageAggregate::default();
    delta.token_output.known_sum = 1;
    assert!(aggregate.checked_add_assign(&delta).is_err());
}
