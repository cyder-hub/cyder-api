# Model diagnostics

Model diagnostics are admin- or manager-initiated, formally billed gateway calls against saved Provider, Model, upstream credential, and Channel API objects. They are intended for bounded compatibility checks, not load testing or model evaluation.

The settings, plan, and execute endpoints use the shared Manager Access Bearer authentication middleware. Clients send `Authorization: Bearer <access-token>` and JSON for mutations; a session Cookie alone cannot authorize diagnostics. These business endpoints do not require `X-Cyder-Auth`, `Origin`, or `Sec-Fetch-Site`. The browser UI uses the same-origin Manager API, which does not allow cross-origin CORS access. The separate [Manager Auth browser boundary](web-security-client-identity.md#browser-auth-boundary) continues to protect authentication and Cookie-consuming commands.

## Configure the consumer identity

Only admin can change the diagnostic identity. Open **Settings → Model diagnostics** and select one real API Key by its name and saved `key_mask`. The plaintext key never reaches the browser. Saving uses optimistic revision control; a conflict reloads the current revision and requires an explicit second save.

The selected API Key identifies the downstream credential and its owning User. It is distinct from the Provider credential used to authenticate to the upstream. Every dispatched step rechecks the frozen consumer Key and User, including Key enabled/expiry, the User's current Group authorization for the physical Provider/Model and any Logical name, User enabled state, shared RPM/concurrency, Model accounting mode, and User wallet balance admission. Cyder does not create credit, switch to another Key mid-case, or bypass governance. An unavailable setting prevents new formal diagnostics but does not prevent gateway startup.

Manager can read the current saved identity and availability, and execute
PREVIEW/PREPARE cases with that same admin-selected Key. Its settings page
loads no general User detail or User/Key options, offers no consumer selector,
and cannot save a replacement. Management authority grants no diagnostic
wallet, model access or admission bypass. A separate ordinary User cannot
enter the diagnostic management API. See the
[fixed permission matrix](user-foundation.md#fixed-browser-identities-and-permissions).

## Quick and bulk checks

The Provider editor and Model library expose a quick-check icon on every saved model row. The Provider editor also exposes one on each credential row and a bulk action above each list. Clicking a quick-check icon runs the check immediately when all inputs are determined. Hovering shows the current state and result; an input dialog appears only when a reference or host model must be chosen. Bulk checks retain confirmation.

- Model quick checks select the first applicable operation in this order: Conversation, Embedding, Rerank, CountTokens, ImageGeneration, ImageEdit, HostedImageTool.
- Credential quick checks require one enabled reference model; a sole candidate is selected automatically, while multiple candidates require an explicit choice.
- Bulk model checks skip disabled or inapplicable models. Bulk credential checks skip disabled or incompatible credentials.
- A HostedImageTool case requires an enabled same-Provider host with Conversation and ConversationImageOutput.

PREVIEW is read-only and shows the maximum request count, involved image count, consumer identity, and exclusions. PREPARE freezes one upstream credential choice for the batch and returns a new opaque credential for every executable case. A changed saved version makes the plan stale; Cyder never silently substitutes a target.

## Advanced checks

Choose **More → Advanced diagnostic** on a saved model in the Provider editor or Model library. The configuration page selects one upstream credential and cases under each compatible ChannelDefinition API (including APIs disabled by normal generation policy). APIs and cases are shown only when the model declares the matching capability and the API implements the matching operation; streaming cases also require API streaming support. The request uses `api_case_selections` to preserve those exact API/case pairs instead of expanding the selected APIs and cases into a cross product. The compact PREVIEW groups every planned case by API and shows its request/image budget and any exclusion. Conversation defaults to four cases and at most six requests per API; selecting every conversation case is at most ten requests per API. Image, multi-turn, vision, reasoning, conversation-image, and hosted-tool cases are opt-in. A pure image model therefore starts with no selected cases.

The result page groups cases by API. Each row reports the diagnostic assertion separately from the underlying request transport status, input/output Token observations, case elapsed time, exact currency+pico costs, Evidence persistence status, billing confirmation, incomplete/unknown cost counts, and links to the ordinary Request Record. `billing_confirmed=true` means every request receipt was inserted or already persisted; a failed or unavailable receipt makes the case fail and keeps billing unconfirmed. Hosted image execution may contain both host and tool billing components but is still one upstream request. Different currencies remain separate.

Conversation template V3 uses a bounded native output control where the
selected API defines one. xAI Chat's `max_tokens` limits visible output,
whereas xAI Responses' `max_output_tokens` includes reasoning; a budget is
not carried across those meanings. Text, vision, multi-turn, and tool probes
retain the model's default thinking behavior; the explicit reasoning probe uses channel-specific
controls. Tool probes use the prompt to ask for exactly one `diagnostic_add`
call with `left=2` and `right=3`, without forced `tool_choice` or Gemini `ANY`.
They assert the returned call count, name, and arguments before returning the
tool result. Both steps retain tool definitions, and the second step carries
the complete native assistant history. Output-limit truncation is reported
separately from a missing call or answer. V1/V2 contexts retain
their historical template meaning only in frozen Source verification; Current31 does not retain old diagnostic context rows. A PREPARE credential signed for an older template is rejected under V3.

xAI and New API use saved Provider roots and the same consumer API Key,
upstream credential, three execution permits, receipts, and cancellation
path. New API exposes the applicable Chat, Responses, Messages, Gemini,
Images, Embedding, and Rerank cases. Native New API Chat image output is a
non-streaming case; xAI hosted-image diagnostics use the host's saved default
tool binding and never send a tool model name. Independent xAI Images probes
do not request an unproven size or quality. See [xAI and New API](xai-newapi.md).

DeepSeek Responses history preserves native output items, including plain
`reasoning_text`, `summary`, `encrypted_content`, and message metadata. DeepSeek
documents that it consumes plain reasoning content and does not support the
summary/encrypted-content semantics; those fields alone do not make a native
round trip invalid. This does not establish opaque-history portability to
another API. See the [official compatibility table](https://api-docs.deepseek.com/guides/responses_api/).

Returning to configuration keeps the current choices. **Run again** always creates a new PREVIEW/PREPARE plan, new Request IDs, and new charges. No prompt editor, arbitrary request body, file upload, structured-output probe, retry, or automatic credential/API fallback exists.

## Result interpretation

Quick and advanced results share independent fields for browser queue/execution state, received execution receipt, request outcome, assertion outcome, Evidence persistence, billing confirmation and exact costs. A received receipt can describe a successful request with a failed assertion or failed persistence. Missing facts stay UNKNOWN. The current execution DTO does not carry a separate upstream-dispatch receipt, so the UI always marks that fact UNKNOWN rather than inferring it from browser state or HTTP status.

Interrupting or losing the connection leaves the receipt and cost uncertain when no receipt was received; it does not prove that upstream work stopped or that no charge occurred. Ordinary Request Record links remain the durable troubleshooting entry. No new diagnostic cases, probes, default selections, concurrency, persistent queue or billing path are added.

## Concurrency, cancellation, and persistence

All diagnostics in one Provider page share three frontend execution slots. AppState also has a fixed three-permit diagnostic semaphore; a fourth simultaneous case fails immediately as `MODEL_DIAGNOSTIC_BUSY`. Plans, proofs, queue, results and assertions are not stored in database, Redis, localStorage or sessionStorage, queued on the server, polled, or recovered after navigation/restart.

Interrupting a group stops future dispatch and aborts its active HTTP requests. Closing a running advanced Dialog, pressing Escape, clicking its overlay, or leaving the route asks for confirmation; refresh/browser close uses the native unload boundary. Closing the parameter preview when a run starts does not cancel execution. An execution connection error stops the remaining queue and cancels other in-flight calls. A cancellation cannot undo upstream work already accepted. Existing Evidence finalization continues independently, so any usage and charges that occurred remain visible in Request Records. Network uncertainty, busy responses, upstream errors, and governance failures are never automatically retried.

The displayed total is the exact sum of completion receipts grouped by currency. If usage, rating, settlement, cancellation, or receipt persistence is incomplete, the UI displays the known amount plus the number of unknown/incomplete requests and marks billing Evidence unconfirmed; it never turns unknown cost into zero or reports a Writer failure as a successful case.
An omitted per-request price is optional. A usage selector observed with a known quantity of zero also needs no price; for example, a text-only probe with zero reference images does not become incomplete because the Rate Card has no reference-image price. A positive unpriced quantity still makes the cost incomplete.

## Evidence and troubleshooting

Every dispatched formal step has one normal native Evidence V24 graph, saved usage/pricing facts, applicable cost and settlement result. The root source `ADMIN_DIAGNOSTIC` permits request filtering. Plans, templates/case selections, proofs, queue, progress, assertions and results stay in frontend/backend memory, including when ordinary runtime governance uses Redis. They are not stored in database, Redis or browser persistence. There is no persistent diagnostic report/context table or recovery handle. Normal request links, safe two-sided transform events, usage, cost, credit and runtime evidence remain available without high-cardinality Prometheus labels.

Use the failure code and linked Request Record to distinguish target/plan staleness, consumer governance rejection, upstream transport/application failure, semantic assertion failure, cancellation, and Evidence persistence uncertainty. A successful upstream request whose diagnostic assertion fails remains a successful RequestRecord and is still charged according to its facts.

Request failures in diagnostics also identify the step and execution stage.
Upstream failures include the HTTP status and a bounded provider error message;
local final-request validation retains its static field path and reason.

The legacy `POST /api/admin/provider/{id}/check` route has two intentionally different modes: saved-object input delegates to this formal path; `draft_channel` input remains a temporary, non-wallet connection probe for unsaved configuration.

## Current settings and upgrade boundary

Prepared execution credentials bind the selected Key Root revision and current
preview fingerprint for at most 15 minutes; no Key metadata-version identity is
restored. The sole persistent selection is `system_setting` key
`diagnostic.consumer_key_id`, a positive Key ID or null with normal revision CAS.
Frozen step30 initializes null/revision0; step31 preserves that selection rather than inheriting the removed settings
row. Admin must explicitly reselect; this does not modify the Key. Manager can
read and execute but cannot select a different consumer.

Formal diagnostics and Provider checks create no management operation record.
Changing the selected Key is a selected management mutation and attempts one
best-effort result after the business result; its logging cannot block dispatch,
change a committed setting or gate Evidence persistence. Current Key/User
lifecycle, permissions, governance and wallet checks remain authoritative.

See [phase-three upgrade/recovery](database-refactor-phase3-upgrade.md).
Historical steps 28/29 retain their separate request/financial resets; Source 29
requests, money, enabled plans and sessions survive step 30. Old V22 JSON may
mention diagnostics while its initialized root source is STANDARD; it is not
rewritten or presented as a persisted diagnostic report.
