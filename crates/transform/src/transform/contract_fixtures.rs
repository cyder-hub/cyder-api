//! R10.4 / R10.7 contract fixture inventory.
//!
//! Every payload under `testdata/r104_r107/` is synthetic and derived from the
//! first-party contracts listed in that directory's README. These checks keep
//! the fixture baseline honest: they assert the inventory exists, that the
//! recorded facts are actually present in the bytes, and that the mode map and
//! action tables still describe the whole declared scope. They do not prove any
//! runtime support; the channel tasks own that evidence.

use std::collections::BTreeSet;

use base64::Engine as _;
use serde_json::Value;

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/transform/testdata/r104_r107/",
            $name
        ))
    };
}

const README: &str = fixture!("README.md");
const PARAMETER_ACTIONS: &str = fixture!("parameter-actions.md");
const CONVERSATION_MODES: &str = fixture!("conversation-modes.md");

const JSON_FIXTURES: &[(&str, &str)] = &[
    (
        "openrouter-chat-response.json",
        fixture!("openrouter-chat-response.json"),
    ),
    (
        "openrouter-responses-response.json",
        fixture!("openrouter-responses-response.json"),
    ),
    (
        "openrouter-messages-response.json",
        fixture!("openrouter-messages-response.json"),
    ),
    (
        "openrouter-images-response.json",
        fixture!("openrouter-images-response.json"),
    ),
    (
        "openrouter-images-svg-response.json",
        fixture!("openrouter-images-svg-response.json"),
    ),
    (
        "openrouter-images-missing-media-type.json",
        fixture!("openrouter-images-missing-media-type.json"),
    ),
    (
        "openrouter-images-buffered-json.json",
        fixture!("openrouter-images-buffered-json.json"),
    ),
    (
        "openrouter-images-request.json",
        fixture!("openrouter-images-request.json"),
    ),
    (
        "openrouter-images-invalid-requests.json",
        fixture!("openrouter-images-invalid-requests.json"),
    ),
    (
        "openrouter-embeddings-response.json",
        fixture!("openrouter-embeddings-response.json"),
    ),
    (
        "openrouter-embeddings-base64-response.json",
        fixture!("openrouter-embeddings-base64-response.json"),
    ),
    (
        "openrouter-rerank-response.json",
        fixture!("openrouter-rerank-response.json"),
    ),
    (
        "openrouter-usage-containment.json",
        fixture!("openrouter-usage-containment.json"),
    ),
    (
        "openrouter-usage-conflicts.json",
        fixture!("openrouter-usage-conflicts.json"),
    ),
    (
        "opencode-zen-chat-response.json",
        fixture!("opencode-zen-chat-response.json"),
    ),
    (
        "opencode-zen-gemini-response.json",
        fixture!("opencode-zen-gemini-response.json"),
    ),
    (
        "provider-routing-requests.json",
        fixture!("provider-routing-requests.json"),
    ),
    (
        "known-field-errors.json",
        fixture!("known-field-errors.json"),
    ),
];

const SSE_FIXTURES: &[(&str, &str)] = &[
    (
        "openrouter-chat-stream.sse",
        fixture!("openrouter-chat-stream.sse"),
    ),
    (
        "openrouter-responses-stream.sse",
        fixture!("openrouter-responses-stream.sse"),
    ),
    (
        "openrouter-messages-stream.sse",
        fixture!("openrouter-messages-stream.sse"),
    ),
    (
        "openrouter-images-stream.sse",
        fixture!("openrouter-images-stream.sse"),
    ),
    (
        "openrouter-images-stream-error.sse",
        fixture!("openrouter-images-stream-error.sse"),
    ),
    (
        "opencode-zen-chat-stream.sse",
        fixture!("opencode-zen-chat-stream.sse"),
    ),
    (
        "opencode-zen-responses-stream.sse",
        fixture!("opencode-zen-responses-stream.sse"),
    ),
    (
        "opencode-zen-messages-stream.sse",
        fixture!("opencode-zen-messages-stream.sse"),
    ),
    (
        "opencode-zen-gemini-stream.sse",
        fixture!("opencode-zen-gemini-stream.sse"),
    ),
];

