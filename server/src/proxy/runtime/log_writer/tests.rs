use super::*;

#[test]
fn evidence_error_messages_are_bounded() {
    assert_eq!(truncate("abcdef", 3), "abc");
}
