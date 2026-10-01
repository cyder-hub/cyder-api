# User console, model access and Key capacity

Cyder has one administrator. Ordinary Users sign in to `/app/account` and use
five personal pages: **Home** (`/app/account`), **My records**
(`/app/account/records`), **Channels and models** (`/app/account/models`), and
**API Keys** (`/app/account/keys`), and **Sensitive content**
(`/app/account/sensitive-content`). Their profile/password page is
`/app/account/profile`. These pages and `/api/me/*` bind to the current browser
session; a caller cannot select another User. The administrator alone uses
`/app/admin` and `/api/admin/*` to manage Users, Groups, wallets and policy.
Downstream `/ai/*` calls use an issued API Key, never the browser token.

## Model access

The administrator creates User Groups, edits their Provider, physical Model
and Logical Model rules, and assigns memberships to Users. Only enabled,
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

Home shows the current User's wallet currency/balance, shared RPM and
concurrency, Key count/capacity, authorized Provider/Model counts, today and
lifetime requests/tokens/actual wallet debit, and five-minute today buckets
in the application timezone. If the statistics projection is building or
lagging, or usage/debit evidence is incomplete, known totals are lower bounds
and unknown values remain labeled unknown. They are not inferred as free or
zero. The personal statistics endpoint does not expose global ranks or global
projection queue counts.

Home copies four base URLs: aggregate `/ai`, `/ai/openai`, `/ai/anthropic`,
and `/ai/gemini`. It uses configured `manager_auth.browser_origin` when valid,
otherwise the current browser origin. Unversioned routes are recommended;
Responses is at `/ai/openai/responses` or `/ai/responses`. The displayed base
is a convenience, not a credential or proof of public reachability.

My records reads retained requests by current User identity, even when the
Key is revoked or a current model is deleted or no longer authorized. Its
filters and detail are historical evidence, not a current access decision.
A missing record and another User's record both return 404. Token and wallet
evidence retain explicit unknown states. Detail returns only frozen
wallet-participating `wallet_pricing_components`, with original-currency lines,
adjustment subtotals and recorded settlement/FX evidence. Internal valuation and
cost-only lines are absent. Lines explain pricing, not per-line debit allocations;
converted component amounts are not separate ledger transactions. Only
`summary.consumption` represents the actual wallet debit. Missing or inconsistent
evidence remains partial/unknown, with known values retained. Current Catalog,
price, FX or Key changes never rewrite this historical explanation.

The model directory classifies only authorized main-call scenes. A free label means
**no wallet debit for the main call**; image tools follow their own configuration
separately, without promising tool availability, authorization or a mandatory fee.
Free rows also expose this price explanation. A wallet-enabled scene without a
usable price remains price-unavailable, and a missing main-scene policy is unknown;
neither is converted to a free price or zero charge.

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

Sensitive content edits the signed-in User's policy shared by all their Keys.
Seven known-format presets start disabled; exact entries support block, custom
replacement, or stable unsalted SHA-256 markers. The whole draft is saved with
revision CAS, and backend text preview does not call a Provider or create request
evidence. Account changes and leaving the page clear plaintext drafts/results.
The administrator uses this personal page only for their own User. See
[Sensitive content](sensitive-content.md) for covered fields, exclusions, fixed
limits, restoration ambiguity and the distinction between policy encryption and
Artifact storage.

For deployment and migration, see [Deployment](deployment.md) and
[User foundation](user-foundation.md). API details, response shapes and errors
are in [self account OpenAPI](openapi/self-account.openapi.yaml).

Administrator discovery, default model addition, name editing, price simulation
and limited batch switches are described in [Model management](model-management.md).
They require `/api/admin/*` access and are not personal-console operations.
