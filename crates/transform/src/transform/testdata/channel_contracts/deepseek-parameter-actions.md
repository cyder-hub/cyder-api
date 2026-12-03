# DeepSeek request parameter actions

Checked against public official documentation on 2026-09-22. This is a code-owned
request contract, not an administrator-configurable parameter language. Implementation:
`request/deepseek.rs`, `request/deepseek/source_controls.rs`, and Domain channel constraints.

| Control | Chat | Responses | Messages |
| --- | --- | --- | --- |
| Model and stream | Frozen requested model; explicit stream boolean | Same | Same |
| Unspecified effort | Preserve omission | Preserve omission | Preserve omission |
| Explicit max | Preserve max | Preserve max | Preserve max |
| Effort aliases | minimal→low; medium/xhigh→high; ultra→max, with minor facts | Same | Same |
| Explicit disabled thinking | thinking disabled / effort none | effort none | thinking disabled |
| Numeric thinking budget | Reject | Reject source budget | Reject |
| Temperature while thinking | Validate, then drop with minor fact | Same | Same |
| Top-p while thinking, below floor | Validate, map to documented 0.95 with minor fact | Same | Same |
| Top-p while not thinking, other than 1 | Validate, drop with minor fact | Same | Same |
| Frequency/presence penalty | Validate, then drop with minor fact | Same | Same |
| Native top-k | No declared control | No declared control | Drop with minor fact |
| Native text verbosity | No declared control | Validate, then drop with minor fact | No declared control |
| Caller identity | user_id | user | metadata.user_id |
| Source metadata extras, cache hints, citations | Drop declared Anthropic source positions with minor facts | Same | Same |
| Strict functions / Beta prefix | Reject | Reject strict functions | Reject strict functions |
| Disallow parallel tools | Reject | Reject | Reject disable_parallel_tool_use=true |
| Structured output | Text / JSON object; reject JSON Schema | Preserve supported text.format Schema | Reject output_config.format |
| Remote state / builtin orchestration | Preserve explicit `store: false`; reject `store: true` | Stateless store=false; reject state references / builtin tools | Preserve the registered `web_search_20250305` server tool; reject container/MCP/unknown builtin tools |
| Missing Chat thinking-tool history | In the current thinking turn, require `reasoning_content` when the message has tool calls or the request declares tools. Allow missing content in earlier turns and when any call ID carries DeepSeek’s `ET_` marker. | Separate native item contract | Separate native block contract |
| Tool references | Unique calls and later results | Function/custom calls uniquely match later outputs of the same type | Shared call/result validation |
| Native custom tools | No custom function equivalence | apply_patch only; string input; reject arbitrary grammar | No custom function equivalence |
| Unknown root controls | Pass through on the native wire; reject unmapped source controls before cross-protocol decoding | Same | Same |
| Unknown native input/content types | Reject declared control positions | Reject unknown input types and message content | Reject unknown block types |
| Completion-limit alias | Map max_completion_tokens to max_tokens; reject conflicting aliases | Shared codec | Shared codec |
| Business arguments and Schema | Opaque, never recursively clean | Same | Same |
| Native image detail | Preserve auto/low/high/original | Same, including tool outputs | Native source format |
| Native tool images | Preserve image_url arrays; scoped OpenAI/Responses/Messages codec emits image_url parts | Preserve input_image outputs; scoped encoder emits input_image | Preserve nested tool_result images; unsupported detail drops have minor facts |
| Instructions-only input | Responses source becomes a system message without invented user content | Accept instructions without synthesizing input | Reject when no actual message history can be represented |
| Adaptive source toggle | Reject: equivalent adaptive behavior is unproven | Same | Same; Patch cannot reintroduce it |
| Inline image file_data | Preserve native carrier; MIME from data URL, never filename; reject Files IDs/PDF | Scoped shared codec emits actual input_image | Scoped shared codec emits actual image blocks |
| Undeclared tool-output parts | Reject incompatible history | Native parts only; legacy image recipe is not a native input_image | Native text/image blocks only |
| Image URL boundary | HTTP URL up to documented 8192 characters, or registered inline image | Same | Same |

The user identity is caller supplied; the gateway never derives it from a key or
creates an administrator/user/tenant identity. Post-Patch validation rejects
reintroduced ignored controls and invalid identity values, without rewriting or API reselection.
Empty optional function parameter lists are preserved natively and materialized
as empty object parameter definitions when crossing contracts, with lossless facts.

Sources: [Chat API](https://api-docs.deepseek.com/api/create-chat-completion/),
[thinking](https://api-docs.deepseek.com/guides/thinking_mode/),
[Responses](https://api-docs.deepseek.com/guides/responses_api/),
[Messages](https://api-docs.deepseek.com/guides/anthropic_api/),
[vision](https://api-docs.deepseek.com/guides/vision/).
The Messages page timed out in direct browsing; its official indexed English and
Chinese compatibility tables were available. No authenticated calls were made.

This table records the task-5 request contract. The final public compatibility
matrix and response/usage contracts are delivered by their separately numbered tasks.
