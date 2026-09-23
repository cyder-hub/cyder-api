# R10.5 / R10.9 direct contract baseline

Checked 2026-09-23 against the sources below. All payloads here are **synthetic**.
No xAI account, New API deployment, credential, entitlement, paid request, or
remote response was used. The fixtures specify local request and observation
expectations; executable adapter and Router evidence belongs to later tasks.
Placeholder model names, URLs, IDs, and image bytes are inert test data.

## Source boundary

| Platform | Public source | Frozen observation |
| --- | --- | --- |
| xAI | [REST schema](https://docs.x.ai/openapi.json), [Chat](https://docs.x.ai/developers/rest-api-reference/inference/chat-completions), [Responses](https://docs.x.ai/developers/rest-api-reference/inference/responses) | Separate Chat/Responses endpoints and budgets; Chat's documented sample has `completion_tokens` smaller than `reasoning_tokens` while `total_tokens` includes reasoning |
| xAI | [Images generation](https://docs.x.ai/developers/model-capabilities/images/generation), [editing](https://docs.x.ai/developers/model-capabilities/images/editing), [multi-image editing](https://docs.x.ai/developers/model-capabilities/images/multi-image-editing) | JSON images, generation `n` 1–10, edit references, optional aspect/resolution/quality and temporary URL or base64 results |
| xAI | [Image generation tool](https://docs.x.ai/developers/tools/image-generation), [SDK tool declaration](https://github.com/xai-org/xai-sdk-python/blob/main/src/xai_sdk/tools.py) | Hosted tool declaration is `image_generation` with action; Cyder's configured tool model is a local authorization/rating identity, never an outbound `model` control |
| New API | [`v1.0.0-rc.40` relay routes](https://github.com/QuantumNous/new-api/blob/v1.0.0-rc.40/router/relay-router.go), [protocol routes](https://github.com/QuantumNous/new-api/blob/v1.0.0-rc.40/router/task-plugin-protocol-router.go) | Chat, Responses, Messages, Gemini, Images, Embedding and Rerank are public relay entries; this tag is an evidence pin, not a runtime version check |
| New API | [`v1.0.0-rc.40` Images DTO](https://github.com/QuantumNous/new-api/blob/v1.0.0-rc.40/relaykit/dto/openai_image.go), [Embedding DTO](https://github.com/QuantumNous/new-api/blob/v1.0.0-rc.40/relaykit/dto/embedding.go), [Rerank DTO](https://github.com/QuantumNous/new-api/blob/v1.0.0-rc.40/relaykit/dto/rerank.go) | Images `n` capped at 128; image fields retain explicit false/zero; Rerank names are `max_chunk_per_doc` and `overlap_tokens` |

The xAI public REST sample's accounting is deliberately left as reported.
It does not license summing `completion_tokens` and `reasoning_tokens` or
relabeling one as the other. New API is observed solely at its external HTTP/SSE
boundary; its internal provider, plugins, retries, and accounting are opaque.

## Fixture inventory

| File | Synthetic contract fact / expected result |
| --- | --- |
| `xai-chat-response.json` | Visible Chat count, reasoning detail, cache detail, and total that must not be recomputed from the visible count |
| `xai-responses-response.json` | Responses cumulative usage and local image-tool result; declared binding is not a reported remote tool model |
| `xai-images-response.json` | Two actual successful images despite a requested `n` of three; one URL and one base64 result; no inferred pixels or token count |
| `xai-image-edit-request.json` | Ordered URL/data-URL references materialize as JSON, never remote fetch or multipart to xAI |
| `xai-chat-stream.sse` | Content then usage-only terminal chunk and `[DONE]` |
| `newapi-conversation-responses.json` | Four independent raw conversation wire shapes and their own usage fields; no model-brand branch |
| `newapi-images-stream.sse` | Partial preview, completed image, duplicate completed event and terminal error; preview/duplicate do not increase final count |
| `newapi-images-multipart.http` | Bounded edit with local binary image and mask, explicit false/zero and native fields |
| `newapi-utility.json` | Indexed Embedding and Rerank results, text-only input and native Rerank parameter names |
| `newapi-error.json` | External HTTP error and task-only result; no inspection of internal execution or polling |
| `usage-conflicts.json` | Missing/negative/alias-conflicting/duplicate-key counts and platform money; affected meters remain unknown, money is never internal cost |
| `request-boundaries.json` | Reject unsupported top-level/tool controls and preserve same-named business JSON inside tool arguments/schema |

[`contract-matrix.md`](contract-matrix.md) fixes support and rejection cells,
including 4×2 xAI and 4×4 New API conversation candidates. The JSON examples
are parseable data except the `duplicate_keys_raw_json` string, which remains a
literal JSON document so a duplicate-key parser test can exercise it. SSE and
multipart files are raw carrier samples. They contain no Secret or real user body.

No fixture claims that a model accepts every documented field, that a deployment
is reachable, or that the remote provider actually executed exactly once.
