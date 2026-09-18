use super::r103_channels::{
    APIS, assert_basic_delivery, force_api, native_response, native_stream_events,
    verify_success_cell_with_images,
};
use super::*;
use cyder_domain::channel::ChannelApiId;

const URL: &str = "https://example.invalid/r103-input.png";
const INLINE: &str = "data:image/png;base64,AA==";

fn media_request(protocol: DownstreamProtocol, mut request: Value, supported: bool) -> Value {
    match protocol {
        DownstreamProtocol::Openai => {
            request["messages"] = json!([{"role":"user","content": if supported { json!([
            {"type":"text","text":"describe these two images"},
            {"type":"image_url","image_url":{"url":URL}},
            {"type":"image_url","image_url":{"url":INLINE}}
        ]) } else { json!([{"type":"input_audio","input_audio":{"data":"AA==","format":"wav"}}]) }}])
        }
        DownstreamProtocol::Responses => {
            request["input"] = json!([{"type":"message","role":"user","content": if supported { json!([
            {"type":"input_text","text":"describe these two images"},
            {"type":"input_image","image_url":URL},
            {"type":"input_image","image_url":INLINE}
        ]) } else { json!([{"type":"input_file","file_data":"data:application/pdf;base64,AA==","filename":"r103.pdf"}]) }}])
        }
        DownstreamProtocol::Anthropic => {
            request["messages"] = json!([{"role":"user","content": if supported { json!([
            {"type":"text","text":"describe these two images"},
            {"type":"image","source":{"type":"url","url":URL}},
            {"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}}
        ]) } else { json!([{"type":"document","source":{"type":"base64","media_type":"application/pdf","data":"AA=="}}]) }}])
        }
        DownstreamProtocol::Gemini => {
            request["contents"] = json!([{"role":"user","parts": if supported { json!([
            {"text":"describe these two images"},
            {"fileData":{"mimeType":"image/png","fileUri":URL}},
            {"inlineData":{"mimeType":"image/png","data":"AA=="}}
        ]) } else { json!([{"inlineData":{"mimeType":"audio/wav","data":"AA=="}}]) }}])
        }
    }
    request
}

fn assert_native_images(api: ChannelApiId, sent: &Value, case: &str) {
    let images: Vec<Value> = match api {
        ChannelApiId::ChatCompletions => sent["messages"][0]["content"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|part| part["type"] == "image_url")
            .map(|part| part["image_url"]["url"].clone())
            .collect(),
        ChannelApiId::Responses => sent["input"][0]["content"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|part| part["type"] == "input_image")
            .map(|part| part["image_url"].clone())
            .collect(),
        ChannelApiId::Messages => sent["messages"][0]["content"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|part| part["type"] == "image")
            .map(|part| {
                let source = &part["source"];
                if source["type"] == "url" {
                    source["url"].clone()
                } else {
                    assert_eq!(source["media_type"], "image/png", "{case}");
                    assert_eq!(source["data"], "AA==", "{case}");
                    json!(INLINE)
                }
            })
            .collect(),
        _ => unreachable!(),
    };
    assert_eq!(
        images,
        vec![json!(URL), json!(INLINE)],
        "{case}: both references survive without fetching images"
    );
}

#[test]
fn r103_thirty_two_image_cells_preserve_url_inline_images_and_exact_financial_artifacts() {
    let mut cells = 0;
    for is_stream in [false, true] {
        for (channel, api, path) in APIS {
            for (downstream, mut fixture) in openai_target_fixtures() {
                fixture.channel_type = channel;
                fixture.request.downstream =
                    media_request(fixture.protocol, fixture.request.downstream, true);
                fixture.stream.downstream_request =
                    media_request(fixture.protocol, fixture.stream.downstream_request, true);
                fixture.non_stream.upstream_response = native_response(channel, api);
                fixture.stream.upstream_events = native_stream_events(api);
                let case = format!(
                    "r103-image-{}-{}-{downstream}-{is_stream}",
                    channel.as_str(),
                    api.as_str()
                );
                let runtime_name = case.clone();
                run_case(&runtime_name, move |context| async move {
                    let sent = verify_success_cell_with_images(
                        context,
                        channel,
                        api,
                        path,
                        fixture,
                        is_stream,
                        case.clone(),
                        assert_basic_delivery,
                        2,
                    )
                    .await;
                    assert_native_images(api, &sent, &case);
                });
                cells += 1;
            }
        }
    }
    assert_eq!(cells, 32);
}

#[test]
fn r103_sixteen_unsupported_audio_document_cells_refuse_before_dispatch_and_cost_evidence() {
    let mut cells = 0;
    for (channel, api, _) in APIS {
        for (downstream, mut fixture) in openai_target_fixtures() {
            fixture.channel_type = channel;
            fixture.request.downstream =
                media_request(fixture.protocol, fixture.request.downstream, false);
            let case = format!(
                "r103-unsupported-media-{}-{}-{downstream}",
                channel.as_str(),
                api.as_str()
            );
            let runtime_name = case.clone();
            run_case(&runtime_name, move |context| async move {
                let upstream =
                    TestUpstream::spawn_json(StatusCode::OK, native_response(channel, api)).await;
                let router = RouterFixture::new(context, &fixture, &upstream.base_url).await;
                force_api(&router, channel, api).await;
                configure_metered_ready_router_with_request_price(
                    &router,
                    "USD",
                    "USD",
                    "CNY",
                    Some(0),
                )
                .await;
                let response = router
                    .send(&fixture, false, &fixture.request.downstream)
                    .await;
                assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{case}");
                axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap();
                assert!(upstream.requests().await.is_empty(), "{case}");
                let record = router.wait_for_record(RequestRecordStatus::Error).await;
                assert_eq!(record.upstream_outcome, UpstreamOutcome::NotDispatched);
                assert_pre_dispatch_has_no_cost_evidence(&router.app_state, &record, &case).await;
                router.wait_for_api_key_lease_release().await;
                upstream.shutdown().await;
            });
            cells += 1;
        }
    }
    assert_eq!(cells, 16);
}
