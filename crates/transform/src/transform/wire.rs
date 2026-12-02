use cyder_domain::enums::{DownstreamProtocol, UpstreamProtocol};

/// Returns whether the downstream and upstream protocols use the same public
/// wire family. This is the single authority for Transform execution,
/// observability, and evidence projection.
pub const fn protocols_share_wire_format(
    downstream_protocol: DownstreamProtocol,
    upstream_protocol: UpstreamProtocol,
) -> bool {
    matches!(
        (downstream_protocol, upstream_protocol),
        (DownstreamProtocol::Openai, UpstreamProtocol::Openai)
            | (DownstreamProtocol::Responses, UpstreamProtocol::Responses)
            | (DownstreamProtocol::Anthropic, UpstreamProtocol::Anthropic)
            | (DownstreamProtocol::Gemini, UpstreamProtocol::Gemini)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transform::transform_request_data;
    use serde_json::{Value, json};

    fn request(protocol: DownstreamProtocol) -> Value {
        match protocol {
            DownstreamProtocol::Openai => json!({
                "model": "source",
                "messages": [{"role": "user", "content": "hello"}],
            }),
            DownstreamProtocol::Responses => json!({
                "model": "source",
                "input": "hello",
            }),
            DownstreamProtocol::Anthropic => json!({
                "model": "source",
                "max_tokens": 64,
                "messages": [{"role": "user", "content": "hello"}],
            }),
            DownstreamProtocol::Gemini => json!({
                "contents": [{"role": "user", "parts": [{"text": "hello"}]}],
            }),
        }
    }

    #[test]
    fn four_by_four_wire_matrix_has_only_the_four_identity_pairs() {
        let downstream = [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ];
        let upstream = [
            UpstreamProtocol::Openai,
            UpstreamProtocol::Responses,
            UpstreamProtocol::Anthropic,
            UpstreamProtocol::Gemini,
        ];

        let mut same_wire_pairs = 0;
        for (downstream_index, downstream_protocol) in downstream.into_iter().enumerate() {
            for (upstream_index, upstream_protocol) in upstream.into_iter().enumerate() {
                let expected = downstream_index == upstream_index;
                assert_eq!(
                    protocols_share_wire_format(downstream_protocol, upstream_protocol),
                    expected,
                    "unexpected Wire relation for {downstream_protocol:?}/{upstream_protocol:?}",
                );
                same_wire_pairs += usize::from(expected);
            }
        }
        assert_eq!(same_wire_pairs, 4);
    }

    #[test]
    fn four_by_four_request_transform_matrix_records_transform_facts_without_app_projection() {
        let downstream = [
            DownstreamProtocol::Openai,
            DownstreamProtocol::Responses,
            DownstreamProtocol::Anthropic,
            DownstreamProtocol::Gemini,
        ];
        let upstream = [
            UpstreamProtocol::Openai,
            UpstreamProtocol::Responses,
            UpstreamProtocol::Anthropic,
            UpstreamProtocol::Gemini,
        ];

        for downstream_protocol in downstream {
            for upstream_protocol in upstream {
                let transformed = transform_request_data(&crate::test_transform_context(),
                    request(downstream_protocol),
                    downstream_protocol,
                    upstream_protocol,
                    false,
                )
                .unwrap_or_else(|failure| {
                    panic!(
                        "minimal {downstream_protocol:?}/{upstream_protocol:?} request failed: {:?}",
                        failure.reason_code,
                    )
                });
                let same_wire = protocols_share_wire_format(downstream_protocol, upstream_protocol);
                assert!(transformed.summary.total_fact_count > 0);
                if same_wire {
                    assert!(
                        transformed.summary.facts.iter().any(|fact| {
                            fact.reason_code
                                == cyder_domain::request_evidence::TransformReasonCode::SameWirePassthrough
                        }),
                        "same-wire {downstream_protocol:?}/{upstream_protocol:?} must retain a passthrough fact",
                    );
                } else {
                    assert!(
                        transformed.summary.facts.iter().all(|fact| {
                            fact.reason_code
                                != cyder_domain::request_evidence::TransformReasonCode::SameWirePassthrough
                        }),
                        "cross-wire {downstream_protocol:?}/{upstream_protocol:?} must not report same-wire passthrough",
                    );
                }
            }
        }
    }
}
