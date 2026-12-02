pub mod extensions;
pub mod request;
pub mod response;
pub mod stream;
pub mod usage;

pub use extensions::*;
pub use request::*;
pub use response::*;
pub use stream::*;
pub use usage::*;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tool_result_tag_recipes_preserve_opaque_siblings_and_malformed_business_values() {
        for value in [
            json!({"type":"text","text":"hi","temperature":900}),
            json!({"type":"text","text":42}),
            json!({"type":"output_text","reasoning_effort":"business"}),
            json!({"type":"file","filename":["opaque"]}),
            json!({"type":"image","image_url":{"google":"business"}}),
            json!({"type":"image","image_url":null,"result":42}),
        ] {
            let output = unified_tool_result_output_from_value(value.clone());
            assert_eq!(
                output,
                UnifiedToolResultOutput::Json {
                    value: value.clone()
                }
            );
            assert_eq!(unified_tool_result_output_to_value(&output), value);
            let array = json!([value]);
            let output = unified_tool_result_output_from_value(array.clone());
            let UnifiedToolResultOutput::Content { parts } = &output else {
                panic!("array result")
            };
            assert!(matches!(&parts[0], UnifiedToolResultPart::Json { .. }));
            assert_eq!(unified_tool_result_output_to_value(&output), array);
        }
    }

    #[test]
    fn closed_tool_result_text_file_and_image_recipes_still_map_to_typed_parts() {
        let output = unified_tool_result_output_from_value(json!([
            {"type":"text","text":"hi"},
            {"type":"file","filename":"fixture.pdf","file_url":"https://example.com/fixture.pdf"},
            {"type":"image","image_url":"https://example.com/fixture.png","file_url":null}
        ]));
        let UnifiedToolResultOutput::Content { parts } = output else {
            panic!("typed result array")
        };
        assert!(matches!(&parts[0], UnifiedToolResultPart::Text { text } if text == "hi"));
        assert!(
            matches!(&parts[1], UnifiedToolResultPart::File { filename: Some(name), file_url: Some(url) } if name == "fixture.pdf" && url.ends_with("fixture.pdf"))
        );
        assert!(
            matches!(&parts[2], UnifiedToolResultPart::Image { image_url: Some(url), file_url: None, .. } if url.ends_with("fixture.png"))
        );
    }

    #[test]
    fn test_unified_request_core_and_extensions_round_trip() {
        let request = UnifiedRequest {
            model: Some("gpt-4.1".to_string()),
            messages: vec![UnifiedMessage {
                role: UnifiedRole::User,
                content: vec![UnifiedContentPart::Text {
                    text: "hello".to_string(),
                }],
            }],
            items: vec![UnifiedItem::FunctionCall(UnifiedFunctionCallItem {
                id: "call_1".to_string(),
                name: "lookup".to_string(),
                arguments: json!({"city": "Boston"}),
            })],
            tools: Some(vec![UnifiedTool {
                type_: "function".to_string(),
                function: UnifiedFunctionDefinition {
                    name: "lookup".to_string(),
                    description: Some("Finds weather".to_string()),
                    parameters: json!({"type": "object"}),
                    strict: None,
                },
            }]),
            tool_choice: None,
            parallel_tool_calls: None,
            stream: true,
            temperature: Some(0.2),
            max_tokens: Some(128),
            top_p: Some(0.9),
            stop: Some(vec!["DONE".to_string()]),
            seed: Some(7),
            presence_penalty: Some(0.1),
            frequency_penalty: Some(0.2),
            reasoning_effort: Some(UnifiedReasoningEffort::High),
            reasoning_budget_tokens: Some(2048),
            structured_output: Some(UnifiedStructuredOutput::JsonObject),
            extensions: Some(UnifiedRequestExtensions {
                openai: Some(UnifiedOpenAiRequestExtension {
                    tool_choice: Some(json!("auto")),
                    ..Default::default()
                }),
                gemini: Some(UnifiedGeminiRequestExtension {
                    tool_associations: vec![UnifiedGeminiToolAssociation {
                        unified_tool_call_id: "call_1".to_string(),
                        provider_tool_call_id: Some("provider-call-1".to_string()),
                        thought_signature: Some("opaque-signature".to_string()),
                    }],
                    top_k: Some(32),
                }),
                ..Default::default()
            }),
        };

        let core = request.core();
        let (owned_core, extensions) = request.clone().into_core_and_extensions();

        assert_eq!(core.model, owned_core.model);
        assert_eq!(core.messages.len(), owned_core.messages.len());
        assert_eq!(core.messages[0].role, owned_core.messages[0].role);
        assert_eq!(core.messages[0].content, owned_core.messages[0].content);
        assert_eq!(core.items, owned_core.items);
        assert_eq!(core.reasoning_effort, Some(UnifiedReasoningEffort::High));
        assert_eq!(core.reasoning_budget_tokens, Some(2048));
        assert_eq!(
            core.structured_output,
            Some(UnifiedStructuredOutput::JsonObject)
        );
        assert_eq!(core.stream, owned_core.stream);
        assert!(
            extensions
                .as_ref()
                .and_then(|ext| ext.openai.as_ref())
                .is_some()
        );

        let rebuilt = UnifiedRequest::from_core_and_extensions(owned_core, extensions);
        assert_eq!(rebuilt.model, request.model);
        assert_eq!(rebuilt.messages.len(), request.messages.len());
        assert_eq!(rebuilt.messages[0].role, request.messages[0].role);
        assert_eq!(rebuilt.messages[0].content, request.messages[0].content);
        assert_eq!(rebuilt.items, request.items);
        assert_eq!(rebuilt.structured_output, request.structured_output);
        assert_eq!(rebuilt.reasoning_budget_tokens, Some(2048));
        assert_eq!(
            rebuilt
                .gemini_extension()
                .expect("Gemini request extension")
                .tool_associations[0]
                .provider_tool_call_id
                .as_deref(),
            Some("provider-call-1")
        );
        assert_eq!(rebuilt.extensions.is_some(), request.extensions.is_some());
    }

    #[test]
    fn test_unified_response_and_chunk_layering_round_trip() {
        let response = UnifiedResponse {
            id: "resp_1".to_string(),
            model: Some("gpt-4.1".to_string()),
            choices: vec![UnifiedChoice {
                index: 0,
                message: UnifiedMessage {
                    role: UnifiedRole::Assistant,
                    content: vec![UnifiedContentPart::Text {
                        text: "done".to_string(),
                    }],
                },
                items: vec![],
                finish_reason: Some("stop".to_string()),
                logprobs: None,
            }],
            usage: Some(UnifiedUsage {
                input_tokens: 10,
                output_tokens: 5,
                total_tokens: 15,
                ..Default::default()
            }),
            created: Some(1),
            object: Some("response".to_string()),
            system_fingerprint: Some("fp_123".to_string()),
            provider_response_metadata: Some(UnifiedProviderResponseMetadata {
                responses: Some(UnifiedResponsesResponseMetadata {
                    safety_identifier: Some("safe".to_string()),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            synthetic_metadata: Some(UnifiedSyntheticMetadata {
                id: true,
                model: false,
                gemini_safety_ratings: false,
            }),
        };

        let response_core = response.core();
        let response_context = response.context();
        assert_eq!(response_core.id, "resp_1");
        assert_eq!(
            response_context
                .extensions
                .as_ref()
                .and_then(|ext| ext.openai.as_ref())
                .and_then(|openai| openai.system_fingerprint.as_deref()),
            Some("fp_123")
        );
        assert!(response_context.provider_metadata.is_some());
        assert!(response_context.synthetic_metadata.is_some());

        let rebuilt_response =
            UnifiedResponse::from_core_and_context(response_core, response_context);
        assert_eq!(rebuilt_response.system_fingerprint(), Some("fp_123"));
        assert!(rebuilt_response.provider_response_metadata().is_some());
        assert!(rebuilt_response.synthetic_metadata().is_some());

        let chunk = UnifiedChunkResponse {
            id: "chunk_1".to_string(),
            model: Some("gpt-4.1".to_string()),
            choices: vec![UnifiedChunkChoice {
                index: 0,
                delta: UnifiedMessageDelta {
                    role: Some(UnifiedRole::Assistant),
                    content: vec![UnifiedContentPartDelta::TextDelta {
                        index: 0,
                        text: "hi".to_string(),
                    }],
                },
                finish_reason: Some("stop".to_string()),
            }],
            usage: Some(UnifiedUsage {
                input_tokens: 1,
                output_tokens: 1,
                total_tokens: 2,
                ..Default::default()
            }),
            created: Some(2),
            object: Some("response.chunk".to_string()),
            provider_session_metadata: Some(UnifiedProviderSessionMetadata {
                anthropic: Some(UnifiedAnthropicResponseMetadata {
                    role: Some("assistant".to_string()),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            synthetic_metadata: Some(UnifiedSyntheticMetadata {
                id: false,
                model: true,
                gemini_safety_ratings: false,
            }),
        };

        let (chunk_core, chunk_context) = chunk.clone().into_core_and_context();
        assert_eq!(chunk_core.id, "chunk_1");
        assert!(chunk_context.provider_session_metadata.is_some());
        assert!(chunk_context.synthetic_metadata.is_some());

        let rebuilt_chunk = UnifiedChunkResponse::from_core_and_context(chunk_core, chunk_context);
        assert_eq!(rebuilt_chunk.model, chunk.model);
        assert!(rebuilt_chunk.provider_session_metadata().is_some());
        assert!(rebuilt_chunk.synthetic_metadata().is_some());
    }
}
