use super::*;

#[test]
fn gemini_same_wire_media_and_future_parts_remain_raw() {
    let request = json!({"contents":[{"role":"user","parts":[
        {"inlineData":{"mimeType":"video/mp4","data":"aGVsbG8=","displayName":"clip.mp4"}},
        {"fileData":{"mimeType":"video/mp4","fileUri":"files/native-fixture"}},
        {"futureMedia":{"opaque":true}}
    ]}]});
    let transformed = transform_request_data(
        &crate::test_transform_context(),
        request.clone(),
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Gemini,
        false,
    )
    .expect("same-wire Gemini media must bypass cross-wire classification");
    assert_eq!(transformed.value, request);
    validate_final_generation_request_for_downstream(
        &transformed.value,
        DownstreamProtocol::Gemini,
        UpstreamProtocol::Gemini,
        &ChannelApiIdentity {
            channel_type: ChannelType::Gemini,
            api_id: ChannelApiId::GenerateContent,
        },
    )
    .expect("same-wire native media must pass the raw final boundary");
}

#[test]
fn unportable_multimodal_inputs_fail_closed_without_payload_disclosure() {
    const PRIVATE_MARKER: &str = "multimodal-private-marker";
    let cases = [
        (
            DownstreamProtocol::Responses,
            json!({
                "model": "gpt-5",
                "input": [{"type":"message","role":"user","content":[
                    {"type":"input_file","filename":"remote.pdf","file_url":"https://files.example.com/remote.pdf"}
                ]}]
            }),
        ),
        (
            DownstreamProtocol::Anthropic,
            json!({
                "model": "claude",
                "max_tokens": 64,
                "messages": [{"role":"user","content":[
                    {"type":"document","source":{"type":"file","file_id":PRIVATE_MARKER}}
                ]}]
            }),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[
                {"inlineData":{"mimeType":"video/mp4","data":"ZmFrZQ=="}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[
                {"fileData":{"mimeType":"application/pdf","fileUri":"https://generativelanguage.googleapis.com/v1beta/files/abc"}}
            ]}]}),
        ),
        (
            DownstreamProtocol::Gemini,
            json!({"contents":[{"role":"user","parts":[
                {"inlineData":{"mimeType":"application/octet-stream","data":PRIVATE_MARKER}}
            ]}]}),
        ),
    ];

    for (source, request) in cases {
        let failure = transform_request_data(
            &crate::test_transform_context(),
            request,
            source,
            UpstreamProtocol::Openai,
            false,
        )
        .expect_err("unportable multimodal input must fail before target send");
        assert!(matches!(
            failure.origin,
            TransformFailureOrigin::DownstreamInput | TransformFailureOrigin::TargetCapability
        ));
        assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
    }
}

#[test]
fn anthropic_same_wire_media_extensions_are_raw_and_cross_wire_outputs_fail_closed() {
    const PRIVATE_MARKER: &str = "anthropic-native-media-private-marker";
    let request = json!({
        "model":"claude","max_tokens":64,"messages":[{"role":"user","content":[
            {"type":"document","source":{"type":"file","file_id":"file_beta"}},
            {"type":"future_media","opaque":PRIVATE_MARKER}
        ]}]
    });
    let same_wire = transform_request_data(
        &crate::test_transform_context(),
        request.clone(),
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Anthropic,
        false,
    )
    .expect("same-wire Anthropic media must remain raw");
    assert_eq!(same_wire.value, request);
    validate_final_generation_request_for_downstream(
        &same_wire.value,
        DownstreamProtocol::Anthropic,
        UpstreamProtocol::Anthropic,
        &ChannelApiIdentity {
            channel_type: ChannelType::Anthropic,
            api_id: ChannelApiId::Messages,
        },
    )
    .expect("same-wire file and future media sources must pass the raw boundary");

    let response = json!({
        "id":"msg_media","type":"message","role":"assistant","model":"claude",
        "content":[{"type":"future_media","opaque":PRIVATE_MARKER}],
        "stop_reason":"end_turn","stop_sequence":null,
        "usage":{"input_tokens":1,"output_tokens":1}
    });
    let native = transform_result(
        &crate::test_transform_context(),
        response.clone(),
        UpstreamProtocol::Anthropic,
        DownstreamProtocol::Anthropic,
    )
    .expect("same-wire Anthropic output media must remain raw");
    assert_eq!(native.value.0, response);
    for downstream in [
        DownstreamProtocol::Openai,
        DownstreamProtocol::Responses,
        DownstreamProtocol::Gemini,
    ] {
        let failure = transform_result(
            &crate::test_transform_context(),
            response.clone(),
            UpstreamProtocol::Anthropic,
            downstream,
        )
        .expect_err("unknown Anthropic output media must fail closed cross-wire");
        assert_eq!(failure.origin, TransformFailureOrigin::UpstreamPayload);
        assert_eq!(
            failure.reason_code,
            TransformReasonCode::UnknownSemanticUnit
        );
        assert!(!format!("{failure:?}").contains(PRIVATE_MARKER));
    }
}
