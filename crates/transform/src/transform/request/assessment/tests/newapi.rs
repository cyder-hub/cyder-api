use super::*;

fn newapi(api_id: ChannelApiId) -> ChannelApiIdentity {
    ChannelApiIdentity {
        channel_type: ChannelType::NewApi,
        api_id,
    }
}

const APIS: [ChannelApiId; 4] = [
    ChannelApiId::ChatCompletions,
    ChannelApiId::Responses,
    ChannelApiId::Messages,
    ChannelApiId::GenerateContent,
];
const SOURCES: [DownstreamProtocol; 4] = [
    DownstreamProtocol::Openai,
    DownstreamProtocol::Responses,
    DownstreamProtocol::Anthropic,
    DownstreamProtocol::Gemini,
];

#[test]
fn r105_r109_newapi_four_by_four_plain_text_matrix_is_request_aware() {
    let mut cells = 0;
    for source in SOURCES {
        for api in APIS {
            for stream in [false, true] {
                let mut payload = text_request(source);
                if source != DownstreamProtocol::Gemini {
                    payload["stream"] = json!(stream);
                }
                let result = assess(payload, source, newapi(api), stream);
                assert!(result.is_ok(), "{source:?}/{api:?}/{stream}: {result:?}");
                let proof = result.unwrap().value;
                proof.validate_after_patch(proof.payload()).unwrap();
                cells += 1;
            }
        }
    }
    assert_eq!(cells, 32);
}

#[test]
fn r105_r109_newapi_rejects_hosted_and_async_controls_before_and_after_patch() {
    for (source, api) in [
        (DownstreamProtocol::Openai, ChannelApiId::ChatCompletions),
        (DownstreamProtocol::Responses, ChannelApiId::Responses),
        (DownstreamProtocol::Anthropic, ChannelApiId::Messages),
        (DownstreamProtocol::Gemini, ChannelApiId::GenerateContent),
    ] {
        let target = newapi(api);
        let baseline = text_request(source);
        let proof = assess(baseline.clone(), source, target, false)
            .unwrap()
            .value;
        for (name, value) in [
            ("async", json!(true)),
            ("background", json!(true)),
            ("previous_response_id", json!("remote")),
            ("conversation", json!("remote")),
            ("store", json!(true)),
            ("web_search_options", json!({})),
        ] {
            let mut payload = baseline.clone();
            payload[name] = value.clone();
            assert!(
                assess(payload, source, target, false).is_err(),
                "source {source:?}/{name}"
            );
            let mut patched = proof.payload().clone();
            patched[name] = value;
            assert!(
                proof.validate_after_patch(&patched).is_err(),
                "Patch {source:?}/{name}"
            );
        }
        let mut hosted = baseline.clone();
        hosted["tools"] = match source {
            DownstreamProtocol::Gemini => json!([{"googleSearch":{}}]),
            DownstreamProtocol::Anthropic => {
                json!([{"type":"web_search_20250305","name":"web_search"}])
            }
            _ => json!([{"type":"web_search_preview"}]),
        };
        assert!(assess(hosted.clone(), source, target, false).is_err());
        let mut patched = proof.payload().clone();
        patched["tools"] = hosted["tools"].clone();
        assert!(proof.validate_after_patch(&patched).is_err());
    }
}

#[test]
fn r105_r109_newapi_native_unknown_and_business_json_stay_opaque_cross_wire_unknown_refuses() {
    let mut payload = text_request(DownstreamProtocol::Openai);
    payload["future_native_control"] = json!({"transparent":true});
    payload["tools"] = json!([{"type":"function","function":{"name":"inspect","parameters":{"type":"object","properties":{"background":{"type":"boolean"},"file_id":{"type":"string"}}},"strict":true}}]);
    payload["response_format"] = json!({"type":"json_schema","json_schema":{"name":"answer","strict":true,"schema":{"type":"object","properties":{"value":{"type":"string"}}}}});
    let proof = assess(
        payload.clone(),
        DownstreamProtocol::Openai,
        newapi(ChannelApiId::ChatCompletions),
        false,
    )
    .unwrap()
    .value;
    assert_eq!(
        proof.payload()["future_native_control"],
        payload["future_native_control"]
    );
    assert_eq!(
        proof.payload()["tools"][0]["function"]["parameters"]["properties"]["file_id"]["type"],
        "string"
    );
    assert_eq!(
        proof.payload()["response_format"]["json_schema"]["strict"],
        true
    );
    assert!(
        assess(
            payload,
            DownstreamProtocol::Openai,
            newapi(ChannelApiId::Responses),
            false
        )
        .is_err()
    );
}
