# R10.4 / R10.7 OpenRouter and OpenCode Zen direct contract baseline

Checked 2026-09-21. Every payload in this directory is synthetic: no real
OpenRouter account, OpenCode Zen workspace, credential, entitlement, or network
response was used. The fixtures freeze externally visible shapes for adapter and
transform tests. They do not prove that an upstream account can run a particular
model, that a platform route was taken, or that a paid request succeeds.

Baseline code commit: `9b3198eb84e44a8ad24c32d67eb5a8176ae1d3c7` (clean tree).

## Primary sources

OpenCode Zen is pinned only as evidence, never as a runtime version gate. The
pinned commit is `8bf288ecb15263f6a6bf4a82fa806975c6261046`; the cost-frame
constructor is
[`util/provider/provider.ts`](https://github.com/anomalyco/opencode/blob/8bf288ecb15263f6a6bf4a82fa806975c6261046/packages/console/app/src/routes/zen/util/provider/provider.ts)
and the route surface is
[`routes/zen`](https://github.com/anomalyco/opencode/tree/8bf288ecb15263f6a6bf4a82fa806975c6261046/packages/console/app/src/routes/zen).

| Source | Retrieved contract fact used here |
| --- | --- |
| [OpenRouter Chat](https://openrouter.ai/docs/api/api-reference/chat/create-a-chat-completion), [Responses](https://openrouter.ai/docs/api_reference/responses/overview), [Messages](https://openrouter.ai/docs/api/api-reference/anthropic-messages/create-a-message) | Three conversation entries behind one Bearer API key; Responses has no server-side conversation state, so `store:true` and a non-null `previous_response_id` are not legal |
| [OpenRouter provider routing](https://openrouter.ai/docs/guides/routing/provider-selection), [Server tools](https://openrouter.ai/docs/guides/features/server-tools) | `provider` routing preferences, including platform-internal fallback, are a request fact; server-hosted tools are not ordinary client functions |
| [OpenRouter Images API](https://openrouter.ai/docs/api/api-reference/images/generate-an-image), [Image generation guide](https://openrouter.ai/docs/guides/overview/multimodal/image-generation) | One `POST /images` JSON contract for generation and reference-image editing, `media_type` on each result, `image/svg+xml` for vectorization models, `image_generation.partial_image` / `image_generation.completed` / `error` SSE events, and buffered JSON returned even when `stream:true` was requested by a non-streaming provider |
| [OpenRouter Embeddings](https://openrouter.ai/docs/api/api-reference/embeddings/submit-an-embedding-request), [Rerank](https://openrouter.ai/docs/api/api-reference/rerank/submit-a-rerank-request) | Text/token-array embedding input plus `dimensions`/`encoding_format`/`input_type`; textual rerank with `search_units` that is not a token count |
| [OpenRouter usage accounting](https://openrouter.ai/docs/cookbook/administration/usage-accounting) | Usage is returned automatically; `include_usage` is no longer the prerequisite, and cache read/write plus reasoning are independent details |
| [OpenRouter chat adapter schema](https://github.com/OpenRouterTeam/ai-sdk-provider/blob/main/src/chat/schemas.ts) | Non-stream `message.images` and stream `delta.images` carry native chat image output next to `content`, `reasoning`, `reasoning_details`, `tool_calls` |
| [OpenCode Zen](https://opencode.ai/docs/en/zen/) | Four conversational entries and their relation to real model entries; Go and SystemOne are separate products |

The SDK schema above is used only for its payload contract. Its default MIME
guessing is deliberately **not** adopted: a payload without `media_type` stays
unknown here and is never relabelled `image/png`.

## Fixture inventory

| File | Synthetic contract fact |
| --- | --- |
| `openrouter-chat-response.json` | Non-stream chat with `message.images`, reasoning details, tool calls and independently owned usage details |
| `openrouter-chat-stream.sse` | Content, reasoning, tool-call and `delta.images` deltas plus a terminal usage-only chunk and `[DONE]` |
| `openrouter-responses-response.json` | Responses output items with `store:false`, reasoning item and usage |
| `openrouter-responses-stream.sse` | Responses lifecycle events, including a usage-only terminal event |
| `openrouter-messages-response.json` | Anthropic-shaped Messages response with cache read/write usage details |
| `openrouter-messages-stream.sse` | Messages lifecycle events ending in `message_delta` usage |
| `openrouter-images-response.json` | Buffered `/images` response with PNG, JPEG, WebP and SVG results, per-item `media_type`, and platform `usage.cost` |
| `openrouter-images-svg-response.json` | PNG and `image/svg+xml` results where the SVG payload is UTF-8 base64 without any pixel specification |
| `openrouter-images-missing-media-type.json` | A result whose format is genuinely unknown; `media_type` is omitted and must not be guessed |
| `openrouter-images-stream.sse` | Partial preview, one completed image, a duplicate completed replay, a second completed image, then `[DONE]` |
| `openrouter-images-stream-error.sse` | Partial preview followed by a typed `error` event; no image is final |
| `openrouter-images-buffered-json.json` | A `stream:true` request answered with one buffered JSON body; the gateway derives exactly one terminal Images SSE sequence |
| `openrouter-images-multipart.http` | Bounded multipart edit with repeated inline reference bytes, a data URL reference, an HTTP(S) reference and a mask that has no OpenRouter representation |
| `openrouter-images-request.json` | Accepted generation/edit spec: tier `size`, `resolution`, `aspect_ratio`, `quality: max`, `output_format: svg`, `n`, `seed` and declared provider routing |
| `openrouter-images-invalid-requests.json` | Rejected spec combinations: pixel `size` with conflicting `resolution`/`aspect_ratio`, out-of-range `n`/`output_compression`, unknown enum member, >16 references, mask/file id and gateway-hosted URL requests |
| `openrouter-embeddings-response.json` | Indexed vector output plus `usage.prompt_tokens`/`total_tokens` and platform cost metadata |
| `openrouter-embeddings-base64-response.json` | Base64 `encoding_format` result that must not be decoded into floats by the gateway |
| `openrouter-rerank-response.json` | Indexed rerank results with `relevance_score` and `meta.tokens`; `billed_units.search_units` stays platform metadata |
| `opencode-zen-chat-response.json` | Zen Chat completion; the platform cost string is metadata and never an internal price |
| `opencode-zen-chat-stream.sse` | `oa-compat` cost frame `{"choices":[],"cost":"..."}` after the terminal usage chunk |
| `opencode-zen-responses-stream.sse` | `openai` cost frame `event: ping` + `{"type":"ping","cost":"..."}` |
| `opencode-zen-messages-stream.sse` | `anthropic` cost frame `event: ping` + `{"type":"ping","cost":"..."}` after `message_stop` |
| `opencode-zen-gemini-stream.sse` | Default cost frame `data: {"type":"ping","cost":"..."}` after the terminal Gemini chunk |
| `opencode-zen-gemini-response.json` | Native Gemini `generateContent` response body |
| `openrouter-usage-conflicts.json` | Missing, null, negative, fractional, overflow, alias-conflict, component-over-total and literal duplicate-key usage cases |
| `openrouter-usage-containment.json` | The declared containment/ownership matrix per API for cache read, cache write (5m/1h), reasoning, text and image tokens |
| `known-field-errors.json` | Known structural/type errors that extension preservation must not hide |
| `provider-routing-requests.json` | Accepted `provider` routing shapes per API and the rejected target-changing forms |

Content projection and usage observation are separate. A legal assistant body
does not prove trustworthy usage, and malformed usage does not turn an otherwise
legal body into invented zero usage. Likewise a final image carrier proves an
actual result count but not image-token quantity, pixel specification, price,
provider creation time or successful downstream delivery.

## Conversation mode map

Four downstream protocols × seven new conversation APIs = 28 basic cells, and
streaming/non-streaming doubles them to 56 basic modes. `conversation-modes.md`
records the expected outcome of every one of those modes and the fixture or test
that owns it. A cell is only "supported" once its own executable case exists; an
unsupported cell must be refused before dispatch with zero upstream calls rather
than silently degraded.

The action table in [`parameter-actions.md`](parameter-actions.md) is the
normative request-side implementation input. Usage ownership is normative in
[`usage-containment.json`](usage-containment.json) and the two usage contract
notes. Runtime support, persistence and billing are proved only by the later
task-specific executable tests.
