# Downstream User foundation

Cyder remains a single-administrator gateway. Admin, manager and ordinary
user identities can issue their own API Keys for downstream callers, subject to one global
per-User Key-count policy. A downstream **User** is an ownership and governance
aggregate with a browser login, seven personal console pages plus Profile.
Fixed manager accounts operate assigned management functions; ordinary user
accounts have no management access. There is no tenant, team, workspace or
editable permission model. The current contracts are
[Manager User OpenAPI](openapi/manager-user.openapi.yaml),
[self account OpenAPI](openapi/self-account.openapi.yaml), and the
[User console guide](user-console.md).

## Fixed browser identities and permissions

The sole admin is enabled, nondeletable and cannot change role. Creation still
defaults to user. Role is read from the current User/session/credential epoch,
never inferred from username or a JWT claim alone. The fixed domain matrix
maps management authority to the exact HTTP method and Axum matched route;
unknown operations cannot authorize manager. There is no configurable RBAC.

| Operation | admin | manager | user |
| --- | --- | --- | --- |
| Own console, Keys, password, TOTP and recovery | Own User only | Own User only | Own User only |
| Providers/upstream credential CRUD, physical/Logical Models, discovery/import/batch, price simulation, Rate Cards/schedules/adjustments/FX, Provider balance queries | Yes | Yes | No |
| Provider/model Request Patch read/write, preview, apply and explain | Yes | Yes | No |
| Groups/rules/default Group and all memberships | Yes | Yes | No |
| Global records/statistics/cost, saved Artifact bodies and runtime operations | Yes | Yes | No |
| Upstream credential plaintext reveal | Own secret_governance approval | Own secret_governance approval | No |
| Formal diagnostics and reading current consumer setting | Yes | Yes | No |
| Changing diagnostic consumer Key | Yes | No | No |
| Account creation/metadata/state, other-User password reset, manager ↔ user conversion and other-User TOTP clear | Yes | No | No |
| Other-User wallet/plan/shared RPM/concurrency/Key governance and global Key-count policy | Yes | No | No |
| Unclassified/system governance, including the authenticated unavailable Portable boundary | Yes | No | No |

Manager membership selection uses `GET /api/admin/user-groups/users` and its
six-field safe projection. Membership GET/PUT under `/api/admin/user/{id}/groups`
does not authorize User details, wallet/limits, credential state or Key options.
Manager diagnostics read the saved identity and availability without fetching
User/Key selectors. Formal execution still admits and charges the selected
Key's owning User; neither manager nor admin bypasses that governance.

Every enabled identity may enroll/replace/disable its own encrypted USER_V1
TOTP binding. Bound identities require TOTP at login and secondary verification;
unbound ones use their password for secondary verification. Recovery requires
that exact User's username, current password and one-use recovery code, then
replaces the binding/codes. Recovery invalidates only that User's sessions.
Provisioning labels use the immutable username. Self password change checks
the current password; admin and all TOTP-bound identities additionally require
`change_password` approval. Unbound manager/user may prove the password directly.
`logout_all` and `totp_manage` are self scopes for every identity;
`secret_governance` permits admin/manager only. All approval tickets are one-use,
300-second, and bound to User, role, session, credential epoch and action scope.

Only admin can independently change manager ↔ user (`user_role_change`) or clear
another manager/user's TOTP (`user_totp_clear`). Both commands require the
actor's own secondary verification and business plus credential revision CAS.
They atomically advance the target credential epoch and revoke its browser
sessions; old login/setup/recovery challenges and approval tickets then fail.
Role conversion preserves the User ID, username, Key credentials, wallet,
limits, Groups, immutable history and TOTP/recovery binding. TOTP clear removes
the binding and recovery codes. Password reset preserves TOTP. Successful
create/reset passwords appear once; they are normal passwords with no mandatory
first-login change. If a response is lost, inspect current state and use the
explicit recovery command; uncertain mutations are not automatically replayed.

Epoch publication and owner cache invalidation complete after a committed
command even if the HTTP waiter is cancelled. This fences new browser commands;
it cannot undo an already committed command or accepted proxy stream.
Downstream API Key authentication stays independent of browser sessions.
See [Web authentication OpenAPI](openapi/web-auth.openapi.yaml),
[User operations OpenAPI](openapi/manager-user.openapi.yaml), and
[web security](web-security-client-identity.md).

## Ownership and request behavior

Each User has an immutable, unique username of 1–64 ASCII lowercase letters,
digits, underscores or hyphens (`^[a-z0-9_-]{1,64}$`), an editable nickname
and enabled state. The sole administrator is a separate User with role `admin`;
role is not inferred from username, and management cannot disable or reset its
password. Other identities have fixed role `manager` or `user`; every enabled identity
may maintain its own password and TOTP. Only admin converts manager ↔ user,
using an independent security command rather than ordinary metadata update.
Each User owns one CNY or USD wallet and can own multiple
Keys. Username, wallet currency and Key ownership cannot be changed through
the Manager API. Key names, masked credential identifiers and enabled/expiry
state remain on each Key. User Groups now own current physical and Logical
Model authorization; retained Key ACL rows are historical only. A Key can be
rotated, given a new secret or revoked; there is no User or Key delete route.

