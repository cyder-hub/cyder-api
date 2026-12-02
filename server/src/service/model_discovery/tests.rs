use axum::http::{HeaderMap, HeaderValue};
use cyder_domain::channel::{ChannelConfig, ChannelConfigShape, ChannelType, GenerationApiPolicy};
use serde_json::json;

use super::adapter::*;
use crate::service::provider_credential::ProviderCredential;

pub(super) fn config(channel: ChannelType) -> ChannelConfig {
    let definition = channel.definition();
    let mut config = json!({
        "use_proxy": true,
        "generation_api_policy": GenerationApiPolicy::initial(channel),
    });
    match definition.config_shape {
        ChannelConfigShape::KnownApiRoot => {
            config["base_url_override"] = json!("https://directory.example/deploy/api/v9/");
        }
        ChannelConfigShape::CompatibleApiRoot | ChannelConfigShape::DeploymentRoot => {
            config["base_url"] = json!("https://directory.example/deploy/");
        }
        ChannelConfigShape::VertexDeployment => {
            config["project"] = json!("saved-project");
            config["location"] = json!("us-central1");
        }
    }
    if channel == ChannelType::Openrouter {
        config["options"] =
            serde_json::to_value(cyder_domain::channel::OpenRouterOptions::default()).unwrap();
    }
    serde_json::from_value(json!({"channel_type": channel, "config": config})).unwrap()
}

fn target(channel: ChannelType) -> DirectoryTarget {
    DirectoryTarget::resolve(&config(channel)).unwrap()
}

#[test]
fn all_nineteen_channels_have_fixed_paths_auth_and_capability_projection() {
    assert_eq!(ChannelType::ALL.len(), 19);
    let credential = ProviderCredential::for_test(7, "directory-secret");
    for channel in ChannelType::ALL {
        let definition = channel.definition();
        assert_eq!(
            definition.model_discovery.supported,
            channel != ChannelType::VertexAi
        );
        assert_eq!(
            definition.model_discovery.public_catalog,
            matches!(
                channel,
                ChannelType::Clinepass | ChannelType::CommandCode | ChannelType::OllamaCloud
            )
        );
        let result = DirectoryTarget::resolve(&config(channel));
        if channel == ChannelType::VertexAi {
            assert_eq!(result.unwrap_err(), DirectoryFailure::Unsupported);
            continue;
        }
        let target = result.unwrap();
        assert!(target.use_proxy());
        let suffix = match channel {
            ChannelType::Cliproxyapi | ChannelType::NewApi => "/deploy/v1/models",
            ChannelType::OpencodeGo => "/deploy/api/v9/v1/models",
            ChannelType::Clinepass => "/deploy/api/v9/ai/cline/recommended-models",
            ChannelType::OpenaiCompatible
            | ChannelType::ResponsesCompatible
            | ChannelType::AnthropicCompatible
            | ChannelType::GeminiCompatible => "/deploy/models",
            _ => "/deploy/api/v9/models",
        };
        let url = target.url(None).unwrap();
        assert_eq!(url.path(), suffix, "{channel:?}");
        assert!(url.query().is_none());
        let mut headers = HeaderMap::new();
        for name in [
            "authorization",
            "x-api-key",
            "x-goog-api-key",
            "anthropic-version",
        ] {
            headers.insert(name, HeaderValue::from_static("old-secret"));
        }
        target
            .authenticate(&mut headers, Some(&credential))
            .unwrap();
        match channel {
            ChannelType::Clinepass | ChannelType::CommandCode | ChannelType::OllamaCloud => {
                assert!(target.public_catalog());
                assert!(headers.is_empty());
                target.authenticate(&mut headers, None).unwrap();
            }
            ChannelType::Anthropic | ChannelType::AnthropicCompatible => {
                assert_eq!(headers.len(), 2);
                assert_eq!(headers["x-api-key"], "directory-secret");
                assert_eq!(headers["anthropic-version"], "2023-06-01");
            }
            ChannelType::Gemini | ChannelType::GeminiCompatible => {
                assert_eq!(headers.len(), 1);
                assert_eq!(headers["x-goog-api-key"], "directory-secret");
            }
            _ => {
                assert_eq!(headers.len(), 1);
                assert_eq!(headers["authorization"], "Bearer directory-secret");
            }
        }
        if !target.public_catalog() {
            assert_eq!(
                target.authenticate(&mut HeaderMap::new(), None),
                Err(DirectoryFailure::InvalidCredential)
            );
        }
    }
}

