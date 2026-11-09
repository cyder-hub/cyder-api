//! Each cell uses production selection/transform/transport, an actual upstream
//! socket, four real Artifact byte comparisons and the committed native rule-hit summary.
use super::*;
use cyder_domain::channel::CompatibleApiRootConfig;

const ORIGINAL: &str = "matrix-synthetic-original";
const MARKER: &str = "MATRIX_TARGET";

#[derive(Clone, Copy, Debug)]
enum Family {
    Openai,
    Responses,
    Anthropic,
    Gemini,
}
impl Family {
    const ALL: [Self; 4] = [Self::Openai, Self::Responses, Self::Anthropic, Self::Gemini];
    fn label(self) -> &'static str {
        match self {
            Self::Openai => "openai",
            Self::Responses => "responses",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
        }
    }
    fn response(self, text: &str) -> Value {
        match self {
            Self::Openai => {
                json!({"id":"matrix-chat","object":"chat.completion","created":1,"model":"upstream-synthetic",
                "choices":[{"index":0,"message":{"role":"assistant","content":text},"finish_reason":"stop"}],
                "usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5,"prompt_tokens_details":{"cached_tokens":0}}})
            }
            Self::Responses => {
                json!({"id":"matrix-response","object":"response","status":"completed","created_at":1,"model":"upstream-synthetic",
                "output":[{"id":"matrix-message","type":"message","role":"assistant","status":"completed","content":[{"type":"output_text","text":text,"annotations":[]}]}],
                "usage":{"input_tokens":3,"output_tokens":2,"total_tokens":5,"input_tokens_details":{"cached_tokens":0}}})
            }
            Self::Anthropic => {
                json!({"id":"matrix-message","type":"message","role":"assistant","model":"upstream-synthetic",
                "content":[{"type":"text","text":text}],"stop_reason":"end_turn","stop_sequence":null,
                "usage":{"input_tokens":3,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}})
            }
            Self::Gemini => {
                json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":text}]},"finishReason":"STOP"}],
                "modelVersion":"upstream-synthetic","usageMetadata":{"promptTokenCount":3,"candidatesTokenCount":2,"totalTokenCount":5,"cachedContentTokenCount":0,
                "promptTokensDetails":[{"modality":"TEXT","tokenCount":3}],"candidatesTokensDetails":[{"modality":"TEXT","tokenCount":2}]}})
            }
        }
    }
    fn stream(self) -> Vec<Bytes> {
        self.stream_value(MARKER)
    }
    fn stream_value(self, text: &str) -> Vec<Bytes> {
        let (first, last) = text.split_at(7);
        match self {
            Self::Openai => vec![
                stream_text(first, false),
                stream_text(last, false),
                sse(
                    json!({"id":"matrix-chat","object":"chat.completion.chunk","model":"upstream-synthetic","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],
                    "usage":{"prompt_tokens":3,"completion_tokens":2,"total_tokens":5,"prompt_tokens_details":{"cached_tokens":0}}}),
                ),
                Bytes::from_static(b"data: [DONE]\n\n"),
            ],
            Self::Responses => {
                let item = self.response(text)["output"][0].clone();
                let part = item["content"][0].clone();
                let mut events = vec![
                    json!({"type":"response.created","response":{"id":"matrix-response","object":"response","status":"in_progress","created_at":1,"model":"upstream-synthetic","output":[]}}),
                    json!({"type":"response.output_item.added","output_index":0,"item":{"id":"matrix-message","type":"message","role":"assistant","status":"in_progress","content":[]}}),
                    json!({"type":"response.content_part.added","output_index":0,"item_id":"matrix-message","content_index":0,"part":{"type":"output_text","text":"","annotations":[]}}),
                    json!({"type":"response.output_text.delta","output_index":0,"item_id":"matrix-message","content_index":0,"delta":first}),
                    json!({"type":"response.output_text.delta","output_index":0,"item_id":"matrix-message","content_index":0,"delta":last}),
                    json!({"type":"response.output_text.done","output_index":0,"item_id":"matrix-message","content_index":0,"text":text}),
                    json!({"type":"response.content_part.done","output_index":0,"item_id":"matrix-message","content_index":0,"part":part}),
                    json!({"type":"response.output_item.done","output_index":0,"item":item}),
                    json!({"type":"response.completed","response":self.response(text)}),
                ];
                events
                    .iter_mut()
                    .enumerate()
                    .map(|(sequence, event)| {
                        event["sequence_number"] = json!(sequence);
                        sse(event.clone())
                    })
                    .collect()
            }
            Self::Anthropic => vec![
                sse(
                    json!({"type":"message_start","message":{"id":"matrix-message","type":"message","role":"assistant","model":"upstream-synthetic","content":[],"stop_reason":null,
                    "usage":{"input_tokens":3,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}}),
                ),
                sse(
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
                ),
                sse(
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":first}}),
                ),
                sse(
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":last}}),
                ),
                sse(json!({"type":"content_block_stop","index":0})),
                sse(
                    json!({"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"input_tokens":3,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}),
                ),
                sse(json!({"type":"message_stop"})),
            ],
            Self::Gemini => vec![
                sse(
                    json!({"candidates":[{"index":0,"content":{"role":"model","parts":[{"text":first}]}}],"modelVersion":"upstream-synthetic"}),
                ),
                sse({
                    let mut value = self.response(last);
                    value["responseId"] = json!("matrix-gemini");
                    value
                }),
            ],
        }
    }
    fn downstream(self, model: &str, streaming: bool) -> (String, Value) {
        let (mut path, mut body) = match self {
            Self::Openai => ("/ai/chat/completions".into(), conversation(model, ORIGINAL)),
            Self::Responses => (
                "/ai/responses".into(),
                json!({"model":model,"input":ORIGINAL}),
            ),
            Self::Anthropic => (
                "/ai/anthropic/messages".into(),
                json!({"model":model,"messages":[{"role":"user","content":ORIGINAL}],"max_tokens":128}),
            ),
            Self::Gemini => (
                format!("/ai/gemini/models/{model}:generateContent"),
                json!({"contents":[{"role":"user","parts":[{"text":ORIGINAL}]}],"generationConfig":{"maxOutputTokens":128}}),
            ),
        };
        if streaming {
            if matches!(self, Self::Gemini) {
                path = path.replace(":generateContent", ":streamGenerateContent?alt=sse");
            } else {
                body["stream"] = json!(true);
            }
        }
        (path, body)
    }
    fn text(self, body: &Value) -> &str {
        match self {
            Self::Openai => body["choices"][0]["message"]["content"].as_str().unwrap(),
            Self::Responses => body["output"][0]["content"][0]["text"].as_str().unwrap(),
            Self::Anthropic => body["content"][0]["text"].as_str().unwrap(),
            Self::Gemini => body["candidates"][0]["content"]["parts"][0]["text"]
                .as_str()
                .unwrap(),
        }
    }
    fn stream_text(self, body: &[u8]) -> String {
        let mut text = String::new();
        for value in sse_values(body) {
            match self {
                Self::Openai => text.push_str(
                    value["choices"][0]["delta"]["content"]
                        .as_str()
                        .unwrap_or(""),
                ),
                Self::Responses if value["type"] == "response.output_text.delta" => {
                    text.push_str(value["delta"].as_str().unwrap())
                }
                Self::Anthropic => {
                    if value["type"] == "content_block_start" {
                        text.push_str(value["content_block"]["text"].as_str().unwrap_or(""));
                    }
                    if value["type"] == "content_block_delta"
                        && value["delta"]["type"] == "text_delta"
                    {
                        text.push_str(value["delta"]["text"].as_str().unwrap());
                    }
                }
                Self::Gemini => {
                    if let Some(parts) = value["candidates"][0]["content"]["parts"].as_array() {
                        for part in parts {
                            text.push_str(part["text"].as_str().unwrap_or(""));
                        }
                    }
                }
                _ => {}
            }
        }
        text
    }
    fn assert_upstream(self, path: &str, body: &Value, streaming: bool) {
        match self {
            Self::Openai => {
                assert!(path.ends_with("/chat/completions"), "{path}");
                assert_eq!(body["messages"][0]["content"], MARKER);
            }
            Self::Responses => {
                assert!(path.ends_with("/responses"), "{path}");
                let text = if body["input"].is_string() {
                    &body["input"]
                } else {
                    &body["input"][0]["content"][0]["text"]
                };
                assert_eq!(text, MARKER, "{body}");
            }
            Self::Anthropic => {
                assert!(path.ends_with("/messages"), "{path}");
                let content = &body["messages"][0]["content"];
                let text = if content.is_string() {
                    content
                } else {
                    &content[0]["text"]
                };
                assert_eq!(text, MARKER, "{body}");
            }
            Self::Gemini => {
                assert!(
                    path.ends_with(if streaming {
                        ":streamGenerateContent"
                    } else {
                        ":generateContent"
                    }),
                    "{path}"
                );
                assert_eq!(body["contents"][0]["parts"][0]["text"], MARKER);
            }
        }
    }
}

pub(super) async fn verify(
    router: &Router,
    state: &AppState,
    database: &DatabaseRuntime,
    db: &str,
    root: &Path,
    capture: &Upstream,
    base: &str,
    admin_access: &str,
    access: &str,
    revision: &mut i64,
    user_id: i64,
) {
    save_policy(
        router,
        access,
        revision,
        policy(vec![exact(ORIGINAL, MARKER, RuleAction::Replace)]),
    )
    .await;
    let mut cells = 0;
    for upstream in Family::ALL {
        let (channel, config) = match upstream {
            Family::Openai => (
                ChannelType::Openai,
                ChannelConfig::Openai(KnownApiRootConfig {
                    base_url_override: Some(base.into()),
                    use_proxy: false,
                    generation_api_policy: GenerationApiPolicy::try_new(
                        ChannelType::Openai,
                        ChannelApiId::ChatCompletions,
                        [ChannelApiId::Responses],
                    )
                    .unwrap(),
                }),
            ),
            Family::Responses => (
                ChannelType::ResponsesCompatible,
                ChannelConfig::ResponsesCompatible(CompatibleApiRootConfig {
                    base_url: base.into(),
                    use_proxy: false,
                    generation_api_policy: GenerationApiPolicy::initial(
                        ChannelType::ResponsesCompatible,
                    ),
                }),
            ),
            Family::Anthropic => (
                ChannelType::Anthropic,
                ChannelConfig::Anthropic(KnownApiRootConfig {
                    base_url_override: Some(base.into()),
                    ..KnownApiRootConfig::for_channel(ChannelType::Anthropic)
                }),
            ),
            Family::Gemini => (
                ChannelType::Gemini,
                ChannelConfig::Gemini(KnownApiRootConfig {
                    base_url_override: Some(base.into()),
                    use_proxy: false,
                    generation_api_policy: GenerationApiPolicy::try_new(
                        ChannelType::Gemini,
                        ChannelApiId::GenerateContent,
                        [ChannelApiId::OpenaiChat],
                    )
                    .unwrap(),
                }),
            ),
        };
        let key = format!("matrix-{}", upstream.label());
        let provider = manager(
            router,
            Method::POST,
            "/api/admin/provider",
            admin_access,
            json!({"name":key,"provider_key":key,"is_enabled":true,
            "credential_selection_mode":"QUEUE","channel_type":channel,"channel_config":config}),
        )
        .await;
        let provider_id = provider["id"].as_i64().unwrap();
        manager(
            router,
            Method::POST,
            &format!("/api/admin/provider/{provider_id}/credentials"),
            admin_access,
            json!({"api_key":"synthetic-matrix-provider-credential","description":"synthetic"}),
        )
        .await;
        manager(router,Method::POST,"/api/admin/model",admin_access,json!({"provider_id":provider_id,"public_name":"matrix-chat","upstream_model_name":"upstream-synthetic",
            "capabilities":["CONVERSATION"],"is_enabled":true,"direct_access_enabled":true,"billing_profiles":[{"scene":"CONVERSATION","accounting_mode":"COST_ONLY","rate_card_id":null}]})).await;
        let model = format!("{key}/matrix-chat");
        for downstream in Family::ALL {
            for streaming in [false, true] {
                let label = format!(
                    "matrix-{}-{}-{}",
                    upstream.label(),
                    downstream.label(),
                    if streaming { "stream" } else { "json" }
                );
                let (path, body) = downstream.downstream(&model, streaming);
                let downstream_request = body.to_string();
                let before = capture.requests.lock().unwrap().len();
                *capture.reply.lock().unwrap() = if streaming {
                    Reply::Sse(upstream.stream())
                } else {
                    Reply::Json(upstream.response(MARKER))
                };
                let (status, value, bytes) = send(
                    router,
                    request(Method::POST, &path, Some(KEY_ONE), Some(body), Some(&label)),
                )
                .await;
                assert_eq!(status, StatusCode::OK, "{label}: {value}");
                assert_eq!(
                    if streaming {
                        downstream.stream_text(&bytes)
                    } else {
                        downstream.text(&value).into()
                    },
                    ORIGINAL,
                    "{label}: {}",
                    String::from_utf8_lossy(&bytes)
                );
                let (record, rows) = wait_artifacts(state, db, &label).await;
                assert_eq!(
                    record.status,
                    "SUCCESS",
                    "{label}: {}",
                    String::from_utf8_lossy(&bytes)
                );
                let actual = capture.requests.lock().unwrap();
                assert_eq!(actual.len(), before + 1, "{label}: repeated dispatch");
                let (upstream_path, upstream_body) = actual.last().unwrap();
                upstream.assert_upstream(
                    upstream_path,
                    &serde_json::from_slice::<Value>(upstream_body).unwrap(),
                    streaming,
                );
                assert_eq!(
                    artifact_bytes(root, &rows, "DOWNSTREAM_REQUEST"),
                    downstream_request.as_bytes(),
                    "{label}"
                );
                assert_eq!(
                    artifact_bytes(root, &rows, "UPSTREAM_REQUEST"),
                    upstream_body.as_ref(),
                    "{label}"
                );
                drop(actual);
                assert_eq!(
                    artifact_bytes(root, &rows, "UPSTREAM_RESPONSE"),
                    capture.responses.lock().unwrap().last().unwrap().as_ref(),
                    "{label}"
                );
                assert_eq!(
                    artifact_bytes(root, &rows, "DOWNSTREAM_RESPONSE"),
                    bytes.as_ref(),
                    "{label}"
                );
                let mut connection = diesel::SqliteConnection::establish(db).unwrap();
                for (direction, quantity) in [("INPUT", 3), ("OUTPUT", 2)] {
                    let count=diesel::sql_query(format!("SELECT COUNT(*) AS value FROM request_record_data d,json_each(d.billing_json,'$.usage') u WHERE d.request_record_id={} AND json_extract(u.value,'$.measure')='TOKEN' AND json_extract(u.value,'$.direction')='{direction}' AND CAST(json_extract(u.value,'$.quantity') AS TEXT)='{quantity}' AND json_extract(u.value,'$.source') IN ('PROVIDER_REPORTED','GATEWAY_OBSERVED')",record.record_id))
                        .get_result::<CountRow>(&mut connection).unwrap().value;
                    assert!(count > 0, "{label}: raw upstream {direction} usage lost");
                }
                let summary=cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(database,record.request_id).await.unwrap().unwrap();
                let input = summary.input();
                assert_eq!(input.user_id, user_id, "{label}");
                assert_eq!(input.provider_id, Some(provider_id), "{label}");
                assert_eq!(input.policy_revision, Some(*revision), "{label}");
                assert_eq!(
                    (
                        input.candidates,
                        input.replacements,
                        input.mappings,
                        input.restorations
                    ),
                    (1, 1, 1, 1),
                    "{label}"
                );
                cells += 1;
            }
        }
        Box::pin(native_tools(
            router, state, database, db, root, capture, upstream, &model,
        ))
        .await;
        Box::pin(declared_json(
            router, state, database, db, root, capture, upstream, &model,
        ))
        .await;
        if matches!(upstream, Family::Openai | Family::Gemini) {
            Box::pin(final_text_tail(
                router, state, database, db, root, capture, upstream, &model,
            ))
            .await;
        }
        if matches!(upstream, Family::Gemini) {
            Box::pin(late_signed_tool(
                router, state, database, db, root, capture, &model,
            ))
            .await;
        }
    }
    assert_eq!(cells, 32);
}

async fn final_text_tail(
    router: &Router,
    state: &AppState,
    database: &DatabaseRuntime,
    db: &str,
    root: &Path,
    capture: &Upstream,
    family: Family,
    model: &str,
) {
    let label = format!("final-text-tail-{}", family.label());
    let (path, body) = family.downstream(model, true);
    let downstream_request = body.to_string();
    let text = "hello MATRIX_";
    let mut terminal = family.response(text);
    let finish_path = match family {
        Family::Openai => {
            terminal["object"] = json!("chat.completion.chunk");
            terminal["choices"][0]
                .as_object_mut()
                .unwrap()
                .remove("message");
            terminal["choices"][0]["delta"] = json!({"content":text});
            "/choices/0/finish_reason"
        }
        Family::Gemini => "/candidates/0/finishReason",
        _ => unreachable!(),
    };
    let mut frames = vec![sse(terminal)];
    if matches!(family, Family::Openai) {
        frames.push(Bytes::from_static(b"data: [DONE]\n\n"));
    }
    let before = capture.requests.lock().unwrap().len();
    *capture.reply.lock().unwrap() = Reply::Sse(frames);
    let (status, value, bytes) = send(
        router,
        request(Method::POST, &path, Some(KEY_ONE), Some(body), Some(&label)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{label}: {value}");
    assert_eq!(
        family.stream_text(&bytes),
        text,
        "{label}: final text was reordered"
    );
    let values = sse_values(&bytes);
    assert!(
        values
            .last()
            .unwrap()
            .pointer(finish_path)
            .is_some_and(|v| !v.is_null())
    );
    assert!(
        values[..values.len() - 1]
            .iter()
            .all(|v| v.pointer(finish_path).is_none_or(Value::is_null))
    );
    let (record, rows) = wait_artifacts(state, db, &label).await;
    assert_eq!(record.status, "SUCCESS", "{label}");
    let requests = capture.requests.lock().unwrap();
    assert_eq!(requests.len(), before + 1, "{label}: repeated dispatch");
    assert_eq!(
        artifact_bytes(root, &rows, "DOWNSTREAM_REQUEST"),
        downstream_request.as_bytes()
    );
    assert_eq!(
        artifact_bytes(root, &rows, "UPSTREAM_REQUEST"),
        requests.last().unwrap().1.as_ref()
    );
    drop(requests);
    assert_eq!(
        artifact_bytes(root, &rows, "UPSTREAM_RESPONSE"),
        capture.responses.lock().unwrap().last().unwrap().as_ref()
    );
    assert_eq!(
        artifact_bytes(root, &rows, "DOWNSTREAM_RESPONSE"),
        bytes.as_ref()
    );
    let summary =
        cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
            database,
            record.request_id,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (summary.input().mappings, summary.input().restorations),
        (1, 0)
    );
}

async fn late_signed_tool(
    router: &Router,
    state: &AppState,
    database: &DatabaseRuntime,
    db: &str,
    root: &Path,
    capture: &Upstream,
    model: &str,
) {
    let (path, body) = Family::Gemini.downstream(model, true);
    let original_request = body.to_string();
    let call =
        json!({"functionCall":{"id":"matrix-late-tool","name":"tool","args":{"name":MARKER}}});
    // The native Source contract requires one recognized part data variant.
    // Keep the signature on a same-ID functionCall fragment, rather than
    // fabricating a signature-only object outside the native union.
    let signature = json!({"functionCall":{"id":"matrix-late-tool","name":"tool","args":{}},"thoughtSignature":"synthetic-late-bound-signature"});
    *capture.reply.lock().unwrap() = Reply::Sse(vec![
        sse(
            json!({"candidates":[{"index":0,"content":{"role":"model","parts":[call]}}],"modelVersion":"upstream-synthetic"}),
        ),
        sse(
            json!({"candidates":[{"index":0,"content":{"role":"model","parts":[signature]}}],"modelVersion":"upstream-synthetic"}),
        ),
        sse(Family::Gemini.response("safe")),
    ]);
    let (status, value, bytes) = send(
        router,
        request(
            Method::POST,
            &path,
            Some(KEY_ONE),
            Some(body),
            Some("native-gemini-late-signature"),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    let (record, rows) = wait_artifacts(state, db, "native-gemini-late-signature").await;
    assert_eq!(
        record.status,
        "SUCCESS",
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    let values = sse_values(&bytes);
    let parts = values
        .iter()
        .flat_map(|value| {
            value["candidates"][0]["content"]["parts"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .collect::<Vec<_>>();
    assert!(
        parts.contains(&&call),
        "signed call must keep its original marker bytes"
    );
    assert!(parts.contains(&&signature));
    assert!(
        parts.iter().position(|part| **part == call).unwrap()
            < parts.iter().position(|part| **part == signature).unwrap(),
        "signature-bound call fragments must precede the late signature"
    );
    let summary =
        cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
            database,
            record.request_id,
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(summary.input().mappings, 1);
    assert_eq!(summary.input().restorations, 0);
    assert_eq!(
        artifact_bytes(root, &rows, "DOWNSTREAM_REQUEST"),
        original_request.as_bytes()
    );
    assert_eq!(
        artifact_bytes(root, &rows, "UPSTREAM_REQUEST"),
        capture.requests.lock().unwrap().last().unwrap().1.as_ref()
    );
    assert_eq!(
        artifact_bytes(root, &rows, "UPSTREAM_RESPONSE"),
        capture.responses.lock().unwrap().last().unwrap().as_ref()
    );
    assert_eq!(
        artifact_bytes(root, &rows, "DOWNSTREAM_RESPONSE"),
        bytes.as_ref()
    );
}

async fn declared_json(
    router: &Router,
    state: &AppState,
    database: &DatabaseRuntime,
    db: &str,
    root: &Path,
    capture: &Upstream,
    family: Family,
    model: &str,
) {
    let schema = json!({"type":"object","properties":{"name":{"type":"string"}},"required":["name"],"additionalProperties":true});
    let encoded =
        json!({"name":MARKER,MARKER:"literal key remains", "quoted":"line\nquote\"界"}).to_string();
    for streaming in [false, true] {
        let (path, mut body) = family.downstream(model, streaming);
        match family {
            Family::Openai => body["response_format"] = json!({"type":"json_object"}),
            Family::Responses => body["text"] = json!({"format":{"type":"json_object"}}),
            Family::Anthropic => {
                body["output_config"] = json!({"format":{"type":"json_schema","schema":schema}})
            }
            Family::Gemini => {
                body["generationConfig"]["responseMimeType"] = json!("application/json")
            }
        }
        let original_request = body.to_string();
        *capture.reply.lock().unwrap() = if streaming {
            Reply::Sse(family.stream_value(&encoded))
        } else {
            Reply::Json(family.response(&encoded))
        };
        let label = format!("native-{}-declared-json-{streaming}", family.label());
        let (status, value, bytes) = send(
            router,
            request(Method::POST, &path, Some(KEY_ONE), Some(body), Some(&label)),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{label}: {value}");
        let (record, rows) = wait_artifacts(state, db, &label).await;
        assert_eq!(
            record.status,
            "SUCCESS",
            "{label}: {}",
            String::from_utf8_lossy(&bytes)
        );
        let text = if streaming {
            family.stream_text(&bytes)
        } else {
            family.text(&value).into()
        };
        let decoded: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(decoded["name"], ORIGINAL, "{label}");
        assert_eq!(decoded[MARKER], "literal key remains", "{label}");
        assert_eq!(decoded["quoted"], "line\nquote\"界");
        assert_eq!(
            artifact_bytes(root, &rows, "DOWNSTREAM_REQUEST"),
            original_request.as_bytes()
        );
        assert_eq!(
            artifact_bytes(root, &rows, "UPSTREAM_REQUEST"),
            capture.requests.lock().unwrap().last().unwrap().1.as_ref()
        );
        assert_eq!(
            artifact_bytes(root, &rows, "UPSTREAM_RESPONSE"),
            capture.responses.lock().unwrap().last().unwrap().as_ref()
        );
        assert_eq!(
            artifact_bytes(root, &rows, "DOWNSTREAM_RESPONSE"),
            bytes.as_ref()
        );
        let summary =
            cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
                database,
                record.request_id,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            summary.input().restorations,
            1,
            "{label}: JSON keys and done snapshots are not restorations"
        );
    }
}

/// Native passthrough must protect business args.name, while preserving tool
/// identity and signature-bound content. These exercise actual transport/Writer.
async fn native_tools(
    router: &Router,
    state: &AppState,
    database: &DatabaseRuntime,
    db: &str,
    root: &Path,
    capture: &Upstream,
    family: Family,
    model: &str,
) {
    if matches!(family, Family::Openai) {
        return;
    } // existing fixture covers two interleaved calls across all four downstreams
    for streaming in [false, true] {
        let (path, mut body) = family.downstream(model, streaming);
        let tool_name = ORIGINAL;
        match family {
            Family::Responses => {
                body["input"] = json!([
                {"role":"user","content":ORIGINAL},
                {"type":"function_call","id":"matrix-history","call_id":ORIGINAL,"name":tool_name,"arguments":json!({"name":ORIGINAL}).to_string()},
                {"type":"function_call_output","call_id":ORIGINAL,"output":"safe"}])
            }
            Family::Anthropic => {
                body["messages"] = json!([
                {"role":"assistant","content":[{"type":"thinking","thinking":ORIGINAL,"signature":"synthetic-bound-signature"},
                    {"type":"tool_use","id":ORIGINAL,"name":tool_name,"input":{"name":ORIGINAL}}]},
                {"role":"user","content":[{"type":"tool_result","tool_use_id":ORIGINAL,"content":"safe"},{"type":"text","text":ORIGINAL}]}])
            }
            Family::Gemini => {
                body["contents"] = json!([
                {"role":"model","parts":[{"text":ORIGINAL,"thoughtSignature":"synthetic-bound-signature"},
                    {"functionCall":{"id":ORIGINAL,"name":tool_name,"args":{"name":ORIGINAL}}}]},
                {"role":"user","parts":[{"functionResponse":{"id":ORIGINAL,"name":tool_name,"response":{"output":"safe"}}},{"text":ORIGINAL}]}])
            }
            _ => unreachable!(),
        }
        body["synthetic_extension"] = json!(ORIGINAL);
        let args = json!({"name":MARKER,"quoted":"quote\"line\nslash\\unicode界"});
        let tool = match family {
            Family::Responses => {
                json!({"type":"function_call","id":"matrix-tool-item","call_id":ORIGINAL,"name":tool_name,"arguments":args.to_string(),"status":"completed"})
            }
            Family::Anthropic => {
                json!({"type":"tool_use","id":ORIGINAL,"name":tool_name,"input":args})
            }
            Family::Gemini => json!({"functionCall":{"id":ORIGINAL,"name":tool_name,"args":args}}),
            _ => unreachable!(),
        };
        let mut response = family.response("safe");
        match family {
            Family::Responses => response["output"] = json!([tool]),
            Family::Anthropic => {
                response["content"] = json!([{"type":"thinking","thinking":MARKER,"signature":"synthetic-bound-signature"},tool]);
                response["stop_reason"] = json!("tool_use");
            }
            Family::Gemini => {
                response["candidates"][0]["content"]["parts"] =
                    json!([{"text":MARKER,"thoughtSignature":"synthetic-bound-signature"},tool])
            }
            _ => unreachable!(),
        }
        let chunks = match family {
            Family::Responses => vec![
                sse(
                    json!({"type":"response.created","sequence_number":0,"response":{"id":"matrix-response","object":"response","created_at":1,"model":"upstream-synthetic","status":"in_progress","output":[]}}),
                ),
                sse(
                    json!({"type":"response.output_item.added","sequence_number":1,"output_index":0,"item":{"type":"function_call","id":"matrix-tool-item","call_id":ORIGINAL,"name":tool_name,"arguments":"","status":"in_progress"}}),
                ),
                sse(
                    json!({"type":"response.function_call_arguments.delta","sequence_number":2,"output_index":0,"item_id":"matrix-tool-item","delta":args.to_string()}),
                ),
                sse(
                    json!({"type":"response.function_call_arguments.done","sequence_number":3,"output_index":0,"item_id":"matrix-tool-item","arguments":args.to_string()}),
                ),
                sse(
                    json!({"type":"response.output_item.done","sequence_number":4,"output_index":0,"item":tool}),
                ),
                sse(json!({"type":"response.completed","sequence_number":5,"response":response})),
            ],
            Family::Anthropic => vec![
                family.stream()[0].clone(),
                sse(
                    json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
                ),
                sse(
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":MARKER}}),
                ),
                sse(
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"synthetic-bound-signature"}}),
                ),
                sse(json!({"type":"content_block_stop","index":0})),
                sse(
                    json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":ORIGINAL,"name":tool_name,"input":{}}}),
                ),
                sse(
                    json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":args.to_string()}}),
                ),
                sse(json!({"type":"content_block_stop","index":1})),
                sse(
                    json!({"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"input_tokens":3,"output_tokens":2,"cache_read_input_tokens":0,"cache_creation_input_tokens":0}}),
                ),
                sse(json!({"type":"message_stop"})),
            ],
            Family::Gemini => vec![sse(response.clone())],
            _ => unreachable!(),
        };
        *capture.reply.lock().unwrap() = if streaming {
            Reply::Sse(chunks)
        } else {
            Reply::Json(response)
        };
        let label = format!("native-{}-tool-signed-{streaming}", family.label());
        let original_body = body.to_string();
        let before = capture.requests.lock().unwrap().len();
        let (status, value, bytes) = send(
            router,
            request(Method::POST, &path, Some(KEY_ONE), Some(body), Some(&label)),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{label}: {value}");
        let (record, rows) = wait_artifacts(state, db, &label).await;
        assert_eq!(
            record.status,
            "SUCCESS",
            "{label}: {}",
            String::from_utf8_lossy(&bytes)
        );
        let actual = capture.requests.lock().unwrap();
        assert_eq!(actual.len(), before + 1);
        let sent: Value = serde_json::from_slice(&actual.last().unwrap().1).unwrap();
        assert_eq!(sent["synthetic_extension"], ORIGINAL, "{label}");
        match family {
            Family::Responses => {
                assert_eq!(sent["input"][1]["name"], tool_name);
                assert_eq!(sent["input"][1]["call_id"], ORIGINAL);
                assert_eq!(
                    serde_json::from_str::<Value>(sent["input"][1]["arguments"].as_str().unwrap())
                        .unwrap()["name"],
                    MARKER
                );
            }
            Family::Anthropic => {
                assert_eq!(sent["messages"][0]["content"][0]["thinking"], ORIGINAL);
                assert_eq!(sent["messages"][0]["content"][1]["name"], tool_name);
                assert_eq!(sent["messages"][0]["content"][1]["input"]["name"], MARKER);
            }
            Family::Gemini => {
                assert_eq!(sent["contents"][0]["parts"][0]["text"], ORIGINAL);
                assert_eq!(
                    sent["contents"][0]["parts"][1]["functionCall"]["name"],
                    tool_name
                );
                assert_eq!(
                    sent["contents"][0]["parts"][1]["functionCall"]["args"]["name"],
                    MARKER
                );
            }
            _ => unreachable!(),
        }
        assert_eq!(
            artifact_bytes(root, &rows, "DOWNSTREAM_REQUEST"),
            original_body.as_bytes()
        );
        assert_eq!(
            artifact_bytes(root, &rows, "UPSTREAM_REQUEST"),
            actual.last().unwrap().1.as_ref()
        );
        drop(actual);
        assert_eq!(
            artifact_bytes(root, &rows, "UPSTREAM_RESPONSE"),
            capture.responses.lock().unwrap().last().unwrap().as_ref()
        );
        assert_eq!(
            artifact_bytes(root, &rows, "DOWNSTREAM_RESPONSE"),
            bytes.as_ref()
        );
        let summary =
            cyder_database::sensitive_content::SensitiveSummaryRepository::load_by_request_id(
                database,
                record.request_id,
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            summary.input().restorations,
            1,
            "{label}: done snapshots/signatures must not count twice"
        );
        let values = if streaming {
            sse_values(&bytes)
        } else {
            vec![value]
        };
        let mut arguments = String::new();
        for value in values {
            match family {
                Family::Responses
                    if streaming && value["type"] == "response.function_call_arguments.delta" =>
                {
                    arguments.push_str(value["delta"].as_str().unwrap())
                }
                Family::Responses if !streaming => {
                    arguments = value["output"][0]["arguments"].as_str().unwrap().into()
                }
                Family::Anthropic if streaming && value["delta"]["type"] == "input_json_delta" => {
                    arguments.push_str(value["delta"]["partial_json"].as_str().unwrap())
                }
                Family::Anthropic if !streaming => {
                    assert_eq!(value["content"][0]["thinking"], MARKER);
                    arguments = value["content"][1]["input"].to_string();
                }
                Family::Gemini => {
                    if let Some(parts) = value["candidates"][0]["content"]["parts"].as_array() {
                        for part in parts {
                            if part["functionCall"].is_object() {
                                assert_eq!(part["functionCall"]["name"], tool_name);
                                arguments = part["functionCall"]["args"].to_string();
                            }
                            if part["thoughtSignature"].is_string() {
                                assert_eq!(part["text"], MARKER);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let restored: Value = serde_json::from_str(&arguments).unwrap();
        assert_eq!(restored["name"], ORIGINAL, "{label}");
        assert_eq!(restored["quoted"], args["quoted"], "{label}");
    }
}
