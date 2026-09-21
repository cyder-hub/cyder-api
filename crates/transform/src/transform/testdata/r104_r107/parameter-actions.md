# R10.4 / R10.7 request parameter actions

Checked 2026-09-21. This is the **OpenRouter and OpenCode Zen producer contract**,
not the policy of whatever vendor model sits behind the platform router. No
provider request was made. Source list and pinned Zen commit are in
[README.md](README.md).

Two rules decide every row below. Same-wire requests keep the native structure
plus a channel-local rule set; cross-wire requests reuse the existing codecs and
IR. An unknown control field with no declared mapping is refused rather than
guessed, while business JSON, tool arguments and JSON Schema properties are
never recursively scrubbed as if they were control parameters.

## OpenRouter conversation (three APIs)

Applies to `OPENROUTER_CHAT`, `OPENROUTER_RESPONSES` and `OPENROUTER_MESSAGES`.
OpenRouter authenticates all three with one Bearer API key and speaks the
platform's own OpenAI, Responses and Anthropic surfaces.

| Owned control or carrier | Action and boundary |
| --- | --- |
| model | Freeze the administrator's exact upstream model identifier. Unknown concrete identifiers are legal; the gateway keeps no built-in remote model list, performs no brand rewrite and does not derive identity from the response `model`/`provider` metadata. |
| stream | Materialize the frozen gateway boolean. Patch cannot change mode or model. |
| provider | Accept the routing fields each API declares (`only`, `order`, `ignore`, `sort`, `allow_fallbacks`, `require_parameters`, `data_collection`, `zdr`, `quantizations`, `max_price`, `preferred_max_latency`, `preferred_min_throughput`). Platform-internal provider fallback is a declared platform behaviour, so it is not a Cyder second attempt. |
| provider.require_parameters | Administrator policy `options.enforce_parameter_support`, default `true`, OpenRouter conversation APIs only. Enabled: an explicit request `false` is refused even if Patch could set it to `true`; when absent the gateway supplies `true`; deleting the whole `provider` object or setting the flag to `false` after Patch is refused. Disabled: nothing is injected, `true`/`false`/absent all pass through unchanged. The gateway does not claim to know per-model parameter support; with no qualifying platform provider the upstream error is returned without disabling the policy and retrying. |
| models, route, fallbacks, target-changing presets, presets | Refused. The upstream model is fixed by the administrator; a request must not re-target the call. |
| platform-hosted tools (`openrouter:*`), plugins, online/search extensions | Refused as control fields. `openrouter:image_generation` is a hosted tool, not the model's own image output, and is never converted into an independent Images request. Ordinary client `function` tools and their results are fully preserved. |
| business JSON named `provider`, `models` or `plugins` | Tool `function.parameters`, tool-call `arguments` and `response_format`/`text.format` schemas are opaque business JSON. A same-named property inside them never triggers a refusal. |
| reasoning, reasoning_details | Preserve the native carrier for the same wire. Signed/opaque reasoning is carried verbatim and never forged into Anthropic signatures, decrypted, or downgraded to plain text. Cross-wire transfer without a declared equivalence is refused. |
| assistant text, tool_calls, tool results | Reuse existing reference integrity: unique call IDs, complete matching results, arguments kept as a JSON object string with original bytes on the native path. |
| input images | Reuse shared validated URL/data-URL carriers. Never fetch an image, never infer pixels or tokens, never upload. The existing OpenAI-wire image MIME allowlist is unchanged; `image/svg+xml` is **not** added to it. |
| streaming usage parameters | Do **not** inject or require `stream_options.include_usage` / `usage.include` for OpenRouter: the platform returns usage automatically. A legal explicit value from the caller is preserved as-is; the old generic OpenAI-wire "must remain enabled" check must not reject OpenRouter. |
| `/responses` state | `store:true` and a non-null `previous_response_id` are refused before normalization because the platform Responses API has no server-side conversation state. The final request keeps `store:false`. Deleting the reference is not an equivalent request. |
| unknown cross-wire controls | Refused. Native same-wire opaque extensions still pass, subject to the known refusals above. |
| platform cost fields | `usage.cost`, `usage.cost_details`, `provider`, `model` are raw platform metadata. They never become an internal price and never change a token fact. |

## OpenCode Zen conversation (four APIs)

Applies to `OPENCODE_ZEN_CHAT`, `OPENCODE_ZEN_RESPONSES`,
`OPENCODE_ZEN_MESSAGES` and `OPENCODE_ZEN_GENERATE_CONTENT`. Each entry uses the
gateway's existing four codecs; only the endpoint, the credential carrier and the
limited supported operation set are Zen-owned.

| Owned control or carrier | Action and boundary |
| --- | --- |
| Authentication | Chat and Responses use `Authorization: Bearer`. Messages uses `x-api-key` (plus the existing code-owned Anthropic version header). GenerateContent uses `x-goog-api-key`. Exactly one carrier is installed; the others are removed first. No downstream key is forwarded and no credential is placed in a URL. |
| model | Freeze the administrator's exact upstream model identifier. Zen model/entry mismatch is an upstream error; Cyder does not reselect an entry and keeps no remote model list. Administrators split instances per entry and enable only the APIs that entry serves. |
| stream | Materialize the frozen gateway boolean for all four entries, including the Gemini `:streamGenerateContent?alt=sse` action. |
| provider | Not a Zen control. A request `provider` field on a Zen API is an unknown cross-wire control and is refused. |
| tools / tool results | Ordinary client functions and results only, using each wire's existing reference integrity. No hosted/Go/SystemOne tool surface. |
| reasoning and opaque state | Same-wire native carriers are preserved. Vendor signature blocks, redacted state and encrypted reasoning without a declared equivalence are refused, never forged. |
| stateless boundary | Reuse the gateway's existing stateless rules: no `previous_response_id`, no `conversation`, no remote store, no background/async jobs. |
| Go, SystemOne, subscriptions, monthly plans, credits | Separate products. Not a Zen API entry, not a control field, not a pricing input. |
| cost frames | `{"choices":[],"cost":"…"}` (oa-compat), `event: ping` + `{"type":"ping","cost":"…"}` (openai/anthropic) and `{"type":"ping","cost":"…"}` (default/Gemini) are metadata. They must not become a completion, an output content event, an error, or an additional token quantity, and the gateway must never drain a cancelled stream to wait for one. |
| model-brand policy | No DeepSeek/Anthropic/OpenAI vendor-specific rule is applied merely because a Zen model name resembles that brand. |