Proxy authentication resolves the presented credential to its Key and User.
Key disabled/expired/revoked state remains a Key check. Group model access,
User disabled state, shared RPM and shared concurrency are User checks across all of that User's
Keys. The User wallet supplies balance admission and exact settlement across
those Keys. Key request/token daily or monthly quotas and per-Key wallet
admission are absent from the current runtime. There is no alternate admission
path for a second Key when a User limit is reached. A policy change fences new
admission; a request already committed to admission completes or is canceled
according to its existing request/stream lifecycle and still settles once.
An in-flight settlement can leave a negative wallet after an operator sets the
balance to zero; later wallet-enabled admission uses the new balance.

User wallets use integer micros at the Manager boundary and exact picos in
the ledger. Manual `ADD`, `DEDUCT` and `SET_TO` adjustments require a
unique `operation_id`; retrying the same operation is idempotent. A User plan
can make a capped `FIXED_GRANT` or `TOP_UP_TO` grant on a daily, weekly or
monthly boundary in the application timezone. Plans are versioned, updated
with `expected_revision`, and disabled explicitly. The first eligible grant
and a simultaneous debit are serialized through wallet ownership. There is
no credit transfer between Users, checkout, payment processing, or end-user
billing portal.

New terminal requests write **Evidence V20** with immutable User ID/name
attribution alongside the Key credential identity and ordinary Usage, Cost,
settlement and diagnostic facts. Historical V17–V19 facts retain their frozen
meaning; no historical ledger, pricing, or digest is rerated. Request Record
lists/details show User attribution and allow `user_id` filtering. The
dashboard and Usage Statistics rank/filter by User through the existing
rebuildable statistics projection; `st_user` is the current Usage Statistics
URL parameter. The lower-level Key statistics read path remains for
diagnostics, but there is no Manager Key rank/filter panel. Prometheus exports
closed, low-cardinality governance dimensions and no User/Key identity label.
See [Home and usage accounting](home-usage-accounting.md) and
[Prometheus metrics](prometheus-metrics.md).

## Manager workflow

Only admin opens account governance in **Users**: create a User with currency and opening balance; search by
name or Key prefix/last four; edit nickname, state and shared RPM/concurrency;
inspect/adjust the wallet through the User-scoped
`/api/admin/user/{user_id}/wallet` routes; review its last-30-day request, known-token and
wallet-debit summary; manage the plan; then issue and maintain subordinate
Keys. The wallet retains a stable `account_id` internally and the service
checks its User ownership. The summary uses the application timezone and links to the full
User-filtered Usage Statistics page. A former Key deep link resolves its owner with
`GET /api/admin/user/keys/{key_id}/owner` before opening that User.
Admin and manager manage Group rules, memberships and the optional default
Group for newly created Users. Only admin changes the singleton Key-count policy. Existing Users receive no group automatically when migrating or when
the default changes; a User with no active Group cannot call a model.
Creating a User requires a one-use `user_create` approval and atomically
returns a generated password once; the form reads the configured default wallet
currency (USD unless YAML selects CNY) and permits an explicit choice. Historical
Users with no password show `has_password=false` and can be initialized one at
a time with a `user_password_reset` approval and credential-revision CAS.
The same reset is the recovery path if a create/reset response is lost after
commit. It returns a fresh password once and revokes only that User's sessions.
Key issue, update, rotate, secret replacement, reveal and revoke require a
separate one-use `secret_governance` approval. Plaintext Key material returned by issue/rotate/set/reveal is treated
as a secret by the browser. User metadata changes, wallet adjustments and plan
edits still require Manager authentication and their normal revision or
idempotency checks. A malformed command returns Manager code `1001`; a
missing User/Key returns `1002`; username, Key name/credential, revision or
wallet-operation conflicts return `1101` (HTTP 400); a credential that
cannot be revealed returns `1004` (HTTP 409). Authentication and
reauthentication failures use the Manager auth contract. The server can report
a committed User mutation whose runtime publication failed as code `1200`;
operator recovery must inspect current User state before retrying a command.

The global `/ai/manager/api/api_key` and
`/ai/manager/api/credit-accounts` trees remain closed historical routes. Their former OpenAPI
document names are [tombstones](openapi/manager-api-key.openapi.yaml) and
[tombstones](openapi/manager-credit-account.openapi.yaml). The downstream
`GET /ai/account/balance` route remains: a Key authenticates the
caller and the response reads its owning User wallet, without a separate Key
account. This read does not consume RPM/concurrency or create request evidence.

## Historical login upgrade (step 18)

