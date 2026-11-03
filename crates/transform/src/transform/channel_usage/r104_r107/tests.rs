//! R10.4/R10.7 conversation usage ownership.
//!
//! Each of the seven entries owns exactly one field table. These cases fix the
//! total/sub-component relationships, the cache-write TTL containment, the
//! bounded diagnostics for invalid input and the rule that a platform cost
//! field never changes a token fact.

use super::super::*;
use crate::SseEvent;
use crate::transform::stream::usage::WireUsageStreamReducer;
use crate::wire_usage::{WireEvidenceSource, WireUsageObservation, WireUsageOperation, WireValue};
use cyder_domain::channel::{ChannelApiId, ChannelApiIdentity, ChannelType};

fn identity(channel_type: ChannelType, api_id: ChannelApiId) -> ChannelApiIdentity {
    ChannelApiIdentity {
        channel_type,
        api_id,
    }
}

fn known(observation: &WireUsageObservation, meter: M) -> Option<i64> {
    match observation.meters().get(meter) {
        WireValue::Known { quantity, .. } => Some(quantity.get()),
        _ => None,
    }
}

fn is_unknown(observation: &WireUsageObservation, meter: M) -> bool {
    matches!(observation.meters().get(meter), WireValue::Unavailable)
}

/// A meter the producer never declares is `NotApplicable`; either way it is not
/// a trusted quantity.
fn is_not_trusted(observation: &WireUsageObservation, meter: M) -> bool {
    !observation.meters().get(meter).is_known()
}

fn source(observation: &WireUsageObservation, meter: M) -> Option<WireEvidenceSource> {
    match observation.meters().get(meter) {
        WireValue::Known { source, .. } => Some(source),
        _ => None,
    }
}

fn issue(observation: &WireUsageObservation, reason: R, field: F) -> bool {
    observation
        .issues()
        .iter()
        .any(|issue| issue.reason == reason && issue.affected_fields.contains(field))
}

fn observe(channel_type: ChannelType, api_id: ChannelApiId, body: &str) -> WireUsageObservation {
    super::super::observe_channel_generation_usage_bytes(
        body.as_bytes(),
        &identity(channel_type, api_id),
        true,
    )
    .expect("the channel API has a conversation profile")
    .expect("a required observation is produced")
}

#[test]
fn r104_r107_seven_profiles_are_owned_by_their_exact_channel_api() {
    for (channel_type, api_id, profile, expected_name) in [
        (
            ChannelType::Openrouter,
            ChannelApiId::ChatCompletions,
            WireUsageProfile::OpenrouterChatConversation,
            "OPENROUTER_CHAT_CONVERSATION",
        ),
        (
            ChannelType::Openrouter,
            ChannelApiId::Responses,
            WireUsageProfile::OpenrouterResponsesConversation,
            "OPENROUTER_RESPONSES_CONVERSATION",
        ),
        (
            ChannelType::Openrouter,
            ChannelApiId::Messages,
            WireUsageProfile::OpenrouterMessagesConversation,
            "OPENROUTER_MESSAGES_CONVERSATION",
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::ChatCompletions,
            WireUsageProfile::OpencodeZenChatConversation,
            "OPENCODE_ZEN_CHAT_CONVERSATION",
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::Responses,
            WireUsageProfile::OpencodeZenResponsesConversation,
            "OPENCODE_ZEN_RESPONSES_CONVERSATION",
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::Messages,
            WireUsageProfile::OpencodeZenMessagesConversation,
            "OPENCODE_ZEN_MESSAGES_CONVERSATION",
        ),
        (
            ChannelType::OpencodeZen,
            ChannelApiId::GenerateContent,
            WireUsageProfile::OpencodeZenGeminiConversation,
            "OPENCODE_ZEN_GEMINI_CONVERSATION",
        ),
    ] {
        let identity = identity(channel_type, api_id);
        assert_eq!(
            WireUsageProfile::for_channel_api(&identity).unwrap(),
            profile,
            "{channel_type:?}/{api_id:?}"
        );
        assert_eq!(profile.operation(), WireUsageOperation::Conversation);
        assert_eq!(profile.as_str(), expected_name);
        assert_eq!(expected_name.parse::<WireUsageProfile>().unwrap(), profile);
        assert!(WireUsageProfile::ALL.contains(&profile));
        assert!(profile.is_meter_applicable(M::RequestCount));
        assert!(profile.is_meter_applicable(M::TokenUncachedInput));
        assert!(profile.is_meter_applicable(M::TokenCacheRead));
        assert!(profile.is_meter_applicable(M::TokenOutput));
        assert!(profile.is_meter_applicable(M::ImageOutputCount));
    }
    // Cache write is declared only where the platform exposes a write count.
    for (profile, expected) in [
        (WireUsageProfile::OpenrouterChatConversation, true),
        (WireUsageProfile::OpenrouterMessagesConversation, true),
        (WireUsageProfile::OpencodeZenMessagesConversation, true),
        (WireUsageProfile::OpenrouterResponsesConversation, false),
        (WireUsageProfile::OpencodeZenChatConversation, false),
        (WireUsageProfile::OpencodeZenResponsesConversation, false),
        (WireUsageProfile::OpencodeZenGeminiConversation, false),
    ] {
        assert_eq!(
            profile.is_meter_applicable(M::TokenCacheWrite),
            expected,
            "{profile:?}"
        );
    }
    for (profile, expected) in [
        (WireUsageProfile::OpenrouterChatConversation, true),
        (WireUsageProfile::OpenrouterResponsesConversation, true),
        (WireUsageProfile::OpencodeZenChatConversation, true),
        (WireUsageProfile::OpencodeZenResponsesConversation, true),
        (WireUsageProfile::OpencodeZenGeminiConversation, true),
        // The Anthropic wire declares no reasoning detail field.
        (WireUsageProfile::OpenrouterMessagesConversation, false),
        (WireUsageProfile::OpencodeZenMessagesConversation, false),
    ] {
        assert_eq!(
            profile.is_detail_applicable(D::ReasoningOutputTokens),
            expected,
            "{profile:?}"
        );
    }
    assert_eq!(WireUsageProfile::ALL.len(), 38 + 7); // Keep the original 38, then append Go's four and Command's three.
}

