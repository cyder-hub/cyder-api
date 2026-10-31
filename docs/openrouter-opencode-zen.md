# OpenRouter and OpenCode Zen channels

Current migration/recovery follows the [phase-three guide](database-refactor-phase3-upgrade.md). Historical channel increments below do not override the frozen step28/29 resets or step30 preservation boundary.

This guide describes the executable R10.4/R10.7 contracts for the `OPENROUTER`
and `OPENCODE_ZEN` Provider channels. Both are ordinary Cyder channels: the
administrator supplies one Provider credential, declares Models and operations,
and governs downstream access with issued API keys and the owning User's Group
rules for physical and Logical Models. The
generated [protocol compatibility matrix](protocol-compatibility.md) is the
machine-validated support inventory.

Repository tests exercise both channels through the real Cyder Router and
isolated mock upstreams. They do **not** call a paid or production upstream;
real-upstream verification is an operator activity and is not a release gate.

## Connection configuration

OpenRouter uses the default API root `https://openrouter.ai/api/v1`. OpenCode
Zen uses the default API root `https://opencode.ai/zen/v1`. An override, when
needed, replaces that root and includes its version segment. Both channels use
the configured API key: OpenRouter sends it as a Bearer credential on every
entry, while OpenCode Zen uses the carrier each entry requires — Bearer for
Chat Completions and Responses, `x-api-key` for Messages, and
`x-goog-api-key` for Gemini GenerateContent. Cyder never passes a downstream
key upstream, never puts a credential in a URL, and performs no account
discovery, OAuth setup, remote model discovery, or API-version probing.

OpenCode Zen is used **per instance**. One Provider instance owns one Zen
account/base URL and the Models declared under it; a second account is a second
instance with its own credential, Models, and generation policy. Because Zen
publishes every entry under one API root, a single-entry instance must keep that
entry enabled: the planner never dispatches a disabled entry and never
reselections another one, so a disabled or absent legal entry is refused before
any upstream call.

## API registry and selection

| Channel | API ID | Upstream path | Operations | Streaming |
| --- | --- | --- | --- | --- |
| OpenRouter | `chat_completions` | `/chat/completions` | Conversation | yes |
| OpenRouter | `responses` | `/responses` | Conversation | yes |
| OpenRouter | `messages` | `/messages` | Conversation | yes |
| OpenRouter | `images_generations` | `/images` | Image generation and edit | yes |
| OpenRouter | `embeddings` | `/embeddings` | Text embedding | no |
| OpenRouter | `rerank` | `/rerank` | Text rerank | no |
| OpenCode Zen | `chat_completions` | `/chat/completions` | Conversation | yes |
| OpenCode Zen | `responses` | `/responses` | Conversation | yes |
| OpenCode Zen | `messages` | `/messages` | Conversation | yes |
| OpenCode Zen | `generate_content` | `/models/{model}:generateContent` or `:streamGenerateContent?alt=sse` | Conversation | yes |

The table's paths are relative to the versioned API root. OpenRouter serves
generation and reference-image editing from one `/images` route; Cyder never
fabricates an upstream `/images/edits`. OpenCode Zen reuses the Gemini-shaped
request contract for Conversation only: it publishes no independent image or
Utility operation, and a Zen Model that declares image capability has no legal
entry and is refused with zero dispatches.

Every OpenRouter instance has an enabled default Conversation API and may
disable other Conversation APIs, but at least one remains enabled. The planner
first considers a legal same-wire API, then the instance default, then the
remaining compatible APIs by minimum conversion loss and the channel's fixed
priority: Chat Completions, Responses, then Messages. Selection and Patch
applicability are frozen before dispatch. Validation failure, an upstream
parameter rejection, or a stream failure never causes API reselection, retry,
fallback, or a second business dispatch. The Manager's manual check makes one
simple non-streaming call through the effective default; it does not probe other
versions or APIs.

## Typed options and enforced parameter support

OpenRouter is the only channel with a typed option set:

```json
{
  "channel_type": "OPENROUTER",
  "config": {
    "base_url_override": null,
    "use_proxy": false,
    "generation_api_policy": { "default_api": "chat_completions", "disabled_apis": [] },
    "options": { "enforce_parameter_support": true }
  }
}
```

A missing `options` object or a missing `enforce_parameter_support` normalizes
to `true`; an explicit `false` is preserved and stored as `false`. `null`, a
wrong type, an unknown sibling option, or this option on any other channel is
rejected. The Manager renders it as one switch with short help, only for
OpenRouter, and never shows a raw JSON editor.