fn json(name: &str) -> Value {
    let raw = JSON_FIXTURES
        .iter()
        .find(|(fixture_name, _)| *fixture_name == name)
        .map(|(_, body)| *body)
        .expect("fixture is declared in JSON_FIXTURES");
    serde_json::from_str(raw).unwrap_or_else(|error| panic!("{name} is not valid JSON: {error}"))
}

fn sse(name: &str) -> &'static str {
    SSE_FIXTURES
        .iter()
        .find(|(fixture_name, _)| *fixture_name == name)
        .map(|(_, body)| *body)
        .expect("fixture is declared in SSE_FIXTURES")
}

/// Returns every SSE `data:` payload in order, skipping `event:`/`id:`/comment
/// lines. A payload is returned verbatim so `[DONE]` stays distinguishable.
fn sse_data_payloads(raw: &str) -> Vec<&str> {
    raw.lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .collect()
}

fn sse_json_payloads(raw: &str) -> Vec<Value> {
    sse_data_payloads(raw)
        .into_iter()
        .filter(|payload| *payload != "[DONE]")
        .map(|payload| {
            serde_json::from_str(payload)
                .unwrap_or_else(|error| panic!("SSE payload is not JSON ({payload}): {error}"))
        })
        .collect()
}

fn decode_base64(value: &str) -> Vec<u8> {
    base64::engine::general_purpose::STANDARD
        .decode(value)
        .unwrap_or_else(|error| panic!("fixture payload is not base64: {error}"))
}

fn markdown_table_rows(document: &str) -> Vec<Vec<String>> {
    document
        .lines()
        .filter(|line| line.starts_with('|'))
        .map(|line| {
            line.trim_matches('|')
                .split('|')
                .map(|cell| cell.trim().to_owned())
                .collect()
        })
        .collect()
}

#[test]
fn fixture_inventory_is_declared_and_every_json_payload_parses() {
    assert_eq!(JSON_FIXTURES.len(), 18);
    assert_eq!(SSE_FIXTURES.len(), 9);
    let names = JSON_FIXTURES
        .iter()
        .map(|(name, _)| *name)
        .chain(SSE_FIXTURES.iter().map(|(name, _)| *name))
        .collect::<BTreeSet<_>>();
    assert_eq!(names.len(), 27, "fixture names must be unique");
    for (name, _) in JSON_FIXTURES {
        let _ = json(name);
    }
    for (name, _) in SSE_FIXTURES {
        let raw = sse(name);
        assert!(raw.contains("data: "), "{name} must contain SSE data lines");
    }
}

#[test]
fn readme_records_synthetic_nature_pinned_commit_and_inventory() {
    assert!(README.contains("Every payload in this directory is synthetic"));
    assert!(README.contains("8bf288ecb15263f6a6bf4a82fa806975c6261046"));
    assert!(README.contains("Checked 2026-09-21"));
    assert!(README.contains("9b3198eb84e44a8ad24c32d67eb5a8176ae1d3c7"));
    assert!(README.contains("no real"));
    for (name, _) in JSON_FIXTURES.iter().chain(SSE_FIXTURES.iter()) {
        assert!(README.contains(name), "README must list {name}");
    }
}