## OpenRouter images (`POST /images`)

One internal `OPENROUTER_IMAGES` API serves both `ImageGeneration` and
`ImageEdit`. There is no upstream `/images/edits`; the gateway never invents one
and never splits one call into several dispatches.

| Owned control or carrier | Action and boundary |
| --- | --- |
| Upstream shape | Always `POST /images` with a JSON body. An OpenAI multipart edit request is parsed locally and re-encoded as this JSON contract. |
| prompt | Required, non-empty. |
| n | Integer 1–10. This is an upper bound: the platform may return fewer, and the actual count comes only from trusted final output. The gateway never simulates `n` with repeated requests. |
| size | Accept a platform tier (`512`/`1K`/`2K`/`4K`) or explicit pixels (`WIDTHxHEIGHT`). An explicit pixel size is authoritative: a conflicting `resolution` or `aspect_ratio` alongside it is refused instead of being clipped or rounded. The generic `WIDTHxHEIGHT` parser must not reject a legal tier. |
| resolution | Tier enum `512`/`1K`/`2K`/`4K`. Concrete pixels are derived per provider and are never guessed by the gateway. |
| aspect_ratio | Declared enum including `auto` and the extended ratios. Out-of-enum values are refused; no nearest-member mapping. |
| quality | Declared enum `auto`/`low`/`medium`/`high`/`xhigh`/`max`. The API schema, not the shorter guide example, owns the membership list. |
| background | `auto`/`transparent`/`opaque`. `transparent` requires an alpha-capable `output_format`. |
| output_format | `png`/`jpeg`/`webp`/`svg`. It is a **request** preference and is never used as proof of the returned format. |
| output_compression | Integer 0–100; only meaningful for webp/jpeg. |
| seed | Integer. |
| provider | The declared image routing fields (`only`, `order`, `ignore`, `sort`, `allow_fallbacks`) and `provider.options` for declared per-provider passthrough. |
| input_references | Generate has none. Edit maps existing URL, data URL and inline multipart bytes losslessly to `input_references`, at most 16. No extra download, no upload-to-URL replacement, no `file_id` resolution, no mask simulation. |
| unsupported edit inputs | A mask or a `file_id` reference has no platform representation and is refused before dispatch. |
| response_format | Absent or `b64_json`. A request for a gateway-hosted URL is refused; the gateway never creates one. |
| stream | Forward the frozen boolean. A provider without native streaming may answer with buffered JSON; the gateway converts that one body into the existing terminal Images SSE without inventing previews and without a second dispatch. |
| body budget | The locally encoded upstream JSON is checked against the existing body budget after encoding, not only before. Base64 expansion counts. |
| resource limits | Reuse `server/src/config/http.rs` unchanged: images concurrency 4, images SSE line/event 32 MiB, buffer 40 MiB, non-stream raw/decoded 32/64 MiB, SSE upstream/downstream 64 MiB each. |

## OpenRouter embeddings (`OPENAI_EMBEDDINGS`) and rerank (`COMPATIBLE_RERANK`)

| Owned control or carrier | Action and boundary |
| --- | --- |
| embedding input | `string`, `string[]`, token-ID array, and batch token-ID arrays. Multimodal content parts, heterogeneous arrays, non-integer token IDs and `stream` are refused before dispatch. |
| dimensions, encoding_format, input_type | Preserved when legal. `encoding_format` is `float` or `base64`; a base64 vector is carried, never decoded into floats. |
| embedding response | Validate item count, `object`/`index` shape and encoding. `prompt_tokens` and `total_tokens` describe one measurement; the gateway never bills both. |
| rerank input | Text `query` and text `documents`, plus legal `top_n` and `return_documents`. Multimodal documents are out of scope and refused. |
| rerank response | Validate `results[].index`, `relevance_score` and document correspondence. |
| rerank usage | `usage.search_units` is platform billing metadata, **not** a token count: it is preserved as raw response data and never becomes a Cyder token or a new SearchUnit meter. Only a trustworthy token count is priced; otherwise the amount stays unknown. |
| utility policy | The generation API policy, the OpenRouter parameter-support policy and the image options never apply to these utility APIs. |

## Cross-channel boundaries

- No new dependency, process YAML key, environment variable or worker is added.
- No request path is chosen by model brand or URL substring.
- Malformed or unsupported input is refused before dispatch with exactly zero
  upstream calls; a failure after dispatch keeps the real execution, usage and
  delivery facts and never retries a second time.
- Body text, base64 image data, secrets and SVG text never enter logs, database
  digests or metric labels. Diagnostics carry only bounded paths, rule IDs and
  categories.

Executable evidence lives in the OpenRouter/Zen request, response, usage, image,
utility and planner tests added by tasks 5–14. This table does not prove those
consumers.