While the option is on, a request that explicitly asks for a parameter the
target model does not declare support for is refused before dispatch even when a
Request Patch could rewrite it, and replacing or deleting the whole `provider`
object through a Patch does not bypass the final rule. While it is off, the
explicit `true`, explicit `false`, and absent states are each preserved and
forwarded. The policy applies to no other channel and to no Image, Embedding,
Rerank, or Zen entry, and it makes no claim about what a remote model actually
supports: when OpenRouter itself reports that no eligible provider can serve the
request, the platform error is returned and Cyder does not retry with the policy
disabled.

## Conversation semantics

OpenRouter keeps the tool, structured-output, reasoning, and image-input
semantics of its three entries. Signed or opaque reasoning data is carried as
delivered; it is never fabricated or converted into plain text, and a channel
never borrows another vendor's rules because a model brand looks similar.
OpenRouter Responses refuses an explicit `store: true` or a non-null
`previous_response_id` during normalization and keeps `store: false`; removing
a conversation reference is not treated as an equivalent request. Zen keeps the
existing stateless boundary.

Routing controls use the fields and shape each API declares, and a semantic
extension that moves between the three entries has an explicit mapping. Hosted
tools, plugins, presets, `models`/`fallbacks`, and any control that would change
the frozen target are validated on both the original request and the final
Patched body; a business tool argument with the same name does not trigger that
refusal. The upstream model identifier is administrator-declared and frozen as
written: platform presets and automatic model routing are not published as an
entry, while ordinary unknown concrete model identifiers remain legal.

OpenRouter returns usage by itself, so Cyder never forces
`stream_options.include_usage` or `usage.include` for it; a legal explicit value
is preserved. Normal SSE, usage-only frames, heartbeats, and error frames are
handled separately, and an HTTP 200 error body, a mid-stream error, or an
abnormal termination is never reported as success. Upstream `model` and
`provider` metadata never become Cyder target identity. Zen recognizes its
`choices: []` plus `cost` and `type: ping` plus `cost` metadata frames so they
cannot be mistaken for a new completion, an empty failure, or extra token
usage, and a cancelled stream is never drained to wait for them.

## Images and SVG

OpenRouter independent Images reuse the existing OpenAI-shaped
`/ai/openai/{version}/images/generations` and `/images/edits` surfaces. One
upstream `POST /images` JSON request carries each operation; `n` accepts 1—10
and is never split into several requests, and the platform may legitimately
return fewer results than requested. Generation carries no reference image.
Editing maps existing URL and data-URL references and locally encoded multipart
bytes into one ordered `input_references` array of at most 16 entries. Cyder
does not download a reference, upload a file to obtain an identifier, resolve a
remote `file_id`, or simulate a mask: an unrepresentable `mask`/`file_id`
request is refused before dispatch, and no request ever fetches a produced
image.

The published specification vocabulary — `size` as pixels or as a platform
tier, `resolution`, `aspect_ratio`, `quality`, `background`, `output_format`,
`output_compression`, `seed`, and declared `provider` routing parameters — is
validated by enum and range without clipping or snapping to a nearby value. A
pixel `size` conflicts with the tier vocabulary and travels alone. The final
body is re-validated after Patches, and a locally encoded multipart body is
checked against the same body budget. `response_format` may be absent or
`b64_json`; asking the gateway to mint a hosted URL is refused, and Cyder never
creates a hosted address.

Non-streaming responses keep each item's `b64_json` together with its real
`media_type`, including PNG, JPEG, WebP, and SVG. Re-serialization never drops
the MIME type, a payload without a MIME type is not labelled PNG by default, and
the requested `output_format` is not treated as proof of the delivered format.
SVG with an explicit MIME type is carried as Base64-encoded UTF-8 bytes with
encoding and size validation: Cyder does not parse the XML, expand entities,
fetch referenced resources, sanitize and rewrite the body, or build a preview.
SVG is not added to the shared Gemini or Anthropic image-input allow-list, and a
downstream surface that cannot express SVG either refuses before dispatch or,
when the format only becomes known after delivery, records the executed
delivery failure and the observed usage.

Streaming recognizes partial, completed, error, and terminal frames, and the
format travels with the projection. Previews never count as final output;
deduplication uses stable output identifiers and the terminal set, so a replayed
terminal event is not billed twice while two identical payloads in the same
terminal array remain two outputs. When `stream: true` is answered by one valid
JSON body, that single response is converted into the existing terminal Images
SSE inside the non-streaming body limits without inventing previews and without
a new dispatch; the upstream Artifact keeps the original JSON and the downstream
Artifact keeps the delivered SSE. Image and token counts are applied exactly
once.