#[test]
fn r104_r107_openrouter_chat_owns_cache_read_write_and_reasoning_containment() {
    let observation = observe(
        ChannelType::Openrouter,
        ChannelApiId::ChatCompletions,
        r#"{"usage":{"prompt_tokens":120,"completion_tokens":64,"total_tokens":184,
            "prompt_tokens_details":{"cached_tokens":32,"cache_write_tokens":16},
            "completion_tokens_details":{"reasoning_tokens":24},
            "cost":0.00042,"cost_details":{"upstream_inference_cost":0.00042}}}"#,
    );
    assert_eq!(known(&observation, M::TokenUncachedInput), Some(72));
    assert_eq!(
        source(&observation, M::TokenUncachedInput),
        Some(WireEvidenceSource::DerivedExact)
    );
    assert_eq!(known(&observation, M::TokenCacheRead), Some(32));
    assert_eq!(known(&observation, M::TokenCacheWrite), Some(16));
    assert_eq!(known(&observation, M::TokenOutput), Some(64));
    assert_eq!(
        observation
            .details()
            .get(D::ReasoningOutputTokens)
            .quantity(),
        Some(24)
    );
    // Both cache partitions are separately chargeable, so the three input
    // meters reconstruct the provider's prompt total exactly once.
    assert_eq!(72 + 32 + 16, 120);
    assert!(
        observation.issues().is_empty(),
        "{:?}",
        observation.issues()
    );

    // A cache detail larger than the prompt total is a conflict, not a total.
    let observation = observe(
        ChannelType::Openrouter,
        ChannelApiId::ChatCompletions,
        r#"{"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15,
            "prompt_tokens_details":{"cached_tokens":11,"cache_write_tokens":12}}}"#,
    );
    assert!(is_unknown(&observation, M::TokenUncachedInput));
    assert!(
        issue(
            &observation,
            R::ComponentConflict,
            F::Meter(M::TokenUncachedInput)
        ),
        "{:?}",
        observation.issues()
    );

    // Individually contained cache parts can still conflict in combination.
    let observation = observe(
        ChannelType::Openrouter,
        ChannelApiId::ChatCompletions,
        r#"{"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15,
            "prompt_tokens_details":{"cached_tokens":6,"cache_write_tokens":5}}}"#,
    );
    for meter in [M::TokenUncachedInput, M::TokenCacheRead, M::TokenCacheWrite] {
        assert!(is_unknown(&observation, meter), "{meter:?}");
        assert!(issue(&observation, R::ComponentConflict, F::Meter(meter)));
    }

    // Reasoning larger than the completion total is a conflict.
    let observation = observe(
        ChannelType::Openrouter,
        ChannelApiId::ChatCompletions,
        r#"{"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15,
            "completion_tokens_details":{"reasoning_tokens":6}}}"#,
    );
    assert!(
        issue(&observation, R::ComponentConflict, F::Meter(M::TokenOutput)),
        "{:?}",
        observation.issues()
    );
}

