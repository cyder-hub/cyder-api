# CLIProxyAPI and SiliconFlow channels

This guide describes the current contracts for the
`CLIPROXYAPI` and `SILICONFLOW` Provider channels. Both are ordinary Cyder
channels: the administrator supplies one Provider credential, declares Models
and operations, and governs downstream access with issued API keys and Logical
Model ACLs. The generated [protocol compatibility matrix](protocol-compatibility.md)
is the machine-validated support inventory.

Repository tests exercise both channels through the real Cyder Router and
isolated mock upstreams. They do **not** call a paid or production upstream;
real-upstream verification is an operator activity and is not a release gate.
The OpenRouter and OpenCode Zen channels are documented separately in
[OpenRouter and OpenCode Zen](openrouter-opencode-zen.md).

## Connection configuration

CLIProxyAPI uses a required **deployment root**, not an API root. Enter the URL
at which CLIProxyAPI itself is deployed, for example:

- `http://127.0.0.1:8317`
- `https://gateway.example/cli`

Do not append `/v1` or `/v1beta`. Cyder appends the version and operation path
for the selected API. SiliconFlow uses the default API root
`https://api.siliconflow.cn/v1`; an override, when needed, is an API root and
therefore includes its version segment. Both channels use the configured API
key as a Bearer credential and honor the Provider's existing outbound-proxy
setting. Cyder does not perform account discovery, OAuth setup, API-version probing. Saved model discovery uses the current code-owned capability and explicit administrator action; see [model management](model-management.md).

## API registry and selection

| Channel | API ID | Upstream path | Operations | Streaming |
| --- | --- | --- | --- | --- |
| CLIProxyAPI | `chat_completions` | `/v1/chat/completions` | Conversation | yes |
| CLIProxyAPI | `responses` | `/v1/responses` | Conversation | yes |
| CLIProxyAPI | `messages` | `/v1/messages` | Conversation | yes |
| CLIProxyAPI | `generate_content` | `/v1beta/models/{model}:generateContent` or `:streamGenerateContent` | Conversation | yes |
| CLIProxyAPI | `images_generations` | `/v1/images/generations` | Image generation | yes |
| CLIProxyAPI | `images_edits` | `/v1/images/edits` | Image edit | yes |
| SiliconFlow | `chat_completions` | `/chat/completions` | Conversation | yes |
| SiliconFlow | `messages` | `/messages` | Conversation | yes |
| SiliconFlow | `images_generations` | `/images/generations` | Image generation and edit | no |
| SiliconFlow | `embeddings` | `/embeddings` | Text embedding | no |
| SiliconFlow | `rerank` | `/rerank` | Text rerank | no |

The table's SiliconFlow paths are relative to its versioned API root. Every
Provider instance has an enabled default Conversation API and may disable other
Conversation APIs, but at least one remains enabled. For a request, the planner
first considers a legal same-wire API, then the instance default, then the
remaining compatible APIs by minimum conversion loss and the channel's fixed
priority. CLIProxyAPI's priority is Chat Completions, Responses, Messages, then
Gemini GenerateContent; SiliconFlow's is Chat Completions, then Messages.
Selection and Patch applicability are frozen before dispatch. Validation or
upstream failure never causes API reselection, retry, fallback, or a second
business dispatch. The Manager's manual check makes one simple non-streaming
call through the effective default; it does not probe other versions or APIs.

## Images

CLIProxyAPI supports independent generation and editing through its native
OpenAI-shaped JSON/multipart endpoints. Legal `n` is preserved in one upstream
HTTP request. JSON edits use ordered `images[].image_url` references and
`mask.image_url`; multipart uses `image`/`image[]` and `mask` file parts. URL
and data-URL references are forwarded without remote fetching, while local
multipart bytes are encoded locally. Remote `file_id` references are rejected.
Known bounded extensions such as `seed`, `negative_prompt`,
`num_inference_steps`, and `guidance_scale`/`cfg` are validated after the final
Patch. Responses retain their actual URL, data URL, or `b64_json` carrier, and
only valid final images count; previews do not.

CLIProxyAPI also supports Gemini-native conversation image output and Responses
image-tool events. Native model and tool-model identities remain separate for
ACL, Usage, pricing, and Evidence. A conversation capability never grants the
independent Images operations implicitly.

SiliconFlow generation and edit share `/images/generations` and are synchronous
JSON operations. `n` must be omitted or equal to `1`; `batch_size`, `stream`,
`b64_json`, mask, and remote `file_id` are rejected before dispatch. Editing
accepts one to three ordered references, mapped to `image`, `image2`, and
`image3`; URLs and data URLs remain unchanged, and multipart bytes become local
data URLs. `size` maps to `image_size`. The platform controls `seed`,
`negative_prompt`, `num_inference_steps`, and `guidance_scale`/`cfg` are bounded
and conflict checked. `response_format` may be omitted or be `url`, is not sent
upstream, and constrains delivery to the upstream `images[].url`. Cyder neither
downloads that URL nor extends its lifetime. Missing upstream `created` is
represented by the captured gateway receive time, not a fabricated supplier
generation time.

## Usage, cost, and platform boundaries

Each dispatched operation produces at most one immutable native request/financial graph.
Usage is normalized per channel/API contract: wire totals cross-check known
components instead of being added twice, valid final images determine image
count, and absent or ambiguous quantities remain unknown. SiliconFlow rerank's
token metadata is distinct from platform billed-unit or search-unit metadata.
CLIProxyAPI deployment accounting and SiliconFlow platform totals are not
Cyder pricing authorities.

Cyder rates only its normalized Usage with the Model's internal Rate Card,
then applies the current pricing and atomic native wallet settlement contracts.
Unknown quantity, image specification, price, or FX stays unknown—it is never
treated as free or filled with zero. Cyder's single upstream HTTP dispatch also
says nothing about retry, routing, execution count, or billing inside a
CLIProxyAPI deployment or the SiliconFlow platform.

## Configuration, evidence and verification

Provider configuration is current strict Source JSON, with real immutable business versions but no configuration/rules format discriminator. Source/API/capability selection and the applied Patch plan are frozen before dispatch. Price/FX/adjustment references and saved primary/tool money remain authoritative; current Provider state never rewrites those facts. Supported JSON image Patch groups include the Source-specific background controls, while multipart BODY Patch is rejected explicitly.

Use the [current protocol matrix](protocol-compatibility.md), [native proxy/DB verification targets](backend-architecture.md#verification) and [deployment](deployment.md). Tests use synthetic current-base fixtures and controlled local upstreams; they do not prove production credentials, paid-model support, platform billing or internal upstream retry/routing. A new installation starts with independent empty database, object, cache and log locations. Later releases apply pending migrations to the installed database.
