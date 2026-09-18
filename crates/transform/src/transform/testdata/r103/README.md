# R10.3 direct contract baseline

Checked 2026-09-18. These are documentation observations and synthetic fixtures,
plus the user's non-stream ClinePass observation. No upstream account was called.
The task plan owns product scope; an upstream capability does not automatically
add Files, remote state, built-in tools, subscription pricing or account probes.

| API | Preserve/map | Explicit exclusion or recorded loss | Source |
| --- | --- | --- | --- |
| DeepSeek Chat | `/chat/completions`, Bearer; explicit stream; function tools/IDs; `thinking` enabled/disabled, effort none/low/high/max; reasoning history with tools; JSON object; image URL/data URL in user/tool content; usage input=hit+miss, nested cached=hit | Beta strict/prefix excluded; required/named tool choice needs thinking disabled; unsupported Schema must not become JSON object; penalties ignored; sampling semantics depend on thinking; no manufactured history | [Chat](https://api-docs.deepseek.com/api/create-chat-completion/), [Thinking](https://api-docs.deepseek.com/guides/thinking_mode/) |
| DeepSeek Responses | `/responses`, Bearer; instructions/input; effort; functions and call IDs; text format; plain reasoning content; images in user/developer and function outputs; terminal completed/incomplete/failed events without DONE; input cached/output reasoning details | No previous-response/conversation/remote storage; unsupported built-ins excluded; parallel=false cannot be preserved; reasoning summary/encrypted history has no equivalent; ignored controls need explicit loss/rejection; developer text becomes user upstream, so role semantics require assessment | [Responses](https://api-docs.deepseek.com/guides/responses_api/) |
| DeepSeek Messages | `/anthropic/v1/messages`, x-api-key; text/system/max_tokens/stop; functions/tool IDs; thinking and output effort; native base64/URL images; plain thinking history | Budget ignored; only output_config.effort documented; top_k ignored; parallel-disable ignored; document/redacted-thinking excluded; only metadata.user_id supported; is_error ignored, so error-tool semantics cannot silently disappear | [Messages](https://api-docs.deepseek.com/guides/anthropic_api/) |
| ClinePass Chat | `/api/v1/chat/completions`, Bearer; full cline-pass slug; explicit stream (platform default true); functions/results; reasoning and opaque reasoning_details retained in the proven native carrier; base64 image input; input/output/cached independently observed | Non-stream user observation requires outer success/data validation and one-level unwrapping; SSE is independently interpreted; no forced total requirement; missing cache unknown; no conversion of opaque blocks into Anthropic signatures; undocumented cross-wire controls rejected; optional client headers omitted | [ClinePass](https://docs.cline.bot/getting-started/clinepass), [Chat](https://docs.cline.bot/api/chat-completions), [Models](https://docs.cline.bot/api/models), [Errors](https://docs.cline.bot/api/errors) |

Image formats are JPEG/PNG/GIF/WebP for DeepSeek. Native URL fetching belongs
to the upstream; Cyder never downloads or uploads images. Image inputs are not
image generation. See [Vision](https://api-docs.deepseek.com/guides/vision/).

Conflict notes: Chat's reference labels reasoning_content as Beta prefix input,
while the newer thinking guide requires it in tool history. Ordinary tool-history
reasoning is preserved; prefix completion stays excluded. Responses declares
text.format support independently of Chat's JSON-object-only contract. Do not
apply one API's constraints to every API merely because the upstream shares a
model. Known model names document restrictions, not an allowlist or remote catalog.

Cline's prose calls reasoning separate from output. The supplied observation has
prompt=38, completion=42, total=80, reasoning-detail=32. It proves this shape exists,
not a universal additive billing relationship. Keep reasoning as a detail, never
add it again to observed output or infer it from totals. Likewise cost,
gateway_cost and provider_metadata are raw platform data, never internal prices
or Cyder routing facts. Missing/negative/overflow/conflicting counts stay unknown.

`clinepass_non_stream_wrapped.json` is a synthetic reduction of the user's sample:
it retains the wrapper, reasoning/text carrier, usage shape, and platform metadata
boundary, with invented identifiers. It is not a real-account acceptance result.

DeepSeek producer-specific response and usage rules are tracked in
[the usage contract](deepseek-usage-contract.md), with executable test references
and remaining acceptance boundaries.

Task 7 connection-stage primary SDK check (2026-09-18):
[Cline official provider implementation](https://github.com/cline/cline/blob/main/sdk/packages/llms/src/providers/vendors/cline.ts)
uses the OpenAI-compatible client, the documented API root, and usage collection
for Cline gateway products. Retrieved source SHA256:
`baba923b6b9299dc3b30db05ba111258f2e91090da91627a4d9f3b7679d5d349`.
This is code/documentation evidence, not an upstream account test. Native built-in
tool shims, model-brand budget heuristics and SDK cost display are not gateway
contracts adopted here. The [ClinePass parameter action table](clinepass-parameter-actions.md) records the dedicated request rules and executable evidence. Complete manual
cline-pass model identity and explicit stream modes are now asserted in the
request kernel; an unknown legal slug does not require a remote catalog entry.
The generic Chat prose shows a flat non-stream response; the supplied ClinePass
observation owns the dedicated success/data wrapper contract in task 8, without
changing other channels or treating SSE chunks as wrapped responses.

[ClinePass response/usage contract](clinepass-response-contract.md) records task 8 implementation and remaining SSE/integration acceptance.