#[test]
fn all_supported_parsers_read_only_exact_ids_and_never_supplier_metadata() {
    for channel in ChannelType::ALL {
        if channel == ChannelType::VertexAi {
            continue;
        }
        let target = target(channel);
        let value = match channel {
            ChannelType::Anthropic | ChannelType::AnthropicCompatible => json!({
                "data": [{"id":"org/Model-V3", "display_name":"wrong"}], "has_more":false,"last_id":null
            }),
            ChannelType::Gemini | ChannelType::GeminiCompatible => json!({
                "models":[{"name":"models/gemini-2.5-pro-001", "baseModelId":"wrong", "displayName":"wrong"},
                    {"name":"org/Model-V3"}, {"name":"models/models/Retained-V1"}]
            }),
            ChannelType::Clinepass => json!({
                "clinePass":[{"id":"cline-pass/org/Model-V3", "pricing":{"input": "99"}}],
                "recommended":[{"id":"wrong"}], "free":[{"id":"wrong"}],"clineCloud":[{"id":"wrong"}]
            }),
            _ => {
                json!({"data":[{"id":"org/Model-V3", "pricing":{"input":"99"}, "supported_parameters":["wrong"]}]})
            }
        };
        let page = target.parse(&value).unwrap();
        assert!(page.next.is_none());
        let ids: Vec<_> = page
            .models
            .iter()
            .map(|model| model.id.as_deref().unwrap())
            .collect();
        if matches!(channel, ChannelType::Gemini | ChannelType::GeminiCompatible) {
            assert_eq!(
                ids,
                ["gemini-2.5-pro-001", "org/Model-V3", "models/Retained-V1"]
            );
        } else if channel == ChannelType::Clinepass {
            assert_eq!(ids, ["cline-pass/org/Model-V3"]);
        } else {
            assert_eq!(ids, ["org/Model-V3"]);
        }
        assert!(page.models.iter().all(|entry| entry.issue.is_none()));
    }
}

#[test]
fn typed_pagination_keeps_origin_and_encodes_cursor_as_one_query_value() {
    let value = "https://untrusted.example/path?key=secret&other=1";
    for (channel, response, query) in [
        (
            ChannelType::Anthropic,
            json!({"data":[{"id":"one"}],"has_more":true,"last_id":value}),
            "after_id",
        ),
        (
            ChannelType::Gemini,
            json!({"models":[{"name":"models/one"}],"nextPageToken":value}),
            "pageToken",
        ),
    ] {
        let target = target(channel);
        let page = target.parse(&response).unwrap();
        let url = target.url(page.next.as_ref()).unwrap();
        assert_eq!(url.host_str(), Some("directory.example"));
        assert_eq!(url.path(), "/deploy/api/v9/models");
        assert_eq!(
            url.query_pairs().collect::<Vec<_>>(),
            [(query.into(), value.into())]
        );
    }
    assert_eq!(
        target(ChannelType::Openai).url(Some(&DirectoryCursor::GeminiPage("one".into()))),
        Err(DirectoryFailure::InvalidCursor)
    );
}

#[test]
fn invalid_ids_are_reported_without_trimming_and_overlong_ids_are_never_projected() {
    let target = target(ChannelType::Openai);
    let page = target
        .parse(
            &json!({"data":[{"id":" org/one "}, {"id":""}, {"id":"bad\nname"},
        {"id":"a".repeat(256)}, {"id":4}, {"displayName":"wrong"}, {"id":"a".repeat(4096)}]}),
        )
        .unwrap();
    assert_eq!(page.models[0].id.as_deref(), Some(" org/one "));
    for index in [0, 1, 2, 3, 6] {
        assert_eq!(
            page.models[index].issue,
            Some(DirectoryEntryIssue::InvalidName)
        );
    }
    assert_eq!(page.models[4].issue, Some(DirectoryEntryIssue::MissingId));
    assert_eq!(page.models[5].id, None);
    assert_eq!(
        target
            .parse(&json!({"data":[{"id":"a".repeat(4097)}]}))
            .unwrap_err(),
        DirectoryFailure::IdTooLong
    );
}

#[test]
fn terminal_empty_lists_succeed_but_nonterminal_empty_pages_cannot_progress() {
    for (channel, value) in [
        (ChannelType::Openai, json!({"data":[]})),
        (ChannelType::Anthropic, json!({"data":[],"has_more":false})),
        (ChannelType::Gemini, json!({"models":[]})),
        (ChannelType::Gemini, json!({})),
        (ChannelType::Clinepass, json!({"clinePass":[]})),
    ] {
        let mut accumulator = DirectoryAccumulator::default();
        assert!(
            accumulator
                .accept(target(channel).parse(&value).unwrap())
                .unwrap()
                .is_none()
        );
        assert_eq!(accumulator.completeness(), DirectoryCompleteness::Complete);
        assert_eq!(accumulator.entries().count(), 0);
    }
    for (channel, value) in [
        (
            ChannelType::Anthropic,
            json!({"data":[],"has_more":true,"last_id":"next"}),
        ),
        (
            ChannelType::Gemini,
            json!({"models":[],"nextPageToken":"next"}),
        ),
    ] {
        assert_eq!(
            target(channel).parse(&value).unwrap_err(),
            DirectoryFailure::NoProgress
        );
    }
}

