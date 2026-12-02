use super::*;

fn check_message_shapes(source: DownstreamProtocol, field: &str, invalid: &[Value], future: Value) {
    let mut cells = 0;
    for channel_type in request_rule_channels() {
        for api in channel_type.definition().apis {
            if !api.implements_operation(RequestOperation::Conversation) {
                continue;
            }
            let target = ChannelApiIdentity {
                channel_type,
                api_id: api.id,
            };
            for stream in [false, true] {
                for messages in invalid {
                    let mut payload = text_request(source);
                    payload[field] = messages.clone();
                    if source != DownstreamProtocol::Gemini {
                        payload["stream"] = json!(stream);
                    }
                    let failure = assess(payload, source, target, stream)
                        .expect_err("known message shapes must not become an executable proof");
                    assert_eq!(failure.origin, TransformFailureOrigin::DownstreamInput);
                    assert_eq!(
                        failure.reason_code,
                        TransformReasonCode::InvalidProtocolShape
                    );
                    assert!(!format!("{failure:?}").contains("PRIVATE_BODY_MARKER"));
                    cells += 1;
                }
                if crate::protocols_share_wire_format(source, api.request_contract.wire_protocol())
                {
                    let mut payload = text_request(source);
                    payload[field] = future.clone();
                    if source != DownstreamProtocol::Gemini {
                        payload["stream"] = json!(stream);
                    }
                    let result = assess(payload, source, target, stream);
                    let positive = if channel_type == ChannelType::Deepseek {
                        result.expect_err("DeepSeek has no declared future content extension");
                        let mut baseline = text_request(source);
                        baseline["stream"] = json!(stream);
                        assess(baseline, source, target, stream).unwrap()
                    } else {
                        let positive = result.expect("native future message parts remain opaque");
                        assert_eq!(&positive.value.payload()[field], &future);
                        positive
                    };
                    positive
                        .value
                        .validate_after_patch(positive.value.payload())
                        .unwrap();
                    for messages in invalid {
                        let mut patched = positive.value.payload().clone();
                        patched[field] = messages.clone();
                        let before = patched.clone();
                        let error = positive.value.validate_after_patch(&patched).expect_err(
                            "Patch must not bypass the same known message shape checks",
                        );
                        assert_eq!(patched, before);
                        assert!(!format!("{error:?}").contains("PRIVATE_BODY_MARKER"));
                    }
                }
            }
        }
    }
    assert_eq!(cells, REQUEST_RULE_GENERATION_APIS * 2 * invalid.len());
}

#[test]
fn responses_known_message_parts_refuse_malformed_values_before_normalization_and_after_patch() {
    check_message_shapes(
        DownstreamProtocol::Responses,
        "input",
        &[
            json!([42]),
            json!([{"type":42}]),
            json!([{"type":"message","role":42,"content":"hello"}]),
            json!([{"type":"message","role":"user","content":42}]),
            json!([{"type":"message","role":"user","content":[42]}]),
            json!([{"type":"message","role":"user","content":[{"type":42}]}]),
            json!([{"type":"message","role":"user","content":[{"type":"input_text","text":42}]}]),
            json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":42}]}]),
            json!([{"type":"message","role":"assistant","content":[{"type":"refusal","refusal":42}]}]),
            json!([{"type":"reasoning","summary":[{"type":"summary_text","text":42}]}]),
        ],
        json!([{"type":"message","role":"user","content":[{"type":"future_content","PRIVATE_BODY_MARKER":{"type":42,"input_text":42}}]}]),
    );
}

#[test]
fn anthropic_known_message_parts_refuse_malformed_values_before_normalization_and_after_patch() {
    check_message_shapes(
        DownstreamProtocol::Anthropic,
        "messages",
        &[
            json!([42]),
            json!([{"role":42,"content":"hello"}]),
            json!([{"role":"user","content":42}]),
            json!([{"role":"user","content":[42]}]),
            json!([{"role":"user","content":[{"type":42}]}]),
            json!([{"role":"user","content":[{"type":"text","text":42}]}]),
            json!([{"role":"user","content":[{"type":"document","title":42,"source":{"type":"base64","media_type":"application/pdf","data":"ZmFrZQ=="}}]}]),
            json!([{"role":"assistant","content":[{"type":"thinking","thinking":42}]}]),
            json!([{"role":"assistant","content":[{"type":"tool_use","name":42,"input":{}}]}]),
            json!([{"role":"assistant","content":[{"type":"tool_use","name":"lookup","input":42}]}]),
        ],
        json!([{"role":"user","content":[{"type":"future_content","PRIVATE_BODY_MARKER":{"type":42,"text":42}}]}]),
    );
}

#[test]
fn gemini_known_message_parts_refuse_malformed_values_before_normalization_and_after_patch() {
    check_message_shapes(
        DownstreamProtocol::Gemini,
        "contents",
        &[
            json!([42]),
            json!([{"role":42,"parts":[{"text":"hello"}]}]),
            json!([{"parts":42}]),
            json!([{"parts":[42]}]),
            json!([{"parts":[{"text":42}]}]),
            json!([{"parts":[{"text":"hello","thought":42}]}]),
            json!([{"parts":[{"text":"hello","thoughtSignature":42}]}]),
            json!([{"parts":[{"inlineData":{"mimeType":"image/png","data":42}}]}]),
            json!([{"parts":[{"fileData":{"mimeType":42,"fileUri":"https://example.com/video"}}]}]),
            json!([{"parts":[{"fileData":{"mimeType":"","fileUri":"https://example.com/video"}}]}]),
            json!([{"parts":[{"fileData":{"mimeType":"video/mp4"}}]}]),
            json!([{"parts":[{"functionCall":{"name":42,"args":{}}}]}]),
            json!([{"parts":[{"functionResponse":{"name":"lookup","response":42}}]}]),
            json!([{"parts":[{"functionCall":{"id":42,"name":"lookup","args":{}}}]}]),
            json!([{"parts":[{"text":"hello","inlineData":{"mimeType":"image/png","data":"ZmFrZQ=="}}]}]),
        ],
        json!([{"role":"future-role","parts":[{"futurePart":{"PRIVATE_BODY_MARKER":{"text":42,"functionCall":42}},"thought":null,"thoughtSignature":null}]}]),
    );
}

#[test]
fn native_gemini_file_reference_allows_omitted_mime_type() {
    let contents = json!([{
        "role": "user",
        "parts": [{
            "fileData": {
                "fileUri": "https://www.youtube.com/watch?v=PRIVATE_VIDEO_MARKER"
            }
        }]
    }]);
    let mut cells = 0;

    for channel_type in request_rule_channels() {
        for api in channel_type.definition().apis {
            if !api.implements_operation(RequestOperation::Conversation)
                || api.request_contract.wire_protocol() != UpstreamProtocol::Gemini
            {
                continue;
            }
            let target = ChannelApiIdentity {
                channel_type,
                api_id: api.id,
            };
            for stream in [false, true] {
                let mut payload = text_request(DownstreamProtocol::Gemini);
                payload["contents"] = contents.clone();
                let positive = assess(payload, DownstreamProtocol::Gemini, target, stream)
                    .unwrap_or_else(|failure| panic!("{target:?}/{stream}: {failure:?}"));
                assert_eq!(positive.value.payload()["contents"], contents);
                positive
                    .value
                    .validate_after_patch(positive.value.payload())
                    .unwrap();
                cells += 1;
            }
        }
    }

    assert_eq!(cells, (5 + 1) * 2); // Five baseline Gemini APIs plus Go's Gemini API.
}