Step 18 added browser credentials and the sole `admin` User to the paired
SQLite/PostgreSQL chain. Supported sources at that step were the prior 16-step
baseline, 17-step User foundation, and 18-step database. Historical ordinary
Users retain their IDs, Keys, wallets, limits, plans, and immutable facts; they
have no password until an administrator individually initializes one. The
old administrator password verifier, TOTP state and unused recovery codes move
to the fixed `admin` User. Old Manager sessions are invalid; sign in again with
username `admin`. The new admin wallet starts at zero in the configured default
currency (USD unless YAML selects CNY). No existing wallet is converted and no
downstream API Key requires reissue. See [Deployment](deployment.md) for the
stop/backup/copy verification, fixed-route cutover and rollback boundary.

## Historical User console upgrade (steps 19–20)

Step 19 adds Groups, membership/default
policy and a singleton Key-count policy without changing User/Key identity,
wallets or immutable request/ledger facts. Existing Users have no Group
membership and old per-Key model ACL rows do not authorize requests. Assign
Groups and verify direct and Logical model access before restoring downstream
traffic. A default Group applies only to Users created after it is selected.
The policy starts at five non-revoked Key roots per User and never revokes
existing Keys. See [Deployment](deployment.md) for the backup, rehearsal and
rollback sequence, and [User console](user-console.md) for access precedence,
Key capacity and personal-page behavior.

Step 20 adds encrypted User sensitive-content policies and immutable request
summary adjuncts. It enables no rules automatically and leaves prior evidence
digests and settled amounts unchanged. At that historical stage the paired chain had 20 steps. Current startup
accepts empty and the supported contiguous 16- through 22-step registration.
See [Sensitive content](sensitive-content.md) for policy ownership, rotation,
coverage and fixed resource limits.

## Current roles and personal statistics upgrade (steps 21–22)

The paired SQLite/PostgreSQL chain has 22 ordered migrations. Step 21 changes
only role/TOTP constraints and adds fixed manager/User security contracts.
It preserves identifiers, password verifiers, encrypted bindings/recovery,
sessions, wallet, Keys, Groups and historical facts; migration itself does not
revoke sessions. Only subsequent security commands invalidate their target.
An old 20-step binary rejects the newer registration.

Step 22 creates personal minute/day whole-request projections, changes the
single production statistics epoch to 2, and resets all eight rollups plus
ingest/lifetime/rebuild state atomically. The existing Metrics worker rebuilds
retained source in bounded batches; source requests, Usage/Cost/USD facts,
settlements, ledger and balances are preserved. Historical User ownership,
PRIMARY physical/Logical identities and labels remain frozen, including tool
usage/debits and V17–V19 rows with no username snapshot. No rerating or debit is
posted by rebuilding. BUILDING/LAGGING coverage remains explicit. See
[usage accounting](home-usage-accounting.md) and [deployment](deployment.md).

Rehearse on an isolated restored copy, stop all old writers/admission, and
back up the full database, selected YAML/Secrets, Artifact/cache namespace and
matching old binary. Before new traffic, restore the entire matching old set
for rollback. After new traffic, preserve the current database and newly
accepted evidence/ledger facts; recovery needs a validated fact-preserving
repair. No destructive downgrade or old-binary in-place fallback is supported.

## Historical User foundation upgrade

Schedule a maintenance window and stop proxy traffic before upgrading. Back
up the entire database with its native backup tool, selected Secret-bearing
YAML, encryption keys, Artifact namespace and cache namespace; verify that
the database backup can be restored to a separate instance. Keep the backup
and old binary isolated from the candidate. The paired SQLite/PostgreSQL
chain adds User foundation as **step 17** to a valid 16-step source. The
transactional migration creates a User and wallet owner for each retained
Key/account, carries the Key credential/ACL and prior evidence forward without
changing immutable request facts, then publishes the new runtime contract.
The source-only migration chain rejects a database with the step-17 marker.

Start the new binary on the candidate after migration; verify User/Key counts,
wallet balances, a Key-authenticated balance read, User admission and an exact
settlement, Request Record attribution, and User statistics. Monitor Evidence
Writer, statistics pending count, runtime governance and the fixed 11-task
Supervisor. Test the new proxy routes before reopening traffic. The
[capacity report](capacity-acceptance.md) records a one-million-row,
20-request/s SQLite and PostgreSQL 17 rehearsal, including shared User
attribution and Chrome visibility.

An old 16-step binary rejects an upgraded step-17 database on startup. There
is no automatic down migration or in-place old-binary fallback. **Before any
new traffic is admitted**, rollback may restore the complete pre-upgrade
database/configuration and matching binary/Artifact/cache namespaces as one
set. **After new traffic is admitted**, stop admission and retain the current
database and all newly accepted request and ledger facts. Do not restore the
old backup over them; recovery then requires a separately validated repair
that preserves those facts. The rehearsal used disposable local SQLite and
loopback PostgreSQL 17 only; it did not migrate production data. See
[Backend architecture](backend-architecture.md) for owner boundaries.
