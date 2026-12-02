use std::collections::BTreeSet;

use super::*;

fn expected_routes() -> BTreeSet<(EndpointId, String)> {
    let mut expected = BTreeSet::new();
    for (id, paths) in [
        (
            EndpointId::ChatCompletions,
            &[
                "/openai/chat/completions",
                "/openai/v1/chat/completions",
                "/chat/completions",
                "/v1/chat/completions",
            ][..],
        ),
        (
            EndpointId::Responses,
            &[
                "/openai/responses",
                "/openai/v1/responses",
                "/responses",
                "/v1/responses",
            ][..],
        ),
        (
            EndpointId::Messages,
            &[
                "/anthropic/messages",
                "/anthropic/v1/messages",
                "/messages",
                "/v1/messages",
            ][..],
        ),
        (
            EndpointId::Embeddings,
            &[
                "/openai/embeddings",
                "/openai/v1/embeddings",
                "/embeddings",
                "/v1/embeddings",
            ][..],
        ),
        (
            EndpointId::Rerank,
            &[
                "/openai/rerank",
                "/openai/v1/rerank",
                "/rerank",
                "/v1/rerank",
            ][..],
        ),
        (
            EndpointId::ImagesGenerations,
            &[
                "/openai/images/generations",
                "/openai/v1/images/generations",
                "/images/generations",
                "/v1/images/generations",
            ][..],
        ),
        (
            EndpointId::ImagesEdits,
            &[
                "/openai/images/edits",
                "/openai/v1/images/edits",
                "/images/edits",
                "/v1/images/edits",
            ][..],
        ),
        (
            EndpointId::GeminiGenerate,
            &[
                "/gemini/models/{id}:generateContent",
                "/gemini/v1/models/{id}:generateContent",
                "/gemini/v1beta/models/{id}:generateContent",
                "/models/{id}:generateContent",
                "/v1/models/{id}:generateContent",
                "/v1beta/models/{id}:generateContent",
            ][..],
        ),
        (
            EndpointId::GeminiStream,
            &[
                "/gemini/models/{id}:streamGenerateContent",
                "/gemini/v1/models/{id}:streamGenerateContent",
                "/gemini/v1beta/models/{id}:streamGenerateContent",
                "/models/{id}:streamGenerateContent",
                "/v1/models/{id}:streamGenerateContent",
                "/v1beta/models/{id}:streamGenerateContent",
            ][..],
        ),
        (
            EndpointId::GeminiCountTokens,
            &[
                "/gemini/models/{id}:countTokens",
                "/gemini/v1/models/{id}:countTokens",
                "/gemini/v1beta/models/{id}:countTokens",
                "/models/{id}:countTokens",
                "/v1/models/{id}:countTokens",
                "/v1beta/models/{id}:countTokens",
            ][..],
        ),
        (
            EndpointId::ModelsList,
            &[
                "/openai/models",
                "/openai/v1/models",
                "/anthropic/models",
                "/anthropic/v1/models",
                "/gemini/models",
                "/gemini/v1/models",
                "/gemini/v1beta/models",
                "/models",
                "/v1/models",
                "/v1beta/models",
            ][..],
        ),
        (
            EndpointId::ModelsRetrieve,
            &[
                "/openai/models/{id}",
                "/openai/v1/models/{id}",
                "/anthropic/models/{id}",
                "/anthropic/v1/models/{id}",
                "/gemini/models/{id}",
                "/gemini/v1/models/{id}",
                "/gemini/v1beta/models/{id}",
                "/models/{id}",
                "/v1/models/{id}",
                "/v1beta/models/{id}",
            ][..],
        ),
    ] {
        for path in paths {
            assert!(expected.insert((id, (*path).to_owned())));
        }
    }
    expected
}

