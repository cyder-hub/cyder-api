use super::*;

#[test]
fn fixed_stream_mode_is_independent_of_body() {
    assert!(resolve_stream_mode(
        StreamMode::Fixed(true),
        &serde_json::json!({"stream": false})
    ));
    assert!(!resolve_stream_mode(
        StreamMode::Fixed(false),
        &serde_json::json!({"stream": true})
    ));
}