#[test]
fn malformed_top_level_and_pagination_contracts_fail_explicitly() {
    for (channel, value, reason) in [
        (
            ChannelType::Openai,
            json!([]),
            DirectoryFailure::InvalidStructure,
        ),
        (
            ChannelType::Openai,
            json!({"data":{}}),
            DirectoryFailure::InvalidStructure,
        ),
        (
            ChannelType::Openai,
            json!({"data":[true]}),
            DirectoryFailure::InvalidStructure,
        ),
        (
            ChannelType::Openai,
            json!({}),
            DirectoryFailure::InvalidStructure,
        ),
        (
            ChannelType::Clinepass,
            json!({"free":[]}),
            DirectoryFailure::InvalidStructure,
        ),
        (
            ChannelType::Gemini,
            json!({"error":{}}),
            DirectoryFailure::InvalidStructure,
        ),
        (
            ChannelType::Gemini,
            json!({"models":null}),
            DirectoryFailure::InvalidStructure,
        ),
        (
            ChannelType::Anthropic,
            json!({"data":[],"has_more":"false"}),
            DirectoryFailure::InvalidStructure,
        ),
        (
            ChannelType::Anthropic,
            json!({"data":[{"id":"one"}],"has_more":true,"last_id":null}),
            DirectoryFailure::InvalidCursor,
        ),
        (
            ChannelType::Gemini,
            json!({"models":[{"name":"models/one"}],"nextPageToken":17}),
            DirectoryFailure::InvalidCursor,
        ),
        (
            ChannelType::Gemini,
            json!({"models":[{"name":"models/one"}],"nextPageToken":"a".repeat(4097)}),
            DirectoryFailure::InvalidCursor,
        ),
    ] {
        assert_eq!(target(channel).parse(&value).unwrap_err(), reason);
    }
}

#[test]
fn duplicate_ids_have_stable_order_and_repeated_or_stalled_cursors_are_incomplete() {
    let target = target(ChannelType::Anthropic);
    let mut accumulator = DirectoryAccumulator::default();
    accumulator.accept(target.parse(&json!({"data":[{"id":"z"},{"id":"a"},{"id":"z"},{}],"has_more":true,"last_id":"first"})).unwrap()).unwrap();
    assert_eq!(accumulator.duplicates, 1);
    assert_eq!(accumulator.missing_ids, 1);
    assert_eq!(
        accumulator
            .entries()
            .map(|entry| entry.id.as_deref().unwrap())
            .collect::<Vec<_>>(),
        ["a", "z"]
    );
    assert_eq!(
        accumulator.accept(
            target
                .parse(&json!({"data":[{"id":"b"}],"has_more":true,"last_id":"first"}))
                .unwrap()
        ),
        Err(DirectoryFailure::RepeatedCursor)
    );
    assert_eq!(
        accumulator.completeness(),
        DirectoryCompleteness::Incomplete
    );
    let mut stalled = DirectoryAccumulator::default();
    stalled
        .accept(
            target
                .parse(&json!({"data":[{"id":"a"}],"has_more":true,"last_id":"first"}))
                .unwrap(),
        )
        .unwrap();
    assert_eq!(
        stalled.accept(
            target
                .parse(&json!({"data":[{"id":"a"}],"has_more":true,"last_id":"second"}))
                .unwrap()
        ),
        Err(DirectoryFailure::NoProgress)
    );
    assert_eq!(stalled.completeness(), DirectoryCompleteness::Incomplete);
}

#[test]
fn page_and_unique_entry_limits_never_report_complete_on_truncation() {
    let target = target(ChannelType::Gemini);
    let mut pages = DirectoryAccumulator::default();
    for index in 0..MAX_DIRECTORY_PAGES {
        let result = pages.accept(target.parse(&json!({"models":[{"name":format!("models/item-{index}")}],"nextPageToken":format!("cursor-{index}")})).unwrap());
        if index + 1 == MAX_DIRECTORY_PAGES {
            assert_eq!(result, Err(DirectoryFailure::PageLimit));
        } else {
            assert!(result.is_ok());
        }
    }
    assert_eq!(pages.completeness(), DirectoryCompleteness::Incomplete);
    let mut entries = DirectoryAccumulator::default();
    let list: Vec<_> = (0..MAX_DIRECTORY_ENTRIES + 1)
        .map(|index| json!({"name":format!("models/item-{index}")}))
        .collect();
    assert_eq!(
        entries.accept(target.parse(&json!({"models":list})).unwrap()),
        Err(DirectoryFailure::EntryLimit)
    );
    assert_eq!(entries.entries().count(), MAX_DIRECTORY_ENTRIES);
    assert_eq!(entries.completeness(), DirectoryCompleteness::Incomplete);
    let mut exactly = DirectoryAccumulator::default();
    let list: Vec<_> = (0..MAX_DIRECTORY_ENTRIES)
        .map(|index| json!({"name":format!("models/item-{index}")}))
        .collect();
    exactly
        .accept(target.parse(&json!({"models":list})).unwrap())
        .unwrap();
    assert_eq!(exactly.completeness(), DirectoryCompleteness::Complete);
}
