# DeepSeek response and usage contract

Checked 2026-09-18 against public primary documentation. Examples in the tests
are synthetic. No real account, provider request or credential was used.

| Frozen API / producer | Independent fields | Exact relation and unavailable fields |
| --- | --- | --- |
| Chat / DEEPSEEK_CHAT_CONVERSATION | prompt_cache_miss_tokens, prompt_cache_hit_tokens, completion_tokens; optional completion_tokens_details.reasoning_tokens | prompt_tokens includes hit + miss; prompt_tokens_details.cached_tokens aliases hit. Derive miss from input - cached only when both are trusted. Conflicting aliases remain unavailable. Reasoning is included in output. |
| Responses / DEEPSEEK_RESPONSES_CONVERSATION | input_tokens, input_tokens_details.cached_tokens, output_tokens; optional output_tokens_details.reasoning_tokens | Cached input is included in input; exact uncached split requires both counters. Reasoning is included in output. Terminal usage is inside response on completed/incomplete/failed events; no DONE is required. |
| Messages / DEEPSEEK_MESSAGES_CONVERSATION | input_tokens, cache_read_input_tokens, output_tokens | Native Messages input and cache-read counters are disjoint. Start usage and cumulative output deltas are reduced independently. Cache creation and independent reasoning/image token details are not declared for this DeepSeek producer. |

Sources: [Chat reference](https://api-docs.deepseek.com/api/create-chat-completion/),
[Responses reference](https://api-docs.deepseek.com/api/create-response/),
[DeepSeek Messages compatibility](https://api-docs.deepseek.com/guides/anthropic_api/).
The Messages guide imports the Messages format and links to the original API:
its disjoint input/cache semantics are documented in
[Messages token breakdown](https://platform.claude.com/docs/en/build-with-claude/prompt-caching).
This format reference does not import Claude pricing, caching features or Meter
applicability into DeepSeek.

Total is a consistency check, never a prerequisite or a source for missing
component counters. Missing counters, malformed/negative values, arithmetic
overflow and cumulative regressions remain unavailable; an explicit reported
zero remains known. Literal duplicate usage keys are inspected only at owned
usage paths; affected quantities become conflicts. Business JSON, arguments,
schema and metadata remain opaque. Multiple root/nested usage carriers are
ambiguous and are not selected by precedence.

Original-response observation is separate from content projection. Native
non-stream bodies and SSE frames retain their original usage structure. Cross
protocol codecs receive a scratch content copy, and usage projection derives
only from the independent producer observation. Generic wire profiles and
constructors retain their historical interpretation. Frozen channel/API
constructors select the new producer; actual proxy consumer migration is owned
by task 9 and is not proven by constructor tests alone.

Plain Chat reasoning_content, Responses reasoning_text and Messages thinking
retain their text through the shared IR. Opaque Messages signatures and Responses
encrypted content must not be relabeled across protocols. Native Responses
apply_patch calls keep their raw input string; cross protocol conversion is
controlled because the shared function-call representation does not establish
an equivalent raw-input custom-tool contract. Native custom-tool streaming uses a bounded raw-input adapter: item and call
IDs, monotonic sequence, input deltas/done, item completion and terminal snapshot
are checked without manufacturing shared function-call arguments. Native frames
retain their actual content. Wrong references, repeated endings, input overflow
and terminal mismatches fail delivery; terminal failure retains partial evidence.

Image input evidence counts occurrences in a final validated payload, including
DeepSeek inline Chat image files and native tool-result images for all three APIs.
Repeated references count repeatedly; no URL fetching, deduplication, pixel/token
estimation or inspection of nested business data occurs. Evidence dispatch and
Writer integration of this counter remain owned by task 9.

Executable assertions live in channel_usage/tests.rs, stream/tests/deepseek.rs,
and input_images.rs. The actual three-API/four-target stream matrix checks text
and reasoning deltas once, two function IDs, terminal outcomes, interrupted
NonFinal usage and native custom-tool frames. Non-stream function arguments keep
business JSON unchanged. The raw-byte response facade carries the original usage
observation into projection before duplicate keys can be erased by Value parsing.
Duplicate cached counters cannot yield a trusted derived uncached amount; an
independent reported miss quantity remains trusted. DeepSeek Messages unsigned
thinking is scoped by frozen identity, preserving historical Anthropic signature
validation. Bare Chat DONE, frames after DONE, mismatched named SSE types and
cross-protocol opaque reasoning state fail without relabeling.

Task 6 independent verification is recorded in the task plan; actual transport,
Artifact, Writer and financial end-to-end coverage remain owned by tasks 9/12.