#[test]
fn r104_r107_responses_and_messages_totals_never_add_a_contained_component_twice() {
    let responses = observe(
        ChannelType::Openrouter,
        ChannelApiId::Responses,
        r#"{"usage":{"input_tokens":120,"output_tokens":64,"total_tokens":184,
            "input_tokens_details":{"cached_tokens":32},
            "output_tokens_details":{"reasoning_tokens":24}}}"#,
    );
    assert_eq!(known(&responses, M::TokenUncachedInput), Some(88));
    assert_eq!(known(&responses, M::TokenCacheRead), Some(32));
    assert_eq!(known(&responses, M::TokenOutput), Some(64));
    assert_eq!(
        responses.details().get(D::ReasoningOutputTokens).quantity(),
        Some(24)
    );
    assert!(responses.issues().is_empty());

    for (channel_type, api_id) in [
        (ChannelType::Openrouter, ChannelApiId::Messages),
        (ChannelType::OpencodeZen, ChannelApiId::Messages),
    ] {
        let messages = observe(
            channel_type,
            api_id,
            r#"{"usage":{"input_tokens":88,"output_tokens":40,
                "cache_read_input_tokens":32,"cache_creation_input_tokens":16,
                "cache_creation":{"ephemeral_5m_input_tokens":16,"ephemeral_1h_input_tokens":0}}}"#,
        );
        // The declared total is the sum of the three disjoint components.
        assert_eq!(known(&messages, M::TokenUncachedInput), Some(88));
        assert_eq!(known(&messages, M::TokenCacheRead), Some(32));
        assert_eq!(known(&messages, M::TokenCacheWrite), Some(16));
        assert_eq!(known(&messages, M::TokenOutput), Some(40));
        assert!(is_unknown(&messages, M::TokenOutput) == false);
        assert!(messages.issues().is_empty(), "{:?}", messages.issues());

        // A TTL subset that exceeds its aggregate is a conflict, not a charge.
        let conflicting = observe(
            channel_type,
            api_id,
            r#"{"usage":{"input_tokens":10,"output_tokens":1,
                "cache_read_input_tokens":0,"cache_creation_input_tokens":4,
                "cache_creation":{"ephemeral_5m_input_tokens":3,"ephemeral_1h_input_tokens":3}}}"#,
        );
        assert!(
            issue(
                &conflicting,
                R::ComponentConflict,
                F::Meter(M::TokenCacheWrite)
            ),
            "{channel_type:?}: {:?}",
            conflicting.issues()
        );
    }
}

#[test]
fn r104_r107_zen_chat_and_gemini_keep_their_own_field_ownership() {
    let chat = observe(
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        r#"{"usage":{"prompt_tokens":40,"completion_tokens":12,"total_tokens":52,
            "prompt_tokens_details":{"cached_tokens":8}},"cost":"0.000123"}"#,
    );
    assert_eq!(known(&chat, M::TokenUncachedInput), Some(32));
    assert_eq!(known(&chat, M::TokenCacheRead), Some(8));
    assert_eq!(known(&chat, M::TokenOutput), Some(12));
    assert!(is_not_trusted(&chat, M::TokenCacheWrite));
    assert!(!chat.meters().get(M::TokenCacheWrite).is_applicable());
    assert!(chat.issues().is_empty());

    let gemini = observe(
        ChannelType::OpencodeZen,
        ChannelApiId::GenerateContent,
        r#"{"usageMetadata":{"promptTokenCount":40,"candidatesTokenCount":12,
            "totalTokenCount":52,"cachedContentTokenCount":8},"cost":"0.000123"}"#,
    );
    assert_eq!(known(&gemini, M::TokenUncachedInput), Some(32));
    assert_eq!(known(&gemini, M::TokenCacheRead), Some(8));
    assert_eq!(known(&gemini, M::TokenOutput), Some(12));
    assert!(gemini.issues().is_empty(), "{:?}", gemini.issues());

    // A cached count above the prompt count is a conflict.
    let conflicting = observe(
        ChannelType::OpencodeZen,
        ChannelApiId::GenerateContent,
        r#"{"usageMetadata":{"promptTokenCount":4,"candidatesTokenCount":1,"totalTokenCount":5,"cachedContentTokenCount":9}}"#,
    );
    assert!(
        issue(
            &conflicting,
            R::ComponentConflict,
            F::Meter(M::TokenUncachedInput)
        ),
        "{:?}",
        conflicting.issues()
    );
}

