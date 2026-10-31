# User console, model access and Key capacity

Cyder has one immutable admin and fixed manager/user identities. All three
sign in to `/app/account` and use
six personal pages: **Account overview** (`/app/account`), **Request records**
(`/app/account/records`), **Usage analysis** (`/app/account/statistics`),
**Channels and models** (`/app/account/models`),
**API Keys** (`/app/account/keys`), and **Sensitive content**
(`/app/account/sensitive-content`). Their profile/password page is
`/app/account/profile`. These pages and `/api/me/*` bind to the current browser
session; a caller cannot select another User. Admin and manager enter
`/app/admin` and use only their fixed permitted `/api/admin/*` operations.
Account/role/other-User TOTP, wallet/plan/limit/Key governance, Key policy and
diagnostic selection remain admin-only. See the
[permission matrix and TOTP/session rules](user-foundation.md#fixed-browser-identities-and-permissions).
Downstream `/ai/*` calls use an issued API Key, never the browser token.

## Model access

Admin and manager create User Groups, edit their Provider, physical Model
and Logical Model rules, and assign memberships to Users. Only enabled,
non-deleted Groups contribute. For each authorization layer, any matching
explicit `DENY` wins; otherwise any matching explicit `ALLOW` wins; otherwise
an active Group's `ALLOW` default grants access; otherwise access is denied.
Rule order does not matter. Provider and physical Model matches share one
physical decision. A direct name requires that physical decision and the
physical Model's direct-access flag. A Logical name, including a derived
suffix, requires its own explicit or effective default `ALLOW`. It passes
through a target's silent denial, but an explicit Provider or physical Model
`DENY` still blocks it. A physical grant never grants a Logical name in reverse;
a Logical grant never opens physical direct access or independently authorizes
an image tool. Rebinding follows the new target for new requests while dispatched
requests retain their frozen identity. A User with no
active Group is denied model access. Current authorization never reads the
retained historical per-Key ACL rows.

New Users join the currently selected enabled default Group atomically at
creation. Migrated and other existing Users receive no membership
automatically. Changing or clearing the default affects only future Users;
memberships already created remain. Disabling or deleting a Group clears it
as the default if selected, but retains membership rows. Because neither its
rules nor its default action then contribute, access can shrink **or expand**
when a `DENY` is removed. Inspect affected Users and replace the Group before
using this as an operational change. Group writes publish a trusted snapshot;
if publication fails, model admission closes until it is repaired. Manager
Availability Explain, self directory and actual proxy execution use the same
current Group decision.

The current API contracts are [Manager User Groups](openapi/manager-user-group.openapi.yaml),
[Manager Users](openapi/manager-user.openapi.yaml) and
[self account](openapi/self-account.openapi.yaml).

## Key limit and one-time secrets

One database-backed singleton sets `max_keys_per_user` for all Users. It starts
at **5**, accepts a positive signed 32-bit integer and changes through the
administrator's CAS-protected `/api/admin/user-key-policy`. It is neither a
YAML field nor an environment override. Count non-revoked Key roots, including
disabled and expired ones; rotating a credential does not create a new root.
For a current count `N` and limit `L`: issue is allowed only when `N < L`;
rotation or administrator secret replacement is allowed when `N <= L`;
revocation is always allowed. Thus a limit reduction preserves existing Keys.
When `N > L`, revoke excess Keys or raise the limit before rotating one.
Administrator and self commands enforce the same rule atomically.

An ordinary User can list, create, rotate and revoke only their own Keys. Self
creation accepts name, description and optional expiry; it does not change
model access. The secret is returned once on successful creation or rotation.
Keep it outside logs and browser storage. If the response is lost or uncertain,
list the current Keys and revisions before acting again. The self API cannot
reveal an old secret: manually rotate an eligible Key to obtain a new one, or
revoke it and create another when capacity permits. Administrator reveal and
secret replacement are separate, protected Manager commands. Revoked Keys are
excluded from the self list and free a slot.

## Reading the personal pages

Account overview, Usage analysis and Request records keep their existing paths
under `/app/account`, `/app/account/statistics` and `/app/account/records`.
Request records retain their existing filtering, pagination and detail behavior.

Account overview shows the current User's wallet currency/balance, replenishment
plan and shared RPM/concurrency limits. These are shared account limits, not
current occupancy. Resources show active/total and expiring owned Keys,
authorized model count, and a selectable visible Base URL with copy. General is
the default `/ai`; OpenAI/Responses share `/ai/openai`, followed by Anthropic and
Gemini roots. Configured browser origin takes precedence over browser origin.

`GET /api/me/overview`, `GET /api/me/statistics/today` and
`GET /api/me/statistics/lifetime` fill independently, with local skeletons,
errors and retries. Account and today start first; retained-history totals begin
when a read slot is free. Today has requests, authoritative whole-request total
Tokens (input/output as secondary detail), wallet debit and success rate.
Cumulative usage shows retained requests, total/input/output Tokens, valid paired
cache rate and debit. It is independent of analysis filters. Desktop places
account/resources side by side, then today and cumulative usage; mobile orders
account, today, resources, cumulative usage. Overview has no chart or comparison.

Usage analysis defaults to the last seven days and physical model grouping.
Eight presets include last 1H/24H, today/yesterday, seven/30 days and this/last
month. Custom dates include both ends, at most 31 natural dates, with no future
date, using the server's configured timezone; drafts require Apply and the
selector shows both applied dates. Model, owned Key and operation filters are
directly visible. Key options
include revoked and never-used Keys independently of dates; models merge the
authorized directory and retained own history. Load more retains the submitted
search, independently of unsubmitted text edits. Each custom-date opening reads
fresh server calendar metadata through the page's shared read queue, so a mounted
page can select the new server day after midnight. This does not replace the
displayed result anchor or reload facts; date-boundary failures retry in the
dialog, and closing it cancels the read.

Pure `POST /api/me/statistics/resolve` supplies the whole-second anchor and
current/previous ranges. `POST /api/me/statistics/current`, `/previous` and
`/models` are independent data blocks. Current summary, direct request/Token/
performance details and all three trends share one snapshot; other blocks share the
business scope and accept brief differences from late commits. Four core
values compare with the prior period: requests, known saved total Tokens,
actual wallet debit and success rate. Partial Token coverage does not block a
comparison of those saved totals; entirely unavailable usage stays incomparable.
Calendar selections use complete prior periods: today compares with all of
yesterday, this month with all of last month, and seven/30-day or custom ranges
with the preceding complete calendar dates. Current data ends at the query
cutoff; last 1H/24H retain adjacent rolling windows. All changes use signed relative
percentages, including success rate: a zero baseline with activity is +100%,
activity falling to zero is -100%, and two zeroes are +0%. The main success rate
remains labeled No requests for an empty period; comparison treats that rate
as zero. Success, error and cancellation are separate request results.

Three charts directly show requests (total/success/error/cancelled), input/output
Tokens and wallet-currency debit from that same response. Distinct colored solid
lines, matching legends and hover markers identify each metric. A single-bucket
chart has a visible point; multi-bucket lines show points on hover. Missing or
unknown chart values render as zero, and hover and accessible data show that same
zero. Known quantities and actual posted amounts stay plotted as saved; this
display rule does not alter source facts, summary totals or comparisons. An absent
cache-write category displays zero; explicitly unknown detail samples retain
their state. Hover shows each exact value
once, with `YYYY-MM-DD` for day buckets and `YYYY-MM-DD hh:mm:ss` for finer buckets.
An offset note disambiguates intraday ranges crossing a timezone offset change.
Numeric displays omit repeated lower-bound prefixes and partial-only hover
triggers; a number's exact value hover contains only the full number. The
seven-column model detail supports
physical/Logical grouping, descending requests/total Tokens/debit and 50-row
paging; these changes read models alone and retain the anchor and filters.
The business model filter remains independent of display grouping. Amounts are
wallet-currency actual postings with explicit coverage, wide values are exact
strings, and only chart coordinates use floating point.

Personal controls round-trip through whitelisted URL fields. Refresh/re-entry
resolves relative time afresh; same-page table history preserves the
anchor, while changed time or business filters start a new round. Anchors,
results, names and credentials are not persisted in the URL or localStorage.
Each page limits all data reads, including option searches and funding-dialog
pages/retries, to two in flight. Block failures recover locally. Hiding the page
cancels unfinished reads; same-account verification/visibility recovery resumes
only interrupted work. Account/role changes clear all owned data and controls;
verification hides prior data. There is no polling or refresh button.
See [account API](openapi/self-account.openapi.yaml) and
[usage accounting](home-usage-accounting.md).

The overview replenishment plan shows Not enabled when missing or disabled.
An enabled plan shows its interval and fixed grant or target, with the next
scheduled time directly visible when present. An information icon shows an
optional balance cap. The history icon opens a read-only dialog of saved
funding/adjustment time, type and exact before/change/after amounts. Rule versions,
cycle keys, administrator notes and request debit rows are omitted. Request
spending stays in Request records. `/app/account/credit` redirects to overview.

`GET /api/me/credit-account/changes` reads only the authenticated User's actual
periodic grants and administrator add/deduct/set transactions. Before and after
balances come from immutable adjustment receipts or saved cycle facts, not a
reconstruction from today's balance. Reads start from funding sources and use
their indexed transaction links, so request debit volume does not expand the
scan. Empty adjustments and zero-grant cycles produce no synthetic change row.
Pages use descending `(created_at,id)` keysets, an admission-time cutoff, and a
separate `f1` cursor; the default limit is 50 and maximum 100. Amounts and IDs
are exact strings; responses are `no-store` and reject caller-selected owners.
Account changes cancel reads and clear the dialog and its cursors.

Existing read-only summary, transaction and cycle APIs remain available, but
are not separate personal pages. Saving a plan does not enable it; User and
plan enable flags remain separate. See [upgrade behavior](database-refactor-phase2-upgrade.md).

Account overview copies four base URLs: aggregate `/ai`, `/ai/openai`, `/ai/anthropic`,
and `/ai/gemini`. It uses configured `manager_auth.browser_origin` when valid,
otherwise the current browser origin. Unversioned routes are recommended;
Responses is at `/ai/openai/responses` or `/ai/responses`. The displayed base
is a convenience, not a credential or proof of public reachability.

Request records reads retained requests by current User identity, even when the
Key is revoked or a current model is deleted or no longer authorized. Its
model selector combines the complete current authorized physical/Logical Model
directory (including unused models) with a paginated supplement of the User's
own historical identities. Current names take precedence by kind and stable
model ID; searching a saved old name still finds retained history. Current
directory options are independent of request pagination, time and status filters;
only the historical supplement is paginated. Disabled or no-longer-authorized
models remain selectable when the User has retained requests for them. The
record results and detail remain historical evidence, not a current dispatch
access decision.

The personal record filter exposes model, status, operation, protocol and both
time boundaries. Diagnostic request-source categories are not exposed as user
filters. Complete valid date/time selections apply immediately; incomplete or
invalid wall times leave the last applied query intact. Only the record content
scrolls, with filters and pagination kept visible. On short viewports, the
content region can also scroll so records, filters and pagination stay reachable.
An explicit Details action
opens a centered wide dialog on desktop and a near-full-height bottom drawer
on mobile. The underlying list stays mounted, preserving its filters, query
snapshot, paging and scroll position without refetching when details close.
Outside clicks dismiss details; the mobile detail body scrolls without
dragging the drawer. Token hovers are limited to abbreviated values. API Key
captions stay on one line with the masked credential in muted text. TPS and
total duration are separate columns with units in their headers; time values
use seconds with up to three decimal places and no trailing zeros. The overview
shows timing, input, output and cache metrics separately.

Personal pricing combines saved quantities and their prices, omits absent image
usage and uses `/` for missing prices. The wallet debit is prominent; each price
is displayed in the wallet currency using the request's saved FX ratio when
needed, never today's rate. Converted line prices explain pricing and are not
independent ledger debits; the saved posted debit remains authoritative.
Currency is labelled once, token rates use `/ M`, neutral adjustments and normal
pricing/settlement statuses are hidden. Protection appears below pricing only
when retained facts contain matches or replacements.

A missing record and another User's record both return 404. Token and wallet
evidence retain explicit unknown states. Native V24 detail returns saved `billing`
usage, request charge and every permitted tool by ordinal in `billing.tools`, rather than the old
`wallet_pricing_components` array. Non-wallet prices and internal cost are hidden.
Saved price items/adjustments explain the request's wallet charge; converted
owner amounts are not separate ledger transactions. `summary.consumption`
shows the request's actual debit, including known zero independently of
settlement completeness. Unknown usage/price remains explicit; inconsistent
required ledger evidence fails closed. Current Catalog, price, FX or Key changes
never rewrite the historical explanation.

The model directory classifies only authorized main-call scenes. A free label means
**no wallet debit for the main call**; image tools follow their own configuration
separately, without promising tool availability, authorization or a mandatory fee.
Free rows have no price-detail entry. Non-wallet modes, including an absent
main-scene binding using the default cost-only policy, are Free regardless of cost-card availability.
A wallet-enabled scene without a usable price remains price-unavailable;
This does not imply a zero charge.

Record detail also shows the immutable sensitive-content summary when present:
frozen policy revision, safe rule IDs, actual replacement/restoration counts and
closed failure reasons. Historical absence is explicitly **No protection record**,
not disabled or evaluated. Deleting a current rule does not change its historical
ID. The ordinary User gains no Artifact-body or other User's policy access.

Channels and models lists only currently authorized physical rows and public
names, with Provider, billing and Logical filters. Opening a price rechecks
current visibility and selects the effective Rate Card, scheduled profile and
adjustment at quote time. The quote shows exact original-currency conditions,
including free or unavailable pricing, and is not a final charge or wallet
conversion. Actual usage, tiers and rounding can change the final amount.

`GET /api/me/models/connection?name=...` projects one complete public call name
from an immutable Catalog snapshot and the current trusted group lease. Physical,
Logical and suffix names each keep their own authorization and capability cells.
Logical ALLOW may pass silent target denial; explicit Provider or physical DENY
still wins. Suffixes expose only supported, publicly exposed Conversation cells.
CountTokens uses executable Gemini capability independently of directory-bearing
status. Utility and independent Images routes use their actual public roots;
Responses shares `/ai/openai`, including `/responses`.

Each cell and input shape has separate ordinary/streaming flags. Independent
Images-to-Gemini bridging is synchronous, while native Gemini image output is a
Conversation shape that requires explicit image-output capability and a legal
GenerateContent candidate. The projection grants no hosted-image tool access.
The fixed paths and exact version strings describe this configuration/access
snapshot; body planning, Key validity, wallet/admission and upstream reachability
are checked by actual execution. The query reads no Key or Secret and contacts no
upstream. Disabled, unauthorized and missing names share a safe 404. See the
OpenAPI contract for the bounded query and safe response whitelist.

Each displayed direct, suffix or Logical name in the model directory has a
**Connect** action, including names inside the extra-name menus in both card and
table views. The dialog queries that exact name, defaults to Conversation or the
first available operation, and shows only that name's current protocols, shapes
and ordinary/streaming modes. Language changes regenerate text locally. Copy
buttons copy the complete code; the console never
calls a model or retrieves a real Key for the example.

Closing the dialog, changing the account/role, re-verifying the account, changing
directory filters/page, or observing a changed opaque access_state_id clears its draft and
aborts pending reads. Selecting a name or explicitly retrying rechecks connection
conditions; an unavailable or changed target/access/capability clears the old
example and shows a safe explanation. There is no background recheck timer.
Account verification hides old code. Late reads and clipboard feedback cannot install stale data
for a newer name, selection or account. The clipboard API cannot revoke text
already accepted by the browser. Mobile code panels scroll internally, while the
selectors and copy/close controls remain accessible.

The [connection example contract and verification](connection-examples.md)
describes the public roots, supported modes and controlled acceptance scope.
The pure connection-example generator produces cURL, Python and TypeScript
text from the selected connection cell, complete name, gateway origin, and the
selected shape/mode. It makes no request and accepts no Key. Examples always use
`YOUR_API_KEY`; replace it locally with an issued Key. Ordinary mode is the
default. Streaming SDK examples consume incremental output, detect missing
terminal signals, close their stream, and retain trailing usage frames. cURL
prints frames without buffering and exits when the gateway closes the response.

| Public cell | Python | TypeScript |
| --- | --- | --- |
| OpenAI Chat, Responses, Embedding, Images generation/edit | `openai==3.23.0` | `openai@7.27.0` |
| Anthropic Messages | `anthropic==1.11.0` | `@anthropic-ai/sdk@0.131.0` |
| Gemini generate/streamGenerate/countTokens | `google-genai==2.27.0` | `@google/genai@2.25.0` |
| OpenAI Rerank | Python standard-library `urllib` | Node `fetch` |

These SDK versions were checked against the official documentation and registry
metadata on 2026-10-02 and pinned for isolated verification. They are outside
frontend product dependencies. See [OpenAI SDKs](https://developers.openai.com/api/docs/libraries),
[OpenAI image streaming](https://developers.openai.com/api/docs/guides/image-generation#streaming),
[Anthropic Python SDK](https://platform.claude.com/docs/en/cli-sdks-libraries/sdks/python),
[Anthropic TypeScript SDK](https://platform.claude.com/docs/en/cli-sdks-libraries/sdks/typescript),
[Google Python SDK](https://googleapis.github.io/python-genai/), and
[Google TypeScript SDK](https://googleapis.github.io/js-genai/release_docs/index.html).

All roots are relative to the current browser origin. cURL uses unversioned
paths. The SDKs use those roots and their existing direct version aliases;
Gemini explicitly uses `v1beta` once. Its entire public name is encoded as one
resource component before adding `models/`, including literal dots, slashes,
quotes, query delimiters and Unicode. This preserves Provider names such as
`models` and prevents the SDK from treating them as a preexisting resource
prefix. JSON, POSIX shell and source strings use separate encoding. Images edit
requires a local PNG named `input.png`; no example fetches an arbitrary image URL.
Gemini native image output uses its explicit Conversation shape and configured
response modalities; ordinary text explicitly requests TEXT. Independent hosted
image tools are outside these templates.

Copy Python to `example.py`, install the exact listed package with
`python3 -m pip install PACKAGE==VERSION`, then run `python3 example.py`. Copy
TypeScript to `example.mts`; its generated installation instructions also pin
`typescript@6.0.2` and `@types/node@24.10.0`. Compile with the displayed NodeNext
command and run `node dist/example.mjs`. Save cURL as `example.sh` and run
`sh example.sh` in a POSIX shell. A syntactically valid template remains subject
to the connection snapshot and the gateway's actual request admission.

The isolated verification environment uses a separate npm lock and a fully
pinned Python requirements file. Prepare it from the repository root:

```sh
npm --prefix scripts/connection-examples ci --ignore-scripts
python3 -m venv scripts/connection-examples/.venv
scripts/connection-examples/.venv/bin/python -m pip install -r scripts/connection-examples/requirements.txt
node scripts/check-connection-example-syntax.mjs
```

The syntax check parses Python and POSIX shell and compiles TypeScript against
the pinned SDK types. It executes zero generated requests. Run the separate
execution gate with the same isolated dependencies:

```sh
node scripts/check-connection-examples.mjs
```

The gate directly imports the production generator, saves its original text,
and executes cURL, Python and compiled TypeScript against one loopback mock.
Only the gateway origin, synthetic Key placeholder and local `input.png` are
supplied. All 17 ordinary/streaming/native-image selections run in three
languages for five base/suffix/Logical/adversarial names. It captures actual
method, URL, authentication, JSON and multipart bytes, checks incremental
output before terminal frames and transport retention through trailing usage,
and tests truncated SDK streams and HTTP 429 without automatic retries.
Artifacts include original/executed source, installation/run instructions,
stdout/stderr and request/results JSON beneath the ignored
`scripts/connection-examples/generated` directory. These results establish the
listed SDKs' gateway wire contract against the controlled mock; they do not
establish a real Provider's behavior or paid-service reachability.

Public names reject C0/C1 control characters in both the connection API and
generator, including CR/LF, TAB and NUL. Node's SDK multipart string encoder
normalizes CR/LF, so admitting these names could change their identity. The
execution gate rejects them before generating code or making a request.
Slashes, quotes, Unicode (including Unicode line separators), dots, percent
signs and command-like text remain data and preserve the entire name. SDKs'
base64 embedding defaults receive matching IEEE float bytes in the mock and
are decoded to the expected numeric vector.

Sensitive content edits the signed-in User's policy shared by all their Keys.
Seven known-format presets start disabled; exact entries support block, custom
replacement, or stable unsalted SHA-256 markers. Built-in rules, exact entries and channel exclusions share one configuration page
and one Save all action. Entry dialogs update only the page draft; discard restores
all three sections from the saved snapshot. The whole draft is saved with revision
CAS, and backend text preview uses that complete draft without saving it, calling a
Provider or creating request evidence. Account changes and leaving the page clear plaintext drafts/results.
Admin and manager also use this personal page only for their own User. See
[Sensitive content](sensitive-content.md) for covered fields, exclusions, fixed
limits, restoration ambiguity and the distinction between policy encryption and
Artifact storage.

For deployment and migration, see [Deployment](deployment.md) and
[User foundation](user-foundation.md). API details, response shapes and errors
are in [self account OpenAPI](openapi/self-account.openapi.yaml).

Admin/manager discovery, default model addition, name editing, price simulation
and limited batch switches are described in [Model management](model-management.md).
They require `/api/admin/*` access and are not personal-console operations.

## Safe failure explanations

Retained request errors expose only a closed `category`, fixed `description`
and `actions`. The browser localizes the codes and never renders the server
or provider's free text. These errors describe that request at that time;
they do not establish current Key validity, group access, balance or upstream
availability. Cancellation does not by itself prove the final charge.

| Historical category | Allowed actions |
| --- | --- |
| `CREDENTIAL` | `CHECK_KEYS`, `CONTACT_ADMIN` |
| `ACCESS` | `VIEW_MODELS`, `CONTACT_ADMIN` |
| `LIMIT` | `WAIT_AND_RETRY`, `CONTACT_ADMIN` |
| `BALANCE` | `VIEW_CREDIT`, `CONTACT_ADMIN` |
| `REQUEST` | `CHECK_REQUEST`, `VIEW_MODELS`, `CONTACT_ADMIN` |
| `UPSTREAM_TIMEOUT`, `UPSTREAM_LIMIT` | `WAIT_AND_RETRY`, `CONTACT_ADMIN` |
| `UPSTREAM`, `GATEWAY` | `CONTACT_ADMIN` |
| `CANCELLED` | `CHECK_REQUEST`, `CONTACT_ADMIN` |

`CHECK_KEYS`, `VIEW_MODELS` and `VIEW_CREDIT` (Account overview balance) navigate to existing personal
pages. Key rotation still requires the normal Key page confirmation.
`CHECK_REQUEST`, `WAIT_AND_RETRY` and `CONTACT_ADMIN` open manual guidance.
They never submit inference, rotate a Key, send a notification or contact the
administrator automatically. A new manually submitted inference may be charged.
Contact guidance displays only the associated owned summary's Request ID;
without one it explicitly states that no associated ID is available. A URL
locator is not treated as proof of an association. Missing and foreign record
locators produce the same safe unavailable response.

Current console read failures use a separate reason contract:
`CREDENTIAL`, `ACCESS`, `INVALID`, `NOT_FOUND`, `BUSY`, `TIMEOUT` or
`UNAVAILABLE`. Here `CREDENTIAL` refers to the browser session, not a proxy
Key. Self-account service errors and statistics busy/timeout responses include
`error: {reason, actions}`; shared parser/auth errors may carry only their
existing numeric code. The browser interprets only known numeric codes and
HTTP statuses, with an unknown envelope falling back to `UNAVAILABLE`.
The separate reload button retries only the page's read, including the
read-only statistics POST; it does not resubmit a historical inference.
Raw messages, arbitrary action URLs, upstream bodies, routes, other Users and
internal adjustment notes are excluded. See the
[self error contracts](openapi/self-account.openapi.yaml).

## Current identity, pricing and upgrade behavior

Personal Key lists show a compact table with name, `key_mask`, description, Key-root creation time, expiry, status and actions. The usage/capacity count shares the top action bar. Rotation preserves the root creation time and changes only the credential. The API also includes the Key Root revision. Historical records display that request's saved Credential mask alongside the current Key name; rotation, renaming and revocation cannot substitute a newer Credential. Personal responses contain no upstream mask. Model/pricing reads carry `access_state_id`, an opaque process-local equality token. Personal model billing labels describe wallet policy: non-wallet modes are Free even without an effective price; cost and valuation completeness remain independent. Metered price details show one compact table for the effective card: names occupy the first column, base and tier prices the following columns. Periodic cells show the default amount above the periodic amount, with exact unit amounts. Only an information icon reveals the calendar name and optional description; intervals, dates and timezone are not displayed directly. A scene without an effective price remains visible as `/`, with its unavailable state explained through an information icon. Model names use distinct physical/logical colors and copy their exact callable name on click, including multiple logical aliases. Connection guides keep a compact stable viewport-bounded height, wrap long code and use the top close icon. Personal Key expiry uses the shared calendar, disables dates before today, and saves the selected local date at 23:59:59. Text previews open in a centered dialog.

Step 29 clears its approved old request/financial history, zeros balances, disables retained plans and revokes every old browser session. Passwords/TOTP and Source28 model modes/card bindings remain. Current31 converts supported no-tool Source30 V22/V23 records to native V24 and retains saved debits, enabled plans, sessions and bodies. Normal readers/writers accept V24 only; no reset, rerating or new debit occurs. Source30 tool rows or incompatible saved USD reject the upgrade atomically. No effective USD/CNY fact blocks model dispatch until FX is initialized. Details and matched program/UI/DB/object/Secret recovery limits are in the [phase-three upgrade guide](database-refactor-phase3-upgrade.md); [phase one](database-refactor-phase1-upgrade.md) describes only its historical boundary. An absent sensitive-content summary cannot prove whether protection was enabled, checked or executed.