#[test]
fn downstream_api_contract_matches_independent_66_path_expectation() {
    let routes = published_routes();
    let expected = expected_routes();
    assert_eq!(expected.len(), 66);
    assert_eq!(routes.len(), 66);
    assert_eq!(
        routes
            .iter()
            .map(|route| (route.endpoint_id, route.path.clone()))
            .collect::<BTreeSet<_>>(),
        expected
    );
    assert_eq!(
        routes
            .iter()
            .map(|route| (route.method.as_str(), route.path.as_str()))
            .collect::<BTreeSet<_>>()
            .len(),
        66,
        "method and semantic path must be unique"
    );
    for route in &routes {
        assert_eq!(
            route.method,
            if matches!(
                route.endpoint_id,
                EndpointId::ModelsList | EndpointId::ModelsRetrieve
            ) {
                HttpMethod::Get
            } else {
                HttpMethod::Post
            }
        );
        if matches!(
            route.endpoint_id,
            EndpointId::ModelsList | EndpointId::ModelsRetrieve
        ) {
            assert_eq!(route.operation.business_operation(), None);
            match (route.entry, route.version) {
                (EntryKind::Aggregate, RouteVersion::Unversioned | RouteVersion::V1) => {
                    assert_eq!(route.protocol_policy, ProtocolPolicy::AggregateModels);
                    assert_eq!(
                        route.authentication_policy,
                        AuthenticationPolicy::AggregateModels
                    );
                }
                (EntryKind::Aggregate, RouteVersion::V1Beta) | (EntryKind::Gemini, _) => {
                    assert_eq!(
                        route.protocol_policy,
                        ProtocolPolicy::Fixed(DownstreamProtocol::Gemini)
                    );
                    assert_eq!(route.authentication_policy, AuthenticationPolicy::Gemini);
                }
                (EntryKind::Openai, _) => {
                    assert_eq!(
                        route.protocol_policy,
                        ProtocolPolicy::Fixed(DownstreamProtocol::Openai)
                    );
                    assert_eq!(
                        route.authentication_policy,
                        AuthenticationPolicy::OpenaiCompatible
                    );
                }
                (EntryKind::Anthropic, _) => {
                    assert_eq!(
                        route.protocol_policy,
                        ProtocolPolicy::Fixed(DownstreamProtocol::Anthropic)
                    );
                    assert_eq!(route.authentication_policy, AuthenticationPolicy::Anthropic);
                }
            }
        } else {
            let expected_operation = match route.endpoint_id {
                EndpointId::ChatCompletions
                | EndpointId::Responses
                | EndpointId::Messages
                | EndpointId::GeminiGenerate
                | EndpointId::GeminiStream => RequestOperation::Conversation,
                EndpointId::Embeddings => RequestOperation::Embedding,
                EndpointId::Rerank => RequestOperation::Rerank,
                EndpointId::ImagesGenerations => RequestOperation::ImageGeneration,
                EndpointId::ImagesEdits => RequestOperation::ImageEdit,
                EndpointId::GeminiCountTokens => RequestOperation::CountTokens,
                EndpointId::ModelsList | EndpointId::ModelsRetrieve => unreachable!(),
            };
            assert_eq!(
                route.operation.business_operation(),
                Some(expected_operation)
            );
            let expected = match route.endpoint_id {
                EndpointId::Responses => DownstreamProtocol::Responses,
                EndpointId::Messages => DownstreamProtocol::Anthropic,
                EndpointId::GeminiGenerate
                | EndpointId::GeminiStream
                | EndpointId::GeminiCountTokens => DownstreamProtocol::Gemini,
                _ => DownstreamProtocol::Openai,
            };
            assert_eq!(route.protocol_policy, ProtocolPolicy::Fixed(expected));
            assert_eq!(
                route.authentication_policy,
                authentication_policy(route.protocol_policy)
            );
        }
    }
    for id in [
        EndpointId::ChatCompletions,
        EndpointId::Responses,
        EndpointId::Messages,
        EndpointId::Embeddings,
        EndpointId::Rerank,
        EndpointId::ImagesGenerations,
        EndpointId::ImagesEdits,
        EndpointId::GeminiGenerate,
        EndpointId::GeminiStream,
        EndpointId::GeminiCountTokens,
        EndpointId::ModelsList,
        EndpointId::ModelsRetrieve,
    ] {
        assert!(routes.iter().any(|route| route.endpoint_id == id));
    }
}

#[test]
fn downstream_api_contract_groups_gemini_actions_without_duplicate_axum_patterns() {
    let groups = binding_groups();
    assert_eq!(groups.len(), 54);
    assert_eq!(
        groups
            .iter()
            .map(|group| (group.method, group.pattern.as_str()))
            .collect::<BTreeSet<_>>()
            .len(),
        groups.len()
    );
    let action_groups = groups
        .iter()
        .filter(|group| {
            group.method == HttpMethod::Post && group.pattern.ends_with("/models/{*model_resource}")
        })
        .collect::<Vec<_>>();
    assert_eq!(action_groups.len(), 6);
    for group in action_groups {
        assert_eq!(
            group.endpoint_ids,
            [
                EndpointId::GeminiGenerate,
                EndpointId::GeminiStream,
                EndpointId::GeminiCountTokens
            ]
        );
        assert_eq!(
            group.protocol_policy,
            ProtocolPolicy::Fixed(DownstreamProtocol::Gemini)
        );
    }
    assert!(groups.iter().any(
        |group| group.method == HttpMethod::Get && group.pattern == "/models/{*model_resource}"
    ));
    let responses = published_routes()
        .into_iter()
        .find(|route| route.path == "/openai/responses")
        .unwrap();
    assert_eq!(
        responses.protocol_policy,
        ProtocolPolicy::Fixed(DownstreamProtocol::Responses)
    );
    assert_eq!(
        responses.authentication_policy,
        AuthenticationPolicy::OpenaiCompatible
    );
}

#[test]
fn downstream_api_contract_excludes_removed_and_unsupported_namespaces() {
    let actual = published_routes()
        .into_iter()
        .map(|route| route.path)
        .collect::<BTreeSet<_>>();
    for path in [
        "/responses/models",
        "/responses/v1/models",
        "/responses/responses",
        "/responses/v1/responses",
        "/v1beta/chat/completions",
        "/v1beta/responses",
        "/v1beta/messages",
        "/openai/v1beta/models",
        "/anthropic/v1beta/messages",
        "/openai/messages",
        "/anthropic/responses",
        "/gemini/chat/completions",
        "/chat/completion",
        "/api/chat",
        "/ollama/chat",
        "/v2/models",
        "/v1/v1/models",
    ] {
        assert!(!actual.contains(path), "unexpected path {path}");
    }
}