#[test]
fn openrouter_chat_fixtures_keep_native_carriers_and_independent_usage_details() {
    let response = json("openrouter-chat-response.json");
    let message = &response["choices"][0]["message"];
    assert_eq!(message["images"].as_array().unwrap().len(), 2);
    assert!(
        message["images"][0]["image_url"]["url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
    assert_eq!(message["reasoning_details"].as_array().unwrap().len(), 2);
    assert_eq!(
        message["reasoning_details"][1]["type"],
        Value::String("reasoning.encrypted".to_owned())
    );
    assert_eq!(message["tool_calls"][0]["id"], "call_synthetic_0001");
    let usage = &response["usage"];
    assert_eq!(usage["prompt_tokens"], 120);
    assert_eq!(usage["prompt_tokens_details"]["cached_tokens"], 32);
    assert_eq!(usage["prompt_tokens_details"]["cache_write_tokens"], 16);
    assert_eq!(usage["completion_tokens_details"]["reasoning_tokens"], 24);
    assert!(
        usage["cost"].is_number(),
        "platform cost stays raw metadata"
    );

    let payloads = sse_json_payloads(sse("openrouter-chat-stream.sse"));
    assert_eq!(
        sse_data_payloads(sse("openrouter-chat-stream.sse")).last(),
        Some(&"[DONE]")
    );
    let image_deltas = payloads
        .iter()
        .filter(|payload| payload.pointer("/choices/0/delta/images").is_some())
        .count();
    assert_eq!(image_deltas, 1, "delta.images is a native chat carrier");
    let usage_only = payloads
        .iter()
        .filter(|payload| {
            payload["choices"].as_array().is_some_and(Vec::is_empty)
                && payload.get("usage").is_some()
        })
        .count();
    assert_eq!(usage_only, 1, "exactly one terminal usage-only chunk");
    let completed = payloads
        .iter()
        .filter(|payload| {
            payload
                .pointer("/choices/0/finish_reason")
                .is_some_and(|reason| !reason.is_null())
        })
        .count();
    assert_eq!(completed, 1);
}

#[test]
fn openrouter_responses_and_messages_fixtures_keep_state_and_cache_facts() {
    let responses = json("openrouter-responses-response.json");
    assert_eq!(responses["store"], Value::Bool(false));
    assert_eq!(responses["previous_response_id"], Value::Null);
    assert_eq!(
        responses["usage"]["input_tokens_details"]["cached_tokens"],
        32
    );
    assert_eq!(
        responses["usage"]["output_tokens_details"]["reasoning_tokens"],
        24
    );

    let responses_stream = sse("openrouter-responses-stream.sse");
    assert!(responses_stream.contains("event: response.completed"));
    let responses_payloads = sse_json_payloads(responses_stream);
    let terminal = responses_payloads
        .iter()
        .find(|payload| payload["type"] == "response.completed")
        .expect("responses stream carries a terminal completed event");
    assert_eq!(terminal["response"]["store"], Value::Bool(false));
    assert_eq!(terminal["response"]["usage"]["total_tokens"], 184);

    let messages = json("openrouter-messages-response.json");
    let usage = &messages["usage"];
    assert_eq!(usage["cache_read_input_tokens"], 32);
    assert_eq!(usage["cache_creation_input_tokens"], 16);
    assert_eq!(usage["cache_creation"]["ephemeral_5m_input_tokens"], 16);
    assert_eq!(usage["cache_creation"]["ephemeral_1h_input_tokens"], 0);
    assert!(
        usage.get("total_tokens").is_none(),
        "Messages declares no total field"
    );

    let messages_stream = sse("openrouter-messages-stream.sse");
    assert!(messages_stream.contains("event: message_stop"));
    let messages_payloads = sse_json_payloads(messages_stream);
    let delta = messages_payloads
        .iter()
        .find(|payload| payload["type"] == "message_delta")
        .expect("messages stream carries message_delta");
    assert_eq!(delta["usage"]["output_tokens"], 40);
    assert!(
        messages_payloads
            .iter()
            .any(|payload| payload["type"] == "content_block_delta"
                && payload.pointer("/delta/type")
                    == Some(&Value::String("input_json_delta".to_owned()))),
        "tool input stays a JSON delta on the native carrier"
    );
}

#[test]
fn image_fixtures_preserve_declared_media_types_and_never_guess_a_format() {
    let response = json("openrouter-images-response.json");
    let declared = response["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["media_type"].as_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        declared,
        ["image/png", "image/jpeg", "image/webp", "image/svg+xml"]
    );
    assert_eq!(response["usage"]["cost"], 0.04);
    assert_eq!(response["usage"]["total_tokens"], 4175);

    let svg_response = json("openrouter-images-svg-response.json");
    let svg_bytes = decode_base64(svg_response["data"][0]["b64_json"].as_str().unwrap());
    let svg_text = std::str::from_utf8(&svg_bytes).expect("SVG payload is UTF-8 markup");
    assert!(svg_text.starts_with("<svg"));
    assert_eq!(svg_response["data"][0]["media_type"], "image/svg+xml");
    assert!(
        svg_response["data"][0].get("size").is_none(),
        "an SVG result carries no pixel specification"
    );

    let unknown = json("openrouter-images-missing-media-type.json");
    assert_eq!(unknown["data"][0].as_object().unwrap().len(), 1);
    assert!(unknown["data"][0].get("media_type").is_none());
    assert_eq!(unknown["data"][1]["media_type"], "image/webp");
    assert_eq!(
        unknown["data"][0]["b64_json"], unknown["data"][1]["b64_json"],
        "two results may share payload bytes and still be two outputs"
    );

    let buffered = json("openrouter-images-buffered-json.json");
    assert_eq!(buffered["data"].as_array().unwrap().len(), 2);
}

#[test]
fn image_stream_fixture_separates_previews_duplicate_replays_and_final_images() {
    let raw = sse("openrouter-images-stream.sse");
    assert_eq!(sse_data_payloads(raw).last(), Some(&"[DONE]"));
    let payloads = sse_json_payloads(raw);
    let partial = payloads
        .iter()
        .filter(|payload| payload["type"] == "image_generation.partial_image")
        .count();
    let completed = payloads
        .iter()
        .filter(|payload| payload["type"] == "image_generation.completed")
        .count();
    assert_eq!(partial, 2, "previews are never final output");
    assert_eq!(completed, 3, "one terminal event is replayed verbatim");
    let mut distinct = BTreeSet::new();
    let mut media_types = BTreeSet::new();
    for payload in payloads
        .iter()
        .filter(|payload| payload["type"] == "image_generation.completed")
    {
        distinct.insert(payload["b64_json"].as_str().unwrap().to_owned());
        media_types.insert(payload["media_type"].as_str().unwrap().to_owned());
    }
    assert_eq!(
        distinct.len(),
        2,
        "a replayed terminal event must not add an output, and two equal payloads in one terminal set still stay two items"
    );
    assert_eq!(media_types.len(), 2);

    let error_raw = sse("openrouter-images-stream-error.sse");
    let error_payloads = sse_json_payloads(error_raw);
    assert!(
        error_payloads
            .iter()
            .any(|payload| payload["type"] == "error"),
        "a typed error event terminates the image stream"
    );
    assert!(
        !error_payloads
            .iter()
            .any(|payload| payload["type"] == "image_generation.completed"),
        "a preview followed by an error yields no final image"
    );
    assert!(!error_raw.contains("[DONE]"));
}

#[test]
fn zen_fixtures_record_each_format_cost_frame_without_output_or_usage() {
    let chat = sse("opencode-zen-chat-stream.sse");
    assert!(chat.contains(r#"data: {"choices":[],"cost":"#));
    assert_eq!(sse_data_payloads(chat).last(), Some(&"[DONE]"));
    let chat_cost = sse_json_payloads(chat)
        .into_iter()
        .find(|payload| payload.get("cost").is_some())
        .expect("oa-compat cost frame");
    assert_eq!(chat_cost["choices"], Value::Array(Vec::new()));
    assert!(chat_cost.get("usage").is_none());

    for (name, frame) in [
        (
            "opencode-zen-responses-stream.sse",
            r#"{"type":"ping","cost":"0.000123"}"#,
        ),
        (
            "opencode-zen-messages-stream.sse",
            r#"{"type":"ping","cost":"0.000123"}"#,
        ),
    ] {
        let raw = sse(name);
        assert!(
            raw.contains(&format!("event: ping\ndata: {frame}\n\n")),
            "{name} must carry the openai/anthropic cost frame verbatim"
        );
    }

    let gemini = sse("opencode-zen-gemini-stream.sse");
    assert!(
        gemini
            .trim_end()
            .ends_with(r#"data: {"type":"ping","cost":"0.000123"}"#)
    );
    let gemini_payloads = sse_json_payloads(gemini);
    assert!(
        gemini_payloads
            .iter()
            .any(|payload| payload["candidates"][0]["finishReason"] == "STOP"),
        "the terminal Gemini chunk still arrives before the cost frame"
    );

    let chat_response = json("opencode-zen-chat-response.json");
    let cost = chat_response["cost"]
        .as_str()
        .expect("platform cost is a string");
    assert!(
        cost.parse::<f64>().is_ok(),
        "the platform cost string stays a string in the fixture"
    );
    let gemini_response = json("opencode-zen-gemini-response.json");
    assert_eq!(
        gemini_response["usageMetadata"]["cachedContentTokenCount"],
        8
    );
}

#[test]
fn embeddings_and_rerank_fixtures_cover_both_encodings_and_platform_metadata() {
    let float_response = json("openrouter-embeddings-response.json");
    assert_eq!(float_response["data"].as_array().unwrap().len(), 2);
    assert!(float_response["data"][0]["embedding"].is_array());
    assert_eq!(float_response["usage"]["prompt_tokens"], 16);
    assert_eq!(float_response["usage"]["total_tokens"], 16);

    let base64_response = json("openrouter-embeddings-base64-response.json");
    let encoded = base64_response["data"][0]["embedding"]
        .as_str()
        .expect("base64 encoding keeps a string vector");
    assert!(!decode_base64(encoded).is_empty());

    let rerank = json("openrouter-rerank-response.json");
    let results = rerank["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["index"], 2);
    assert!(results[0]["relevance_score"].is_number());
    assert_eq!(results[0]["document"]["text"], "Synthetic document two.");
    assert_eq!(rerank["usage"]["search_units"], 1);
    assert_eq!(rerank["usage"]["total_tokens"], 150);
}

#[test]
fn usage_containment_declares_every_new_profile_and_the_containment_rules() {
    let containment = json("openrouter-usage-containment.json");
    let ownership = containment["ownership"].as_object().unwrap();
    let expected = [
        "OPENROUTER_CHAT",
        "OPENROUTER_RESPONSES",
        "OPENROUTER_MESSAGES",
        "OPENROUTER_IMAGES",
        "OPENROUTER_EMBEDDINGS",
        "OPENROUTER_RERANK",
        "OPENCODE_ZEN_CHAT",
        "OPENCODE_ZEN_RESPONSES",
        "OPENCODE_ZEN_MESSAGES",
        "OPENCODE_ZEN_GENERATE_CONTENT",
    ];
    assert_eq!(ownership.len(), expected.len());
    for profile in expected {
        assert!(ownership.contains_key(profile), "missing profile {profile}");
        assert!(
            ownership[profile].get("platform_metadata_only").is_some(),
            "{profile} must state which platform fields are metadata only"
        );
    }
    assert_eq!(
        ownership["OPENROUTER_RERANK"]["input"],
        "usage.total_tokens"
    );
    assert_eq!(
        ownership["OPENROUTER_IMAGES"]["actual_image_count"],
        "count of final distinct data[] results, never usage"
    );
    let rules = containment["rules"].as_array().unwrap();
    assert!(rules.iter().any(|rule| {
        rule.as_str()
            .unwrap()
            .contains("never added to the total a second time")
    }));
    assert!(
        rules
            .iter()
            .any(|rule| rule.as_str().unwrap().contains("never normalized to zero"))
    );
}

#[test]
fn usage_conflict_inventory_covers_missing_invalid_conflicting_and_duplicate_cases() {
    let conflicts = json("openrouter-usage-conflicts.json");
    let cases = conflicts["cases"].as_array().unwrap();
    let ids = cases
        .iter()
        .map(|case| case["id"].as_str().unwrap().to_owned())
        .collect::<BTreeSet<_>>();
    for required in [
        "missing_usage_object",
        "null_total",
        "negative_prompt_tokens",
        "fractional_completion_tokens",
        "overflow_total",
        "cached_greater_than_prompt",
        "reasoning_greater_than_completion",
        "duplicate_owned_usage_key",
        "duplicate_business_key_is_not_a_usage_conflict",
        "cost_only_frame",
        "ping_frame",
        "usage_only_frame",
        "accumulated_then_incremental",
    ] {
        assert!(ids.contains(required), "missing usage case {required}");
    }
    let raw_case = cases
        .iter()
        .find(|case| case["id"] == "duplicate_owned_usage_key")
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(raw_case["body_raw"].as_str().unwrap()).unwrap()["usage"]["prompt_tokens"],
        11,
        "the literal duplicate-key body must stay raw JSON text"
    );

    let errors = json("known-field-errors.json");
    let error_ids = errors["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| case["id"].as_str().unwrap().to_owned())
        .collect::<BTreeSet<_>>();
    for required in [
        "http_200_error_body",
        "stream_error_event",
        "images_data_missing_b64",
        "embeddings_data_index_gap",
        "truncated_sse_terminal",
    ] {
        assert!(
            error_ids.contains(required),
            "missing error case {required}"
        );
    }
}

#[test]
fn provider_routing_fixture_separates_platform_controls_from_business_json() {
    let routing = json("provider-routing-requests.json");
    let accepted = routing["accepted"].as_object().unwrap();
    for api in [
        "OPENROUTER_CHAT",
        "OPENROUTER_RESPONSES",
        "OPENROUTER_MESSAGES",
        "OPENROUTER_IMAGES",
    ] {
        assert!(
            accepted.contains_key(api),
            "missing accepted routing for {api}"
        );
        assert!(accepted[api]["provider"].is_object());
    }
    assert_eq!(
        accepted["OPENROUTER_CHAT"]["provider"]["require_parameters"],
        Value::Bool(false),
        "a caller value is recorded even when the administrator policy may refuse it"
    );
    let refused = routing["refused"].as_array().unwrap();
    let refused_ids = refused
        .iter()
        .map(|case| case["id"].as_str().unwrap().to_owned())
        .collect::<BTreeSet<_>>();
    for required in [
        "models_target_list",
        "route_field",
        "preset_target_change",
        "hosted_image_generation_tool",
        "hosted_web_search_tool",
        "plugins_field",
        "web_search_options",
        "responses_store_true",
        "responses_previous_response_id",
        "same_named_business_argument_is_not_refused",
    ] {
        assert!(refused_ids.contains(required), "missing refusal {required}");
    }
    let business = refused
        .iter()
        .find(|case| case["id"] == "same_named_business_argument_is_not_refused")
        .unwrap();
    assert!(
        business["body"]["tools"][0]["function"]["parameters"]["properties"]
            .get("models")
            .is_some(),
        "business JSON Schema properties named like controls stay opaque"
    );
}

#[test]
fn image_request_fixture_covers_accepted_specs_and_every_declared_refusal() {
    let accepted = json("openrouter-images-request.json");
    assert_eq!(accepted["generation"]["quality"], "max");
    assert_eq!(accepted["generation"]["output_format"], "svg");
    assert_eq!(accepted["generation"]["resolution"], "2K");
    assert_eq!(accepted["generation"]["provider"]["sort"], "price");
    assert_eq!(accepted["generation_tier_size"]["size"], "4K");
    assert_eq!(accepted["generation_pixel_size"]["size"], "2048x2048");
    assert_eq!(
        accepted["edit_with_references"]["input_references"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        accepted["_expected_operations"]["edit_with_references"],
        "ImageEdit"
    );

    let invalid = json("openrouter-images-invalid-requests.json");
    let ids = invalid["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|case| case["id"].as_str().unwrap().to_owned())
        .collect::<BTreeSet<_>>();
    for required in [
        "pixel_size_conflicts_with_resolution",
        "pixel_size_conflicts_with_aspect_ratio",
        "n_below_range",
        "n_above_range",
        "output_compression_out_of_range",
        "unknown_quality_member",
        "background_transparent_without_alpha_format",
        "too_many_references",
        "mask_is_not_representable",
        "file_id_is_not_representable",
        "gateway_hosted_url_request",
        "unsupported_multimodal_embedding_input",
        "embedding_stream",
        "rerank_heterogeneous_documents",
        "rerank_stream",
    ] {
        assert!(
            ids.contains(required),
            "missing invalid request case {required}"
        );
    }
}

#[test]
fn multipart_edit_fixture_is_bounded_and_carries_no_upstream_mask_contract() {
    let multipart = fixture!("openrouter-images-multipart.http");
    assert_eq!(multipart.matches("name=\"image[]\"").count(), 2);
    assert_eq!(multipart.matches("name=\"mask\"").count(), 1);
    assert!(multipart.contains("Content-Type: multipart/form-data; boundary="));
    assert!(
        multipart.starts_with("POST /ai/openai/images/edits HTTP/1.1"),
        "the fixture is a downstream gateway edit request"
    );
    assert!(
        PARAMETER_ACTIONS.contains("There is no upstream `/images/edits`"),
        "the recorded upstream contract has exactly one POST /images entry"
    );
}

#[test]
fn mode_map_enumerates_seven_apis_and_fifty_six_modes() {
    for api in [
        "chat_completions",
        "responses",
        "messages",
        "generate_content",
        "OPENROUTER_IMAGES",
        "OPENAI_EMBEDDINGS",
        "COMPATIBLE_RERANK",
    ] {
        assert!(
            PARAMETER_ACTIONS.contains(api) || CONVERSATION_MODES.contains(api),
            "declared API {api} must be described by the fixture documentation"
        );
    }
    assert!(CONVERSATION_MODES.contains("**28 basic cells**"));
    assert!(CONVERSATION_MODES.contains("**56 basic modes**"));
    let api_rows = markdown_table_rows(CONVERSATION_MODES)
        .into_iter()
        .filter(|row| {
            row.len() == 5
                && row[1..]
                    .iter()
                    .all(|cell| cell.starts_with('S') || cell.starts_with('R'))
        })
        .collect::<Vec<_>>();
    assert_eq!(api_rows.len(), 7, "seven conversation APIs are mapped");
    for row in &api_rows {
        let support = row[1..].iter().filter(|cell| cell.starts_with('S')).count();
        assert_eq!(
            support, 4,
            "row {} must decide all four downstreams",
            row[0]
        );
    }
    assert!(CONVERSATION_MODES.contains("Both stream and non-stream variants"));
    assert!(CONVERSATION_MODES.contains("This map is a plan, not evidence."));
}

#[test]
fn parameter_action_table_covers_every_owned_control_boundary() {
    for required in [
        "options.enforce_parameter_support",
        "provider.require_parameters",
        "openrouter:*",
        "stream_options.include_usage",
        "previous_response_id",
        "cost_details",
        "x-api-key",
        "x-goog-api-key",
        "input_references",
        "output_format",
        "output_compression",
        "aspect_ratio",
        "search_units",
        "encoding_format",
        "SystemOne",
    ] {
        assert!(
            PARAMETER_ACTIONS.contains(required),
            "parameter action table must cover {required}"
        );
    }
    assert!(PARAMETER_ACTIONS.contains("images concurrency 4"));
    assert!(PARAMETER_ACTIONS.contains("never guessed"));
}