#[test]
fn r104_r107_platform_cost_fields_and_cost_only_frames_never_change_a_token_fact() {
    let plain = observe(
        ChannelType::Openrouter,
        ChannelApiId::ChatCompletions,
        r#"{"usage":{"prompt_tokens":120,"completion_tokens":64,"total_tokens":184,
            "prompt_tokens_details":{"cached_tokens":32,"cache_write_tokens":16},"completion_tokens_details":{"reasoning_tokens":24}}}"#,
    );
    for cost_only in [
        r#"{"usage":{"prompt_tokens":120,"completion_tokens":64,"total_tokens":184,
            "prompt_tokens_details":{"cached_tokens":32,"cache_write_tokens":16},"completion_tokens_details":{"reasoning_tokens":24}},
            "cost":999.99,"cost_details":{"upstream_inference_cost":999.99}}"#,
        r#"{"usage":{"prompt_tokens":120,"completion_tokens":64,"total_tokens":184,
            "prompt_tokens_details":{"cached_tokens":32,"cache_write_tokens":16},"completion_tokens_details":{"reasoning_tokens":24}},
            "cost":"999.99"}"#,
    ] {
        let observed = observe(
            ChannelType::Openrouter,
            ChannelApiId::ChatCompletions,
            cost_only,
        );
        for meter in [
            M::TokenUncachedInput,
            M::TokenCacheRead,
            M::TokenCacheWrite,
            M::TokenOutput,
        ] {
            assert_eq!(
                known(&observed, meter),
                known(&plain, meter),
                "{meter:?} must not follow a platform amount"
            );
        }
    }
    // A cost-only frame carries no usage at all and stays an unknown, not zero.
    let empty = observe(
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        r#"{"choices":[],"cost":"0.000123"}"#,
    );
    assert!(is_unknown(&empty, M::TokenUncachedInput));
    assert!(is_unknown(&empty, M::TokenOutput));
    assert!(is_unknown(&empty, M::TokenCacheRead));
}

#[test]
fn r104_r107_missing_invalid_overflow_and_duplicate_owned_fields_stay_bounded() {
    // A missing usage object leaves every meter unknown rather than zero.
    let missing = observe(
        ChannelType::OpencodeZen,
        ChannelApiId::Responses,
        r#"{"id":"r","status":"completed"}"#,
    );
    assert!(is_unknown(&missing, M::TokenUncachedInput));
    assert!(is_unknown(&missing, M::TokenOutput));
    assert!(
        issue(
            &missing,
            R::ExpectedFieldMissing,
            F::Meter(M::TokenUncachedInput)
        ),
        "{:?}",
        missing.issues()
    );

    // Null, negative, fractional and overflowing values are invalid, never
    // normalized to zero.
    for body in [
        r#"{"usage":{"prompt_tokens":null,"completion_tokens":5,"total_tokens":5}}"#,
        r#"{"usage":{"prompt_tokens":-1,"completion_tokens":5,"total_tokens":4}}"#,
        r#"{"usage":{"prompt_tokens":1.5,"completion_tokens":5,"total_tokens":6}}"#,
        r#"{"usage":{"prompt_tokens":18446744073709551615,"completion_tokens":1,"total_tokens":1}}"#,
        r#"{"usage":[]}"#,
    ] {
        let observation = observe(
            ChannelType::OpencodeZen,
            ChannelApiId::ChatCompletions,
            body,
        );
        assert!(
            is_unknown(&observation, M::TokenUncachedInput),
            "{body} must not produce a trusted input count"
        );
    }

    // A literal duplicate of an owned field invalidates that observation...
    let duplicate = observe(
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        r#"{"usage":{"prompt_tokens":10,"prompt_tokens":11,"completion_tokens":5,"total_tokens":15}}"#,
    );
    assert!(is_unknown(&duplicate, M::TokenUncachedInput));
    assert!(
        issue(
            &duplicate,
            R::ComponentConflict,
            F::Meter(M::TokenUncachedInput)
        ),
        "{:?}",
        duplicate.issues()
    );
    // ...while a duplicate inside business JSON is not a usage conflict. A
    // producer that omits the cache detail leaves the split unknown, exactly
    // like the existing OpenAI wire, rather than guessing zero.
    let business = observe(
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        r#"{"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15,
            "prompt_tokens_details":{"cached_tokens":2}},
            "messages":[{"role":"tool","content":"{\"a\":1,\"a\":2}"}]}"#,
    );
    assert_eq!(known(&business, M::TokenUncachedInput), Some(8));
    assert_eq!(known(&business, M::TokenOutput), Some(5));
    assert!(business.issues().is_empty(), "{:?}", business.issues());
    let no_detail = observe(
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        r#"{"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15},
            "messages":[{"role":"tool","content":"{\"a\":1,\"a\":2}"}]}"#,
    );
    assert!(is_unknown(&no_detail, M::TokenUncachedInput));
    assert_eq!(known(&no_detail, M::TokenOutput), Some(5));

    // The platform cost field is not an owned field, so a duplicate there is
    // not a conflict either.
    let cost_duplicate = observe(
        ChannelType::OpencodeZen,
        ChannelApiId::ChatCompletions,
        r#"{"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15,"prompt_tokens_details":{"cached_tokens":2},"cost":1,"cost":2}}"#,
    );
    assert_eq!(known(&cost_duplicate, M::TokenUncachedInput), Some(8));
    assert!(cost_duplicate.issues().is_empty());
}

