# ClinePass request parameter actions

Checked 2026-09-18. This is the CLINEPASS Chat request contract, not the
underlying DeepSeek/Anthropic/OpenAI vendor policy. No provider request was made.

Sources: [Cline Chat API](https://docs.cline.bot/api/chat-completions),
[Cline model format and image capabilities](https://docs.cline.bot/api/models),
[ClinePass product](https://docs.cline.bot/getting-started/clinepass), and
[official Cline SDK provider](https://github.com/cline/cline/blob/main/sdk/packages/llms/src/providers/vendors/cline.ts).
The SDK retrieval hash is in README.md. Cline imports OpenAI-compatible message
and function formats; its general Chat documentation is not proof of a flat
ClinePass non-stream response. The user's success/data observation owns task 8.

| Owned control or carrier | Action and boundary |
| --- | --- |
| model | Require administrator's complete `cline-pass/...` identifier; preserve unknown legal slugs. Never prefix a bare name, switch product, or derive identity from returned model/provider metadata. |
| stream | Materialize the frozen gateway boolean for both modes, including false; do not inherit the platform's true default. Patch cannot change mode or model. |
| temperature, top_p, n, max_tokens/max_completion_tokens | Reuse compatible numeric shape/range checks; optional null means unspecified. The gateway owns one assistant choice, so n must be absent/null or integer 1; larger n is refused before dispatch independently of remote vendor capabilities. Reject both non-null budget aliases before normalization. No model-brand budget or sampling heuristic. |
| reasoning_effort | Preserve the compatible declared effort vocabulary, including max; reject unknown effort. An enabled/adaptive source toggle without explicit effort has no proven equivalent and is refused, rather than assigned high. A numeric source thinking budget has no equivalent effort-only representation and is refused even when effort is also supplied. |
| stop, stream_options.include_usage, parallel_tool_calls, logprobs | Check declared string/array/boolean shapes. Scalar controls cannot receive child Patch paths. No Cline-specific claim that the underlying model will support every optional control. |
| response_format / strict function Schema | Use existing compatible JSON object/JSON Schema authority and portability checks across all four sources. Preserve business Schema exactly; never strip assertions to make a candidate legal. Do not import DeepSeek Beta-only restrictions into Cline. |
| tools / assistant tool_calls / tool results | Ordinary function tools only. Require existing source call/result IDs for Chat, Responses and Messages, unique calls and complete matching results; allow results in any order within the pending group. Reject unresolved, duplicate or invented references. Arguments must remain a JSON object string, with original bytes preserved for native Chat. |
| assistant reasoning / reasoning_content | Text only at the assistant position; simultaneous aliases must agree. Never manufacture missing history. |
| assistant reasoning_details | Native array of opaque objects; preserve nested data without decrypting or inspecting business values. Cross-wire vendor signatures, redacted state and Responses encrypted reasoning are refused. |
| input images | Reuse shared validated URL/base64 image carriers; four source protocols and both modes are tested. Do not fetch images or infer pixel/token counts. Audio, documents, file references and built-in tool orchestration have no Cline contract in this task and are refused. |
| previous_response_id, conversation, background, audio, prediction; store:true; non-text modalities | Known unsupported state/output requirements are refused before dispatch and after Patch. Do not silently delete them or create remote state. store:false is accepted as stateless intent. |
| unknown native Chat extensions | Preserve opaque root/message extensions through the compatible path; known control constraints still apply. Unknown cross-wire controls must be refused. Tools arguments, function parameters, response Schema and tool result JSON are never recursively scrubbed. |
| optional client headers | No HTTP-Referer/X-Title injection unless explicitly configured through existing header ownership. Bearer credential and service-root overrides remain channel-owned. |

No ignored platform parameter is established by these sources, so this contract
does not invent Cline-specific Drop actions. Existing cross-wire codec facts
remain visible. Remote model availability and account permissions are not tested.

Executable evidence: `request/assessment/tests.rs` ClinePass tests;
`request/assessment/tests/advanced.rs` all-generation media/state matrix;
`request/assessment/tests.rs` all-generation strict Schema/reference matrices;
`channel/tests.rs` shared Patch/runtime constraint test; and
`server/src/service/channel_adapter/tests.rs` ClinePass URL/auth test.
Actual transport/Writer identity propagation is task 9, Manager/UI are tasks
10/11, Router/financial/Artifact acceptance is task 12, and the final public
compatibility matrix is task 14. These request tests do not prove those consumers.
