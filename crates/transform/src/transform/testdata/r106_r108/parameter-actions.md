# R10.6 / R10.8 parameter actions

Checked 2026-09-20 against the primary sources in `README.md`. “Preserve” means
preserve only after the owning parser's size/type/invariant checks. Business
JSON inside schemas, function arguments, and tool results is opaque and is not
recursively scrubbed.

## Shared ownership

| Input or behavior | CLIProxyAPI | SiliconFlow |
| --- | --- | --- |
| URL | Require deployment root; reject terminal `/v1` or `/v1beta`; append the complete selected API path exactly once and preserve any reverse-proxy prefix | Known API root defaults to `https://api.siliconflow.cn/v1`; an explicit root override is preserved |
| auth | Emit only the stored upstream `Authorization: Bearer` value | Emit only the stored upstream `Authorization: Bearer` value |
| model, URL, auth, stream, usage owner | Frozen by planning/materialization; Patch cannot replace them | Same |
| unknown native extension | Preserve bounded non-critical fields for the same wire contract; reject collisions with owned controls | Reject unless this table explicitly maps it |
| unknown cross-wire control | Reject before dispatch | Reject before dispatch |
| business JSON | Preserve byte/semantic content within the supported carrier | Same |
| failure/unsupported conversion | Zero dispatch; never retry through another API | Same |

## Conversation APIs

| Control or carrier | CLIProxyAPI action | SiliconFlow action |
| --- | --- | --- |
| stream | Materialize explicit boolean for Chat, Responses, Messages; Gemini stream uses `:streamGenerateContent?alt=sse` | Materialize explicit boolean for Chat/Messages; platform SSE must reach its real terminal form |
| functions/tools and call IDs | Preserve native form; cross-wire conversion requires existing shared tool semantics and stable IDs | Preserve/map only ordinary function tools with stable IDs; strict/schema loss rejects |
| reasoning/thinking | Preserve native same-wire fields; cross-wire opaque signatures/encrypted state reject | Chat maps only documented `enable_thinking`, `thinking_budget`, `reasoning_effort`; Messages keeps its documented native thinking shape; unprovable cross-wire controls reject |
| max token aliases | Reject conflicting non-null aliases; do not guess hidden executor semantics | Map only the selected API's declared field; conflicting aliases reject |
| sampling and stop | Validate declared scalar/array shapes and preserve same-wire values | Preserve documented temperature/top_p/top_k/min_p/frequency penalty/stop where the selected contract supports them |
| `repetition_penalty` | Native same-contract extension may be preserved if present and bounded | Record controlled ineffectiveness; do not claim it changes execution |
| response schema | Preserve native supported shape; cross-wire loss of strict/schema assertions rejects | Chat documented JSON object/schema may pass; Messages or cross-wire conversion must prove equivalence or reject |
| image understanding | Preserve supported URL/data URL carriers; never fetch | Preserve supported Chat/Messages carriers; never fetch; model support remains remote |
| remote state/built-ins/audio/video/batch/files | Reject unless already represented by a specifically supported conversation contract | Reject |
| extra response fields | Preserve native response extensions without making them usage/cost facts | Same |

CLIProxyAPI selection priority after same-protocol and instance-default checks is
Chat, Responses, Messages, Gemini. SiliconFlow's is Chat, Messages. Selection is
final before materialization and no response error causes reselection.

## Independent images

| Input | CLIProxyAPI | SiliconFlow |
| --- | --- | --- |
| `n` | Preserve legal external contract value; one upstream HTTP dispatch; actual results own quantity | Omit or integer 1 only; `n > 1` rejects |
| `batch_size` | Treat as an unknown owned-control collision and reject | Always reject and never emit |
| image references | JSON `images[].image_url`; multipart `image`/`image[]`; URL/data URL/local bytes only | One to three references become ordered `image`, `image2`, `image3`; local bytes become bounded data URLs |
| mask | JSON `mask.image_url` or multipart mask file; URL/data URL/local bytes only | Reject |
| `file_id` | Reject for images and mask | Reject |
| size | Preserve under final Patch validation | Map to `image_size`; do not invent a default |
| seed, negative_prompt, num_inference_steps, guidance_scale, cfg | Preserve as bounded same-contract extensions | Preserve documented scalar types/ranges |
| quality, background, output_format | Preserve where the CLI images contract accepts it | Reject when non-empty because no equivalent mapping is owned |
| response_format | Preserve legal URL/base64 choice; result carrier remains truthful | Omitted or `url` only, used as a delivery constraint and not sent upstream |
| stream | Preserve real JSON/SSE contract; preview is never final | `true` rejects; no synthetic SSE wrapper |
| response | Accept real `url`, data URL, or `b64_json` carriers; never fetch/convert external URL | Map each valid `images[].url` to downstream `data[].url`; response-receipt UTC seconds supplies required downstream `created` only |
| unknown text extension | Preserve bounded non-critical extension after reserved-field collision checks | Reject |
| unknown multipart file part | Reject; do not turn it into arbitrary upload forwarding | Reject |

## Utility and usage

| Producer | Trusted observation | Never inferred or added |
| --- | --- | --- |
| CLI four conversations | Each selected external wire's declared input/output/cache/reasoning fields; totals only cross-check components | Hidden executor/account/model semantics, absent fields, cost metadata |
| SiliconFlow Chat | prompt/completion, standard cached detail, hit/miss aliases when mutually consistent | Model-brand profiles; summing aliases; reasoning added on top of completion |
| SiliconFlow Messages | Its explicit input/output/cache fields under its own inclusion rules | Chat alias relationships |
| SiliconFlow Embeddings | Explicit input token field | Total substituted for missing input; token-id or multimodal tokenizer guesses |
| SiliconFlow Rerank | `meta.tokens.input_tokens` | `billed_units`, search units, classifications, output/image units added to local token price |
| independent images | Count of valid final results; explicit image-token fields only | Request `n`, previews, seed, timing, unknown tokens |
| Responses hosted image tool | Main conversation and tool components separately, reconciling shared totals | Duplicate finals or shared counts charged twice |

At every owned usage path, missing/null, negative, fractional, overflow, literal
duplicate keys, conflicting aliases, component-over-total, cumulative regression,
and missing terminal usage make only the affected quantity unavailable and emit
diagnostics. They never become zero. Unknown SSE control events cannot manufacture
a successful terminal state.