#[test]
fn r104_r107_stream_frames_apply_terminal_usage_once_and_never_zero_a_missing_one() {
    fn event(data: &str) -> SseEvent {
        SseEvent {
            data: data.to_owned(),
            ..Default::default()
        }
    }
    for (channel_type, api_id, frames, expected_input, expected_output) in [
        (
            ChannelType::OpencodeZen,
            ChannelApiId::ChatCompletions,
            vec![
                r#"{"id":"z","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"content":"hi"},"finish_reason":null}]}"#,
                r#"{"id":"z","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
                r#"{"id":"z","object":"chat.completion.chunk","created":1,"model":"m","choices":[],"usage":{"prompt_tokens":40,"completion_tokens":12,"total_tokens":52,"prompt_tokens_details":{"cached_tokens":8}}}"#,
                r#"{"choices":[],"cost":"0.000123"}"#,
            ],
            32,
            12,
        ),
        (
            ChannelType::Openrouter,
            ChannelApiId::ChatCompletions,
            vec![
                r#"{"id":"o","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"content":"hi"},"finish_reason":null}]}"#,
                r#"{"id":"o","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}"#,
                r#"{"id":"o","object":"chat.completion.chunk","created":1,"model":"m","choices":[],"usage":{"prompt_tokens":120,"completion_tokens":64,"total_tokens":184,"prompt_tokens_details":{"cached_tokens":32,"cache_write_tokens":16},"completion_tokens_details":{"reasoning_tokens":24}}}"#,
            ],
            72,
            64,
        ),
    ] {
        let identity = identity(channel_type, api_id);
        let mut reducer = WireUsageStreamReducer::new_for_channel_api(&identity).unwrap();
        for frame in &frames {
            reducer.observe_event(&event(frame));
        }
        let snapshot = reducer
            .take_observation(true)
            .unwrap()
            .expect("a terminal snapshot exists");
        assert_eq!(
            snapshot.profile(),
            WireUsageProfile::for_channel_api(&identity).unwrap(),
            "the stream reducer must retain the channel-specific producer profile"
        );
        assert_eq!(
            known(&snapshot, M::TokenUncachedInput),
            Some(expected_input),
            "{channel_type:?}"
        );
        assert_eq!(
            known(&snapshot, M::TokenOutput),
            Some(expected_output),
            "{channel_type:?}"
        );
        // Feeding the same terminal frame twice must not double the quantities:
        // an unchanged frame produces no new observation at all.
        let terminal = frames.last().expect("a terminal frame").to_owned();
        reducer.observe_event(&event(terminal));
        if let Some(repeated) = reducer.take_observation(false).unwrap() {
            assert_eq!(
                known(&repeated, M::TokenUncachedInput),
                Some(expected_input),
                "{channel_type:?} must apply a terminal usage frame exactly once"
            );
            assert_eq!(known(&repeated, M::TokenOutput), Some(expected_output));
        }
    }

    // A stream that ends without a terminal usage frame keeps the quantities
    // unknown; nothing is invented as zero.
    let identity = identity(ChannelType::OpencodeZen, ChannelApiId::ChatCompletions);
    let mut reducer = WireUsageStreamReducer::new_for_channel_api(&identity).unwrap();
    reducer.observe_event(&event(
        r#"{"id":"z","object":"chat.completion.chunk","created":1,"model":"m","choices":[{"index":0,"delta":{"content":"hi"},"finish_reason":null}]}"#,
    ));
    assert!(reducer.take_observation(false).unwrap().is_none());
}

