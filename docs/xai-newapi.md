# xAI and New API channels

Cyder exposes xAI (`XAI`) and New API (`NEW_API`) as Provider channel types. Callers still use the four public gateway families: `/ai/openai`, `/ai/responses`, `/ai/anthropic`, and `/ai/gemini`. The channel selects one saved upstream target; it adds no public route, retry path, or platform billing authority. The [generated compatibility matrix](protocol-compatibility.md) lists each API and its tested support.

## Configure a Provider

Create a Provider, add a non-empty API-key credential, and create Models with the exact upstream model names and capabilities you intend to expose. API Keys still govern downstream access. Both channels use a Bearer credential upstream.

| Channel | Address field | APIs |
| --- | --- | --- |
| `XAI` | Known API root; defaults to `https://api.x.ai/v1`. An override is optional. | Responses (default), Chat Completions, Images generations, Images edits. |
| `NEW_API` | Required deployment root. Include any reverse-proxy prefix; omit trailing `/v1` or `/v1beta`. | Chat Completions (default), Responses, Messages, Gemini generateContent, Images generations/edits, Embeddings, Rerank. |

The Manager editor shows the code-owned API list and validates a selected default, disabled APIs, and the address before saving. Switching channel types keeps each type's unsaved draft separately; preview a saved Provider's channel change before saving. Existing Models, credentials, and Request Patches remain stored. A Patch whose request contract is unsupported by the new channel becomes inapplicable and does not execute. The generic Provider balance query remains an optional separate configuration; it does not set Rate Card prices or read platform charges.

## Conversation and image behavior

xAI Chat and Responses use their own request controls. Chat `max_tokens` limits visible output; Responses `max_output_tokens` covers total output. A budget from another downstream wire is rejected when its meaning cannot be preserved. Hosted search, asynchronous/background requests, remote continuation IDs, unsupported tool controls, and explicit xAI image-tool `model` fields are rejected before dispatch. There is one upstream business dispatch per accepted gateway request.

xAI independent Images generation and edits use synchronous JSON upstream. Multipart edit input is validated and converted to local Data URLs without fetching remote images. Image streaming is not advertised for these two APIs. xAI Responses can use a hosted `image_generation` tool. Configure an enabled same-Provider Model with `HOSTED_IMAGE_TOOL`, bind it as the host Model's default image tool, and authorize its physical Provider/Model through the caller's User Groups. Cyder freezes this **local permission and Rate Card identity**, then sends the host model and the tool type/action without a tool model name. xAI chooses the actual tool model; its identity is unknown unless xAI reports it. Final image bytes, rather than progress events, establish produced images.

New API Images generation/edits accept the supported JSON or multipart fields and can return native Images SSE. Preview events are not final output; repeated terminal events count once. New API Responses uses the existing local or explicit hosted-image-tool binding and the caller's User Group model authorization. New API Gemini can deliver native `inlineData` images, including SSE. New API Chat can deliver its native `message.images` carrier for non-streaming OpenAI downstream requests with image-output intent. Streaming Chat image output and image output on a downstream wire without a defined projection are rejected before dispatch. Messages does not declare image-output capability. Cyder validates returned image media and does not fetch returned URLs.

## Usage, cost, and records

Rate Cards and User wallets are Cyder-owned. xAI/New API `cost`, `cost_in_usd_ticks`, `cost_in_nano_usd`, quota values, and similar platform amounts never become Usage, a Rate Card price, a CostFact, or a Credit debit. Configure local prices for the relevant billing scenes. Text host and hosted image tool have separate usage/cost components. A known zero call is distinct from missing terminal usage; missing values remain unknown rather than zero.

Image prices use the actual final image count and only confirmed specifications. A requested size, resolution, or quality is recorded as `REQUEST_DECLARED` and is not presented as confirmed output. When a required actual specification is unavailable, rating stays `UNKNOWN_SPEC`; a flat price can still rate a known final image count. Request Records show the source of image specifications and explain that a hosted-tool component identifies the locally authorized Model and Rate Card, not necessarily the model run by the upstream platform. Four-stage Artifacts and current native V24/saved usage/Pricing V5 facts remain in the ordinary gateway evidence path.

## Formal diagnostics and retained upgrades

Saved xAI/New API Models use the existing formal Model diagnostics under Manager. Quick checks follow the Provider's saved default generation API. Advanced checks show applicable cases per API; an API disabled for normal generation can still be selected deliberately for a diagnostic. PREVIEW is read-only; PREPARE binds template V3, the real consumer API Key, selected Provider credential, and saved object versions. Executions use the normal governance, Evidence, Rate Card, and Credit path, with the fixed three-case concurrency limit and ordinary cancellation/receipt behavior. xAI image probes do not invent size or a tool model. V1/V2 diagnostic contexts retain their historical interpretation; old prepared credentials cannot execute as V3.

The historical paired SQLite/PostgreSQL channel migration kept Manager sessions and credentials, issued API Keys/ACL, Provider/Model/Logical/Patch, pricing and credit data, Request facts and Artifacts, and diagnostic settings/context. Later User foundation migration gave every retained Key a User owner and wallet; RPM/concurrency moved to User, and Key request/token quotas were retired. Current step 19 adds User Group authorization and the Key-count policy without converting historical Key ACL rows. Restart on the selected configuration after an upgrade; there is no legacy channel compatibility mode.

Tests use synthetic fixtures, loopback upstreams, isolated database/Redis instances, and a local Chrome browser. They do not establish reachability, credential validity, pricing accuracy, or behavior of a live xAI account or New API deployment.
