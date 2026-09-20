# ClinePass response and usage contract (task 8 complete; production integration follows)

Non-stream behavior is grounded in the user's 2026-09-18 success/data sample,
represented by the synthetic `clinepass_non_stream_wrapped.json`. General
[Cline Chat documentation](https://docs.cline.bot/api/chat-completions) illustrates
a flat non-stream response; that illustration does not override the observed
ClinePass product envelope. No real upstream account call was performed.

The frozen CLINEPASS Chat identity owns one-level non-stream unwrapping. Require
boolean success:true and a valid data completion; reject missing, malformed or
duplicate envelope fields, inner errors and unsuccessful completion endings.
Ordinary channels retain their existing response entry points. SSE never invokes
the non-stream envelope helper. Content codec failures cannot silently become a
successful native ClinePass completion. Business content is opaque.

`transform_result_for_channel_api_bytes` observes the original inner bytes before
JSON conversion, preventing duplicate usage fields from becoming last-value
trusted quantities. `observe_channel_non_stream_generation_usage_bytes` accepts
the full original envelope; the general channel usage observer accepts decoded
completion/SSE content bytes. Production transport must choose the correct
entry point from the frozen actual mode (task 9).

CLINEPASS_CHAT_CONVERSATION is an independent appended producer. Historical
wire-only OpenAI selection remains OPENAI_CONVERSATION. Input includes cached
input: uncached = prompt_tokens - prompt_tokens_details.cached_tokens only when
both fields are independently valid. Missing cache keeps both split meters
unavailable; it is never inferred as zero from total/input/output. Output is
completion_tokens; optional reasoning_tokens is a detail already included in
output, not an additional billable output quantity. Total is an optional
consistency check, never a prerequisite or a substitute for missing fields.
Cache-write and image-output are not applicable. Platform costs, gateway costs,
routing attempts, provider metadata and DeepSeek-specific hit/miss aliases do
not become Cyder meters, prices or dispatch identities. Negative, float, string,
overflow and duplicate owned values remain unavailable; independent fields can
remain known. Byte observer tests verify dependent uncached split degradation.

Native delivery retains the inner completion, including native reasoning and
opaque details. Codec scratch copies map plaintext reasoning to the shared IR;
plaintext reasoning.text details can supply the same trace once, with carrier
metadata loss recorded. Conflicting traces or unproved encrypted/unknown detail
carriers refuse cross-wire delivery rather than becoming vendor signatures.
Upstream raw Artifact still owns the entire envelope; downstream Artifact owns
actual delivered bytes. These Artifact boundaries require transport/Writer
integration tests in tasks 9/12 and are not proven by transform unit tests.

Executable early evidence is in `clinepass_response.rs` and Domain usage profile
tests: four-target non-stream content/usage and native equality, invalid envelopes
and inner errors, repeated success/data, optional total/missing cache, original
byte duplicates and invalid counters, foreign cost/aliases, opaque native/cross
boundaries, and ordinary flat response regression.

Actual `StreamTransformer` evidence is in `stream/tests/clinepass.rs`: four
targets, sparse metadata, native frame equality, plaintext reasoning delta once,
two function IDs/argument fragments, terminal usage on a nonempty choice,
stream/non-stream observation equality without total, absent/invalid/duplicate
cache, cumulative replacement and permanent regression degradation, error and
finish_reason=error with retained usage, bare DONE/EOF/post-terminal failure,
opaque native/cross boundaries, 1MiB argument limit, encrypted native multi-round
history, and combined thinking/two-tool terminal output. Responses final output
indices match emitted item IDs and retain all items; Messages block indices are
contiguous and each block closes once. Separate class mappings prevent reasoning,
text and functions sharing the same source integer index from overwriting one
another. When projection is unavailable, DONE still produces the formal Responses
terminal event with unavailable usage rather than a fabricated zero.

The gateway supports one assistant choice for this channel: n is absent/null or
integer 1; larger n is excluded before dispatch by the same Domain/Patch/runtime
authority. This is a gateway codec contract, not an assertion about remote vendor
capabilities. Unexpected multi-choice completions are rejected. Modern function
calls require distinct nonempty IDs/names and JSON-object argument strings.
Native original argument bytes and business JSON remain unchanged.

Raw non-stream metering validates the envelope's boolean status and object data,
but does not require successful content: valid counters in a platform failure or
malformed completion remain independent evidence. Delivery still requires true
status and a valid completion. Ambiguous or malformed envelope fields are refused;
no success or zero usage is manufactured. Root data/success duplicates and owned
usage duplicates have separate structural/measurement failure paths.

Task 8 independent final verification: Domain462/Transform527 (989 tests in five
suites), fmt/diff and workspace all-targets (0 errors, 9 existing warnings); quick
quality replay=true, 11/11 existing contracts, accounting closure and 7/7 benchmark
checks, summary `/tmp/1789723004685-transform-benchmark-summary.json`. The existing
quality corpus is not a substitute for new-channel unit evidence or the complete
Router/financial/Artifact matrix. Frozen R10.1 manifest and 13 hashes are unchanged.
Production planner/transport/Writer propagation remains task 9; actual four-stage
Artifact and billing/governance acceptance remains task 12. No real-account, S3 or
production-data acceptance is claimed.