#[test]
fn r104_r107_every_new_stream_profile_reaches_its_channel_evidence_draft() {
    fn event(data: &str) -> SseEvent {
        SseEvent {
            data: data.to_owned(),
            ..Default::default()
        }
    }

    for channel_type in [ChannelType::Openrouter, ChannelType::OpencodeZen] {
        let responses_identity = identity(channel_type, ChannelApiId::Responses);
        let mut reducer = WireUsageStreamReducer::new_for_channel_api(&responses_identity).unwrap();
        reducer.observe_event(&event(
            r#"{"type":"response.completed","response":{"usage":{"input_tokens":20,"output_tokens":4,"total_tokens":24,"input_tokens_details":{"cached_tokens":5},"output_tokens_details":{"reasoning_tokens":1}}}}"#,
        ));
        let observation = reducer.take_observation(true).unwrap().unwrap();
        assert_eq!(
            observation.profile(),
            WireUsageProfile::for_channel_api(&responses_identity).unwrap()
        );
        assert_eq!(known(&observation, M::TokenUncachedInput), Some(15));
        assert_eq!(known(&observation, M::TokenOutput), Some(4));

        let messages_identity = identity(channel_type, ChannelApiId::Messages);
        let mut reducer = WireUsageStreamReducer::new_for_channel_api(&messages_identity).unwrap();
        reducer.observe_event(&event(
            r#"{"type":"message_start","message":{"usage":{"input_tokens":9,"cache_creation_input_tokens":2,"cache_read_input_tokens":3,"output_tokens":0}}}"#,
        ));
        reducer.observe_event(&event(
            r#"{"type":"message_delta","usage":{"output_tokens":4}}"#,
        ));
        let observation = reducer.take_observation(true).unwrap().unwrap();
        assert_eq!(
            observation.profile(),
            WireUsageProfile::for_channel_api(&messages_identity).unwrap()
        );
        assert_eq!(known(&observation, M::TokenUncachedInput), Some(9));
        assert_eq!(known(&observation, M::TokenCacheWrite), Some(2));
        assert_eq!(known(&observation, M::TokenCacheRead), Some(3));
        assert_eq!(known(&observation, M::TokenOutput), Some(4));
    }

    let identity = identity(ChannelType::OpencodeZen, ChannelApiId::GenerateContent);
    let mut reducer = WireUsageStreamReducer::new_for_channel_api(&identity).unwrap();
    reducer.observe_event(&event(
        r#"{"usageMetadata":{"promptTokenCount":10,"cachedContentTokenCount":2,"candidatesTokenCount":4,"thoughtsTokenCount":1,"totalTokenCount":14}}"#,
    ));
    let observation = reducer.take_observation(true).unwrap().unwrap();
    assert_eq!(
        observation.profile(),
        WireUsageProfile::OpencodeZenGeminiConversation
    );
    assert_eq!(known(&observation, M::TokenUncachedInput), Some(8));
    assert_eq!(known(&observation, M::TokenOutput), Some(4));
}

fn observe_utility(
    channel_type: ChannelType,
    api_id: ChannelApiId,
    body: &str,
) -> Result<WireUsageObservation, ChannelUsageError> {
    super::super::observe_channel_utility_usage_bytes(
        body.as_bytes(),
        &identity(channel_type, api_id),
    )
}