OpenRouter Chat native image output uses the platform's own carriers —
`modalities` on the request and `message.images`/`delta.images` on the response.
It never opens independent Images implicitly and never reuses the hosted image
tool's second billing component: the delivered images stay on the main
component and are counted per image like a native Gemini image. A request whose
images cannot be carried by the selected downstream entry is refused during
planning instead of silently dropping them or falling back to another protocol.
Responses and Messages do not fabricate an equivalent native image output.
Embedding, Rerank, CountTokens-style metadata, and the independent Images
operation remain separate from this capability. A model's declared operation set
and its Billing Profile decide whether either path is available.

## Utility boundaries

OpenRouter Embedding accepts a string, an array of strings, an array of token
IDs, and a batch of token arrays, and preserves legal `dimensions`,
`float`/`base64` encoding, and `input_type`. Multimodal objects, heterogeneous
arrays, invalid integers, and `stream` are refused. The response is checked for
item count, index, and encoding, and a response that reports both a total and a
prompt token count is not billed twice.

OpenRouter Rerank accepts a text query, text documents, and the declared
`top_n`/`return_documents` controls, and validates result indices, relevance
scores, and document correspondence without inferring a model. `search_units`
is not a token: the original response is preserved verbatim, no SearchUnit meter
is added, and only trustworthy tokens are rated — otherwise the quantity stays
unknown. Neither utility has a per-model API switch.

## Usage, cost, and platform boundaries

Each dispatched operation produces at most one native Evidence V24 graph (V22/V23 decoding is confined to step31 conversion and frozen source verification).
Usage is normalized per channel/API contract by an explicitly named producer
profile: chat cache reads/writes, reasoning tokens, and text/image tokens keep
their containment and ownership, wire totals cross-check known components
instead of being added twice, and a missing, invalid, or conflicting value stays
unknown rather than becoming zero. Cumulative and incremental streams are merged
separately, and only a trustworthy terminal state is marked complete.

Image totals reuse ImageResult/Usage V2 and count actual final images; size,
quality, and resolution tiers keep their source marker and the `openrouter`
namespace. A request specification only feeds existing dispatch-time price
admission and never becomes a settlement measurement. An SVG without a
trustworthy pixel specification keeps `UnknownSpec`; `viewBox`, CSS, or the
requested `size` are never guessed, and no format price dimension is added.

Cyder rates only its normalized Usage with the Model's internal Rate Card, then
applies the current Pricing V5 and atomic native wallet settlement contracts. OpenRouter
`cost`/`cost_details` and Zen's `cost` string are upstream prose: they never
influence internal amounts, are never converted into output usage or failure,
and never prove that no other charge exists. Missing usage, errors,
cancellation, partial delivery, exceeded limits, and an upstream success with a
downstream delivery failure each keep their own facts. Cyder's single upstream
HTTP dispatch says nothing about retry, routing, execution count, or billing
inside the OpenRouter or OpenCode Zen platform.

## Upgrade and operational boundary

The current paired SQLite/PostgreSQL migration chain is R10.1 base, R10.3,
R10.2, `20260920100000` for R10.6/R10.8, `20260921090000` for
R10.4/R10.7, `20260921100000` for missing model FREE profiles, then
`20260921110000` for request-channel snapshot invariants. New databases run the full chain; existing databases must be
stopped, backed up, and upgraded in place through all pending migrations inside
the startup transaction. Do not replace an existing deployment with an empty
database or manually edit registrations. Manager authentication, API keys and
governance, Provider credentials, Models/Logical/Patches, pricing, FX, Credit,
and the current R10.2 business facts are preserved by the new increment, which
also keeps the earlier R10.6/R10.8 rows. Validate configuration before restart
and exercise an existing Manager login and API key after migration. The current
Catalog cache prefix is `r10407:`; `r10608:` and the earlier prefixes are retired
and never read as a fallback.

Provider Config remains V2. New execution freezes Rules V5; Rules V4 and the
earlier definitions stay frozen as historical registries, so V1—V4 identities
are read with their recorded version and the two new channels are refused under
them. There is no down migration: after the upgrade, an older binary cannot read
the new channels, and a rollback uses the pre-upgrade backup with its matching
binary. Portable import/export remains closed until R10.10, so database backup
and the normal retained-data migration chain are the only current upgrade path.

Useful repository checks are:

```bash
rtk cargo run --locked -p cyder-api --bin compatibility_matrix -- --check
rtk cargo test --locked -p cyder-api proxy::channel_extension_regression
rtk cargo test --locked -p cyder-api proxy::direct_execution_regression
rtk cargo test --locked -p cyder-domain
rtk cargo test --locked -p cyder-database
```

Production cutover, real-provider credentials, paid requests, provider account
management, live pricing, the platform's internal routing count, and its
billing behavior remain outside this repository's automated acceptance scope.
