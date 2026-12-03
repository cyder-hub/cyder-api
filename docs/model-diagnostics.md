# Model diagnostics

Model diagnostics are bounded compatibility checks initiated by admin or manager against saved Providers, Models, upstream credentials and Channel APIs. Each dispatched request saves usage and applicable cost. New diagnostics record wallet settlement as `NOT_REQUIRED`.

The plan, execute and saved Provider check endpoints use the shared Manager Access Bearer middleware. Clients send `Authorization: Bearer <access-token>` and JSON. The browser UI calls the API from the same origin. The separate [Manager Auth browser boundary](web-security-client-identity.md#browser-auth-boundary) protects authentication and Cookie-consuming commands.

## Management identity and saved targets

The live admin or manager User is the recorded initiator. Management permission and the saved upstream target govern execution. A downstream API Key, consumer Group grant and funds are unnecessary. Consumer rate limits, concurrency leases and personal sensitive-content policy do not apply. The diagnostic case still needs an enabled, compatible saved target and uses its actual upstream credential. See the [fixed permission matrix](user-foundation.md#fixed-browser-identities-and-permissions).

## Quick and bulk checks

The Provider editor and Model library expose a quick-check icon on every saved model row. The Provider editor also exposes one on each credential row and a bulk action above each list. Clicking a quick-check icon runs the check immediately when all inputs are determined. Hovering shows the current state and result; an input dialog appears only when a reference or host model must be chosen. Bulk checks retain confirmation.

- Model quick checks select the first applicable operation in this order: Conversation, Embedding, Rerank, CountTokens, ImageGeneration, ImageEdit, HostedImageTool.
- Credential quick checks require one enabled reference model; a sole candidate is selected automatically, while multiple candidates require an explicit choice.
- Bulk model checks skip disabled or inapplicable models. Bulk credential checks skip disabled or incompatible credentials.
- A HostedImageTool case requires an enabled same-Provider host with Conversation and ConversationImageOutput.

PREVIEW is read-only and shows the saved targets, maximum request count, involved image count and exclusions. PREPARE freezes one upstream credential choice for the batch and returns an opaque execution proof for every executable case. A proof is valid for at most 15 minutes and binds the initiator, case, preview fingerprint, saved versions and upstream credential. Changes to the bound target or credential make the plan stale.

## Advanced checks

Choose **More → Advanced diagnostic** on a saved model in the Provider editor or Model library. The configuration page selects one upstream credential and cases under each compatible ChannelDefinition API (including APIs disabled by normal generation policy). APIs and cases are shown only when the model declares the matching capability and the API implements the matching operation; streaming cases also require API streaming support. The request uses `api_case_selections` to preserve those exact API/case pairs instead of expanding the selected APIs and cases into a cross product. The compact PREVIEW groups every planned case by API and shows its request/image budget and any exclusion. Conversation defaults to four cases and at most six requests per API; selecting every conversation case is at most ten requests per API. Image, multi-turn, vision, reasoning, conversation-image, and hosted-tool cases are opt-in. A pure image model therefore starts with no selected cases.

The result page groups cases by API. Each row reports transport status, assertion outcome, input/output Token observations, elapsed time, exact costs by currency, Evidence persistence, incomplete or unknown cost counts, and links to the Request Record. `billing_confirmed=true` means every request receipt was inserted or was already persisted. A failed or unavailable receipt makes the case fail with unconfirmed Evidence. Hosted image execution may price both the host and its actual tool within one upstream request.

The conversation probe uses a bounded native output control where the
selected API defines one. xAI Chat's `max_tokens` limits visible output,
whereas xAI Responses' `max_output_tokens` includes reasoning; a budget is
not carried across those meanings. Text, vision, multi-turn, and tool probes
retain the model's default thinking behavior; the explicit reasoning probe uses channel-specific
controls. Tool probes use the prompt to ask for exactly one `diagnostic_add`
call with `left=2` and `right=3`, without forced `tool_choice` or Gemini `ANY`.
They assert the returned call count, name, and arguments before returning the
tool result. Both steps retain tool definitions, and the second step carries
the complete native assistant history. Output-limit truncation is reported
separately from a missing call or answer. Prepared credentials bind the current
case and preview fingerprint; stale selections are rejected.

xAI and New API use saved Provider roots, bound upstream credentials,
three execution permits, receipts and the common cancellation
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

Returning to configuration keeps the current choices. **Run again** creates a new PREVIEW/PREPARE plan, a new upstream call for each dispatched step and new Request IDs.

## Result interpretation

Quick and advanced diagnostics use the same result fields. A received receipt can describe a successful upstream response with a failed assertion or failed persistence. The UI marks upstream dispatch `UNKNOWN` because it has no separate upstream-dispatch receipt.

Each dispatched step freezes committed effective FX and evaluates the primary model and each actual tool independently. `COST_ONLY` and `WALLET_AND_COST` owners with an effective Rate Card contribute known costs, including priced zero. Cost-disabled owners and owners known to lack an effective card are exempt. A lookup failure, missing usage or positive unpriced quantity can leave cost incomplete. Missing trustworthy FX blocks dispatch. Wallet settlement for new diagnostics is `NOT_REQUIRED` and all W amounts are zero. The upstream Provider may still account for the actual call on its own side. See [cost and FX](request-cost-usd.md).

The UI groups known amounts from committed receipts by currency and counts each incomplete or unknown request once. An entirely exempt request is `NOT_BILLABLE`. A confirmed non-dispatch is `NOT_APPLICABLE`. A missing receipt or failed write leaves cost uncertain. A known subtotal can accompany incomplete pricing, even with persistence confirmed.

## Concurrency, cancellation, and persistence

All diagnostics in one Provider page share three frontend execution slots. AppState also has a fixed three-permit diagnostic semaphore; a fourth simultaneous case fails immediately as `MODEL_DIAGNOSTIC_BUSY`. Plans, proofs, queue, results and assertions are not stored in database, Redis, localStorage or sessionStorage, queued on the server, polled, or recovered after navigation/restart.

Interrupting a group stops future dispatch and aborts its active HTTP requests. Closing a running advanced Dialog, pressing Escape, clicking its overlay or leaving the route asks for confirmation. Refresh or browser close uses the native unload boundary. An execution connection error stops the remaining queue and cancels other in-flight calls. The advanced result retains received amounts and marks costs unknown for started calls without a receipt. Accepted upstream work may continue after cancellation. Evidence finalization retains ownership, and management Request Records remain the durable source for saved usage and cost.

## Evidence and troubleshooting

Every dispatched formal step has one normal request evidence graph. The root source `ADMIN_DIAGNOSTIC` permits management filtering. Management displays the verified initiator for new diagnostics. Historical rows show the recorded consumer, associated Key name, saved credential mask, original costs and posted debits. The recorded consumer identifies the account used for the historical call. Personal request records and statistics include only `STANDARD`. The personal wallet ledger retains any actual historical diagnostic debit without a linked request ID.

Use the failure code and linked Request Record to distinguish target or plan staleness, upstream transport or application failure, semantic assertion failure, cancellation and Evidence persistence uncertainty. A successful upstream request keeps its successful request status and applicable saved cost even when the diagnostic assertion fails.

Request failures in diagnostics also identify the step and execution stage.
Upstream failures include the HTTP status and a bounded provider error message;
local final-request validation retains its static field path and reason.

The `POST /api/admin/provider/{id}/check` route delegates saved-object inputs to the formal path. The `draft_channel` input runs a temporary connection probe for unsaved configuration. Diagnostics and Provider checks create request evidence as applicable and do not create management operation audit records.

See [Deployment](deployment.md) for installation and storage requirements.
