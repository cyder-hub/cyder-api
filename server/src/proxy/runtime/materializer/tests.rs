use super::*;

#[test]
fn forwarded_headers_drop_credentials_and_transport_ownership() {
    let mut input = HeaderMap::new();
    input.insert(AUTHORIZATION, HeaderValue::from_static("Bearer secret"));
    input.insert(CONTENT_LENGTH, HeaderValue::from_static("10"));
    input.insert("x-operator", HeaderValue::from_static("kept"));
    let output = build_headers(&input, DownstreamProtocol::Openai, UpstreamProtocol::Openai);
    assert!(!output.contains_key(AUTHORIZATION));
    assert!(!output.contains_key(CONTENT_LENGTH));
    assert_eq!(output.get("x-operator").unwrap(), "kept");
}
