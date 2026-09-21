# R10.4 / R10.7 conversation mode map

Checked 2026-09-21. Four downstream protocols × seven new conversation APIs =
**28 basic cells**, doubled by streaming/non-streaming to **56 basic modes**.
This file records the expected outcome of every one of them and the owner that
must produce executable evidence. A mode is only "supported" once its own case
exists and asserts path, authentication, body and upstream call count. No cell
may be silently degraded, and no cell may fall back to another brand's adapter.

## APIs

| # | Channel | API ID | Upstream request contract | Wire |
| --- | --- | --- | --- | --- |
| 1 | OpenRouter | `chat_completions` | `CHAT_COMPLETIONS` | OpenAI |
| 2 | OpenRouter | `responses` | `RESPONSES` | Responses |
| 3 | OpenRouter | `messages` | `ANTHROPIC_MESSAGES` | Anthropic |
| 4 | OpenCode Zen | `chat_completions` | `CHAT_COMPLETIONS` | OpenAI |
| 5 | OpenCode Zen | `responses` | `RESPONSES` | Responses |
| 6 | OpenCode Zen | `messages` | `ANTHROPIC_MESSAGES` | Anthropic |
| 7 | OpenCode Zen | `generate_content` | `GEMINI_GENERATE_CONTENT` | Gemini |

## Expected outcome

`S` = supported by the shared codec plus the channel's own rules.
`R` = refused before dispatch with zero upstream calls. A refusal is a declared
product boundary, not a defect: it must carry a bounded diagnostic and must not
be converted into a lossy rewrite.

| API | OpenAI→ | Responses→ | Anthropic→ | Gemini→ |
| --- | --- | --- | --- | --- |
| OpenRouter chat | S (native) | S (cross-wire) | S (cross-wire) | S (cross-wire) |
| OpenRouter responses | S (cross-wire) | S (native) | S (cross-wire) | S (cross-wire) |
| OpenRouter messages | S (cross-wire) | S (cross-wire) | S (native) | S (cross-wire) |
| Zen chat | S (native) | S (cross-wire) | S (cross-wire) | S (cross-wire) |
| Zen responses | S (cross-wire) | S (native) | S (cross-wire) | S (cross-wire) |
| Zen messages | S (cross-wire) | S (cross-wire) | S (native) | S (cross-wire) |
| Zen generate_content | S (cross-wire) | S (cross-wire) | S (cross-wire) | S (native) |

Both stream and non-stream variants of every cell follow the same support
decision. Native same-wire cells keep the native payload structure; cross-wire
cells go through the existing IR and keep every existing loss/rejection fact.

## Per-cell refusals

The support decision above is about the *contract mapping*. Individual requests
inside a supported cell are still refused when a semantic cannot be preserved:

| Condition | Applies to | Expected |
| --- | --- | --- |
| `store:true` or non-null `previous_response_id` | OpenRouter responses | R, zero dispatch |
| `models`, `route`, fallbacks, target-changing presets | OpenRouter conversation | R, zero dispatch |
| `openrouter:*` hosted tool, `plugins`, online/search extension | OpenRouter conversation | R, zero dispatch |
| Explicit `provider.require_parameters:false` while the policy is enabled | OpenRouter conversation | R, zero dispatch |
| `provider.require_parameters` deleted or set `false` after Patch while the policy is enabled | OpenRouter conversation | R, zero dispatch |
| Signature/redacted/encrypted reasoning without a declared equivalence | All seven | R, zero dispatch |
| Remote-state or background/async requirement | Zen (all four) | R, zero dispatch |
| Request `provider` field | Zen (all four) | R, zero dispatch |
| Multimodal content part that the target wire cannot carry | All seven | R, zero dispatch |
| Model/entry mismatch | Zen (all four) | Dispatched once; the upstream error is reported as-is, and Cyder does not reselect an entry |
| Disabled generation API | All seven | R, zero dispatch (the API is never a candidate) |
| Streaming requested on an API with `supports_streaming = false` | Utility APIs only | R, zero dispatch |

## Modes that must not claim success

- A `usage`-only frame, a `[DONE]` sentinel, a heartbeat and a platform cost
  frame are not completions and not failures.
- HTTP 200 with an `error` body is a failure even though the status is 200.
- An SSE stream that ends without a trusted terminal event is an abnormal
  termination, not a completed response.
- A cancelled request that already received frames keeps the frames it received
  in Artifact and does not wait for a platform cost frame.

## Executable owners

| Scope | Owner |
| --- | --- |
| Contract fixtures and mode map | Task 1 (this file) |
| Channel type, options, Rules V5 | Task 2 |
| URL, authentication, cache isolation | Task 4 |
| OpenRouter request rules and policy fence | Task 5 |
| Zen request rules and selection contract | Task 6 |
| Response and SSE projection | Task 7 |
| Usage observation | Task 8 |
| Images request/spec materialization | Task 9 |
| Images non-stream output and SVG | Task 10 |
| Images SSE and buffered-JSON branch | Task 11 |
| Native chat image output | Task 12 |
| Embeddings and rerank | Task 13 |
| Billing, credit and artifact closure | Task 14 |
| Manager, drafts, UI | Tasks 15–17 |
| Cross-layer and dual-database acceptance | Task 18 |
| Public matrix and operator documentation | Task 19 |
| Final gate and audit | Task 20 |

This map is a plan, not evidence. Until tasks 5–14 exist, every `S` above is
unproven, and the document must not be read as claiming the channels are live.
