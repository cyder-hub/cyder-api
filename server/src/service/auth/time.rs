//! Authentication database timestamps use milliseconds; JWT/TOTP use seconds.
pub(super) fn seconds_to_millis(seconds: i64) -> Option<i64> {
    (seconds >= 0).then(|| seconds.checked_mul(1000)).flatten()
}
pub(super) fn millis_to_seconds(milliseconds: i64) -> Option<i64> {
    (milliseconds >= 0).then_some(milliseconds / 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authentication_time_boundaries_are_checked_and_expiry_rounds_down() {
        assert_eq!(seconds_to_millis(1_800_000_000), Some(1_800_000_000_000));
        assert_eq!(millis_to_seconds(1_800_000_000_999), Some(1_800_000_000));
        assert_eq!(seconds_to_millis(i64::MAX), None);
        assert_eq!(seconds_to_millis(-1), None);
        assert_eq!(millis_to_seconds(-1), None);
    }
}