#[test]
fn r104_r107_openrouter_utility_reads_only_the_declared_token_fields() {
    let embeddings = observe_utility(
        ChannelType::Openrouter,
        ChannelApiId::Embeddings,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/transform/testdata/r104_r107/openrouter-embeddings-response.json"
        )),
    )
    .expect("OpenRouter embeddings own a utility observation");
    assert_eq!(known(&embeddings, M::TokenUncachedInput), Some(16));
    assert_eq!(
        source(&embeddings, M::TokenUncachedInput),
        Some(WireEvidenceSource::ProviderReported)
    );
    // `cost`/`cost_details` describe money, never tokens.
    assert_eq!(known(&embeddings, M::TokenOutput), None);
    assert!(embeddings.issues().is_empty());

    let rerank = observe_utility(
        ChannelType::Openrouter,
        ChannelApiId::Rerank,
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src/transform/testdata/r104_r107/openrouter-rerank-response.json"
        )),
    )
    .expect("OpenRouter rerank owns a utility observation");
    assert_eq!(known(&rerank, M::TokenUncachedInput), Some(150));
    // `search_units` is the platform's own billing unit: it is never metered as
    // a token and never reaches another meter.
    assert!(is_not_trusted(&rerank, M::TokenOutput));
    assert!(is_not_trusted(&rerank, M::TokenCacheRead));
    assert!(rerank.issues().is_empty());
}

#[test]
fn r104_r107_openrouter_utility_missing_or_invalid_tokens_stay_unknown() {
    // A platform answer that declares only `search_units` keeps the token
    // quantity unknown; nothing is invented as zero.
    let declared_only = observe_utility(
        ChannelType::Openrouter,
        ChannelApiId::Rerank,
        r#"{"results":[{"index":0,"relevance_score":0.5}],"usage":{"search_units":3,"cost":0.0005}}"#,
    )
    .expect("a declared usage object is a valid observation");
    assert!(is_unknown(&declared_only, M::TokenUncachedInput));
    assert!(is_not_trusted(&declared_only, M::TokenUncachedInput));
    assert!(issue(
        &declared_only,
        R::ExpectedFieldMissing,
        F::Meter(M::TokenUncachedInput)
    ));

    let no_usage = observe_utility(
        ChannelType::Openrouter,
        ChannelApiId::Rerank,
        r#"{"results":[{"index":0,"relevance_score":0.5}]}"#,
    )
    .expect("a missing usage object degrades instead of failing");
    assert!(is_unknown(&no_usage, M::TokenUncachedInput));
    assert!(issue(
        &no_usage,
        R::ExpectedFieldMissing,
        F::Meter(M::TokenUncachedInput)
    ));

    let malformed = observe_utility(
        ChannelType::Openrouter,
        ChannelApiId::Rerank,
        r#"{"results":[],"usage":{"total_tokens":"many"}}"#,
    )
    .expect("a malformed quantity degrades instead of failing");
    assert!(is_unknown(&malformed, M::TokenUncachedInput));
    assert!(issue(
        &malformed,
        R::MalformedValue,
        F::Meter(M::TokenUncachedInput)
    ));

    let invalid_body = observe_utility(ChannelType::Openrouter, ChannelApiId::Rerank, "not json")
        .expect("an unparsable body degrades instead of failing");
    assert!(is_unknown(&invalid_body, M::TokenUncachedInput));
    assert!(issue(
        &invalid_body,
        R::MalformedValue,
        F::Meter(M::TokenUncachedInput)
    ));
}

#[test]
fn r104_r107_openrouter_utility_ownership_is_refused_on_an_undeclared_channel() {
    // OpenRouter reuses the frozen OpenAI utility profiles while owning its own
    // observation entry point.
    for (api_id, profile, expected_name, operation) in [
        (
            ChannelApiId::Embeddings,
            WireUsageProfile::OpenAiEmbedding,
            "OPENAI_EMBEDDING",
            WireUsageOperation::Embedding,
        ),
        (
            ChannelApiId::Rerank,
            WireUsageProfile::OpenAiRerank,
            "OPENAI_RERANK",
            WireUsageOperation::Rerank,
        ),
    ] {
        let resolved =
            WireUsageProfile::for_channel_api(&identity(ChannelType::Openrouter, api_id))
                .expect("OpenRouter declares both utility operations");
        assert_eq!(resolved, profile);
        assert_eq!(resolved.as_str(), expected_name);
        assert_eq!(resolved.operation(), operation);
    }
    // A channel that does not declare the OpenRouter utility ownership is
    // refused instead of silently borrowing it.
    assert!(
        observe_utility(
            ChannelType::Openai,
            ChannelApiId::Embeddings,
            r#"{"usage":{"prompt_tokens":1,"total_tokens":1}}"#,
        )
        .is_err(),
        "the OpenRouter utility ownership must not serve the OpenAI channel"
    );
}
