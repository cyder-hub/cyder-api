# Single-instance Docker deployment

Current startup reaches migration **28**, 73 business tables/667 columns. This step
clears the approved old request/financial history, zeros wallet balances and
disables retained plans. Before replacement, read the [phase-one upgrade and
recovery procedure](database-refactor-phase1-upgrade.md), including a complete
DB/configuration/Secret/Artifact backup made before the new reconciler starts.
The step-27 notes below describe that historical boundary and do not override
the separate step-28 reset. No production cutover is implied by development tests.

Cyder ships two Docker Compose layouts for one administrator and one gateway
instance:

- `deploy/minimal`: Cyder only, with SQLite, Local request Artifacts, and
  in-process Catalog and Runtime State.
- `deploy/full`: Cyder, PostgreSQL, Redis, and MinIO, with S3 request Artifacts
  and both Catalog and Runtime State using Redis.

Only Cyder publishes a host port. These layouts do not include a reverse proxy,
TLS termination, monitoring stack, dependency initializer, or backup tool.
Run them on Linux amd64. Do not run two Cyder containers against the same
database or Artifact namespace.

## Image and configuration rules

Both `.env` files contain Compose interpolation values only. Cyder does not
read `.env`, and `${NAME}` text inside YAML is never expanded. Empty non-Secret
values use defaults from `compose.yaml`; the default application image is
`cyderhub/cyder-api:latest`. For a controlled rollout, set `CYDER_IMAGE` and
`CYDER_VERSION` to an immutable release or locally validated tag.

Cyder still has exactly three application configuration layers: typed defaults,
one selected YAML file, and the five allowlisted `CYDER_*` field overrides. The
Compose files pass only the existing Manager Origin override. Database, Redis,
S3, JWT, and encryption settings come from YAML.
`CYDER_DATA_DIR` and `CYDER_CONFIG_PATH` select paths, while
`CYDER_LOG_THIRD_PARTY_DEBUG` affects process logging; none is a config field
override. Remove any `base_path` YAML field and unset `CYDER_BASE_PATH` before
validation. Their presence now fails startup; the routes are fixed.

The image defaults to numeric uid/gid `1000:1000`, but `CYDER_USER` can override
it in Compose. The image has no named application account, does not recursively
change ownership, and does not pre-create `/data/cyder` subdirectories. The
administrator must prepare a bind mount owned by the selected uid/gid. Runtime
directories created by Cyder use its restrictive umask.

The checked Compose defaults are:

| Component | Default image |
| --- | --- |
| Cyder | `cyderhub/cyder-api:latest` |
| PostgreSQL | `postgres:17.11-alpine3.23@sha256:9ae4e8f8d0284836a505f0b2e825144e32e20499856e7dc5f7b99e19d10eedd6` |
| Redis | `redis:7.4.11-alpine@sha256:ff02b58f971e7d7d156a1267e283fcbbeee91773b6aa36c49dac28ecfe28eadf` |
| MinIO | `quay.io/minio/minio@sha256:14cea493d9a34af32f524e538b8346cf79f3321eff8e708c1e2960462bd8936e` |
| MinIO client | `quay.io/minio/mc@sha256:a7fe349ef4bd8521fb8497f55c6042871b2ae640607cf99d9bede5e9bdf11727` |

The pinned MinIO OSS image has applicable High/Critical scanner findings that
were explicitly accepted for the R9.7 delivery; they are not suppressed or
claimed fixed. Review the current risk record and local verification procedure
in [Security hardening and acceptance](security-hardening.md) before exposing
the full layout or changing its storage image.

## Prepare a deployment directory

Copy one layout to a private operations directory outside the source checkout.
The commands below use the minimal layout; substitute `full` for the complete
layout.

```bash
sudo install -d -m 0700 -o "$(id -u)" -g "$(id -g)" /opt/cyder-deployment
cp -a deploy/minimal/. /opt/cyder-deployment/
cd /opt/cyder-deployment
chmod 0600 .env
```

Edit `.env` only for values that differ from Compose defaults. If
`CYDER_HTTP_PORT` is changed, also set the exact matching
`CYDER_MANAGER_AUTH_BROWSER_ORIGIN`. Non-loopback Manager origins must use
HTTPS and must be the same origin that serves both UI and API.

Resolve the absolute host data path from Compose before preparing the bind
mount. The following commands use Bash and `jq`; Compose applies `.env`, shell
overrides, and the `./data` default, while the filter selects only the mount
source without printing dependency credentials:

```bash
set -euo pipefail
CYDER_HOST_DATA_PATH="$(
  docker compose --env-file .env config --format json |
    jq -er '.services["cyder-api"].volumes[]
      | select(.type == "bind" and .target == "/data/cyder")
      | .source'
)"
```

Run subsequent commands in the same shell from this deployment directory.
Resolve `CYDER_HOST_DATA_PATH` again after changing `CYDER_DATA_PATH` or opening
a new shell. This shell variable is the host path; the container still mounts
it at `/data/cyder`.

Select the runtime identity, create the private data tree, and install the YAML
example for a new deployment. Change these two shell values when `CYDER_USER`
is overridden:

```bash
CYDER_RUNTIME_UID=1000
CYDER_RUNTIME_GID=1000
sudo install -d -m 0700 -o "$CYDER_RUNTIME_UID" -g "$CYDER_RUNTIME_GID" \
  "$CYDER_HOST_DATA_PATH" "$CYDER_HOST_DATA_PATH/config" \
  "$CYDER_HOST_DATA_PATH/db" "$CYDER_HOST_DATA_PATH/artifacts"
sudo install -m 0600 -o "$CYDER_RUNTIME_UID" -g "$CYDER_RUNTIME_GID" \
  config.example.yaml "$CYDER_HOST_DATA_PATH/config/config.yaml"
```

Generate the two required Cyder Secrets and place them in
`$CYDER_HOST_DATA_PATH/config/config.yaml`; do not paste command output into
logs or commits:

```bash
openssl rand -base64 48
openssl rand -hex 32
```

The first value replaces `jwt_secret`; the second replaces
`secret_encryption.encryption_key`. Changing `jwt_secret` cuts over all Manager
sessions. Encryption rotation uses the new current key plus
`previous_encryption_key` for one successful startup as documented by the
tracked [configuration reference](../config.example.yaml).
`wallet.default_currency` defaults to USD for new wallets; set it to CNY in
YAML if that is the desired new-user default. Existing wallet currencies do
not change. Neither currency nor these Secrets have environment overrides.

### Complete-layout credentials

The full `.env` contains three independently generated, 48-hex-character
initial example passwords. They are public examples, not production Secrets.
Before the first dependency startup, replace every one using:

```bash
openssl rand -hex 24
```

Keep each new value synchronized manually:

| `.env` | YAML field | Default identity |
| --- | --- | --- |
| `POSTGRES_PASSWORD` | password in `db_url` | user `cyder-api`, database `cyder-api` |
| `REDIS_PASSWORD` | password in `redis.url` | Redis `default` user |
| `MINIO_ROOT_PASSWORD` | `request_artifact.backend.secret_access_key` | access key `cyder-api`, Bucket `cyder-api` |

`POSTGRES_DB`, `POSTGRES_USER`, `MINIO_ROOT_USER`, and `MINIO_BUCKET` are empty
overrides whose Compose/operator defaults are `cyder-api`. If any is changed,
change the matching YAML value too. Hex passwords avoid URL escaping ambiguity;
other password forms must be percent-encoded correctly in PostgreSQL/Redis
URLs. Do not inject the whole `.env` into the Cyder service.

PostgreSQL bootstrap variables affect only first initialization of an empty
volume. Editing them later does not rotate an existing database account.
Perform later PostgreSQL, Redis, and MinIO credential changes with each
dependency's native administration procedure, synchronize YAML, and restart
affected services. Never delete a persistent volume as a password-reset method.

## Offline validation

First validate Compose interpolation without printing the expanded document,
which contains dependency credentials in the full layout:

```bash
docker compose --env-file .env config --quiet
```

Then validate YAML using the exact image that will run. Set the reference to the
effective `CYDER_IMAGE:CYDER_VERSION`; this command has no network, a read-only
root filesystem, and no data mount:

```bash
CYDER_IMAGE_REF=cyderhub/cyder-api:latest
docker run --rm --network none --read-only \
  --user "$CYDER_RUNTIME_UID:$CYDER_RUNTIME_GID" \
  --mount "type=bind,src=$CYDER_HOST_DATA_PATH/config/config.yaml,dst=/input/config.yaml,readonly" \
  --env CYDER_CONFIG_PATH=/input/config.yaml \
  "$CYDER_IMAGE_REF" check config
```

A valid check proves only local parsing, validation, and path planning. It does
not connect to PostgreSQL, Redis, MinIO, Providers, proxies, or the Internet.

## Start the minimal layout

```bash
docker compose --env-file .env up -d
docker compose --env-file .env ps
```

Wait until `cyder-api` is healthy, then inspect the low-volume startup tail if
needed:

```bash
docker compose --env-file .env logs --tail 200 cyder-api
```

## Start the complete layout and create the Bucket

Start only the dependencies first. PostgreSQL and Redis have client-backed
health checks; MinIO readiness and Bucket creation remain an explicit operator
step.

```bash
docker compose --env-file .env up -d postgres redis minio
docker compose --env-file .env ps
```

The `.env` file is not exported into the host shell. Copy the effective values
into shell variables explicitly. The defaults below match `compose.yaml`; if
`COMPOSE_PROJECT_NAME`, `MC_IMAGE`, the MinIO account, or Bucket was overridden,
change the corresponding value here. Do not persist `mc` configuration.

```bash
COMPOSE_NETWORK=cyder-api-full_default
MC_IMAGE_REF=quay.io/minio/mc@sha256:a7fe349ef4bd8521fb8497f55c6042871b2ae640607cf99d9bede5e9bdf11727
MINIO_ROOT_USER_VALUE=cyder-api
MINIO_ROOT_PASSWORD_VALUE='copy the replacement value from .env'
MINIO_BUCKET_VALUE=cyder-api

docker run --rm --network "$COMPOSE_NETWORK" \
  --env "MC_HOST_cyder=http://${MINIO_ROOT_USER_VALUE}:${MINIO_ROOT_PASSWORD_VALUE}@minio:9000" \
  "$MC_IMAGE_REF" mb --ignore-existing "cyder/${MINIO_BUCKET_VALUE}"
```

`MC_HOST_cyder` creates the temporary in-container alias. `mc mb` preserves a
non-zero failure and `--ignore-existing` makes repeating the exact command safe;
it does not change an existing Bucket policy or empty its contents. Do not
enable anonymous access, versioning, Object Lock, or Lifecycle. If an existing
Bucket has versioning ever enabled, Object Lock, or an overlapping Lifecycle,
stop and create a new dedicated private Bucket.

After Bucket creation succeeds, start Cyder:

```bash
docker compose --env-file .env up -d cyder-api
docker compose --env-file .env ps
```

Cyder startup performs the authoritative S3 namespace and capability preflight;
it never creates the Bucket. `http://minio:9000` is supported for this isolated
Compose network. Use plaintext S3 only on a trusted network. HTTP does not make
objects public, bypass SigV4/integrity checks, permit redirects, or expose
presigned URLs.

The full storage contract is documented in
[Request payload Artifacts](request-payload-artifacts.md).

## First administrator bootstrap and User login

Open `http://127.0.0.1:8000/app/login` (or the exact configured origin) and
complete Web Bootstrap. It creates the sole administrator with username
`admin` and an empty wallet in the configured default currency. The deployment
and dependency accounts are separate from this identity. After bootstrap,
admin, fixed manager and ordinary Users sign in by username and password. Admin and manager enter `/app/admin` and use only their closed per-operation management permissions; ordinary Users use the personal console.

Automation must use the current routes, not the removed single-stage login:

- public status: `GET /api/auth/bootstrap/status`
- first initialization: `POST /api/auth/bootstrap`
- password login: `POST /api/auth/login/password`

Bootstrap accepts `{"password":"..."}`; login accepts
`{"username":"admin","password":"..."}` (or another issued username). Every state-changing or
Cookie-consuming Auth request must send `Origin` equal to the configured exact
origin, `Sec-Fetch-Site: same-origin`, `Content-Type: application/json`, and
`X-Cyder-Auth: 1`. Store the returned Mediator Cookie and Access token
as authentication material; do not print or persist them in ordinary logs.
The Cookie has `Path=/api/auth` and does not authorize `/api/me` or
`/api/admin/*` by itself. The administrator creates ordinary Users in
`/app/admin/user`; each creation returns a random password once. Copy it before
closing the result. Historical Users with no password need an individual
administrator reset. Neither creation nor reset should be retried automatically
after an uncertain response: query the current User and credential revision,
then explicitly reset to obtain a fresh password. Existing downstream API
Keys remain valid and do not need to be reissued.
After step 19, assign an enabled User Group with the intended model rules to
each existing User before reopening downstream calls. Ordinary Users can then
sign in at `/app/account` to view Home, records, authorized models and their
own Keys; only the administrator can change Groups, wallets and the global Key
limit. The personal Home copies aggregate and protocol-specific `/ai` base
URLs from `manager_auth.browser_origin` when set, otherwise from the browser's
current origin. The fallback is for display and does not change the
same-origin authentication contract.
See [Web security and client identity](web-security-client-identity.md) for the
complete same-origin and trusted-proxy contract.

## Health, readiness, UI, and metrics

With the fixed routes:

```bash
curl --fail http://127.0.0.1:8000/api/health
curl --fail http://127.0.0.1:8000/api/ready
curl --fail http://127.0.0.1:8000/app/login
```

`/api/health` is liveness and `/api/ready` is readiness. A healthy HTTP process is
not by itself proof that S3 or both Redis consumers are active; inspect Manager
runtime status during acceptance.

Prometheus is disabled by default. To enable it, set a dedicated random Secret
in YAML and restart:

```yaml
prometheus:
  enabled: true
  secret: REPLACE_WITH_DEDICATED_METRICS_SECRET
```

The endpoint is always the listener-root `GET /metrics`, never below `/ai`:

```bash
curl --fail \
  --header 'Authorization: Bearer REPLACE_WITH_DEDICATED_METRICS_SECRET' \
  http://127.0.0.1:8000/metrics
```

Without a configured metrics Secret it is anonymous and startup warns. Use a
Secret and/or network isolation before exposing the default `0.0.0.0` listener.
Metric ownership, bounds, and names are in
[Prometheus metrics](prometheus-metrics.md).

## Stop, restart, and replace

The application hard shutdown deadline defaults to 300 seconds. The Compose
default gives Docker 330 seconds and sends SIGTERM:

```bash
docker compose --env-file .env stop --timeout 330
docker compose --env-file .env up -d
```

Configuration is read only at startup. After changing only the selected YAML,
repeat the offline validation and explicitly restart Cyder. Bind-mounted file
contents do not change Compose's service configuration hash, so `up -d` alone
can leave the existing process running with the old configuration:

```bash
docker compose --env-file .env restart --timeout 330 cyder-api
```

After changing `.env` or an image reference, repeat the offline validation and
recreate Cyder to apply the new service configuration. Force recreation also
applies any accompanying YAML changes:

```bash
docker compose --env-file .env up -d --force-recreate --timeout 330 cyder-api
```

If `shutdown.total_timeout_seconds` is increased, also increase
`CYDER_STOP_GRACE_PERIOD` and the explicit CLI timeout. Do not let Docker's
short default kill the process during persistence drain. Ordinary stop,
upgrade, and rollback never use `down -v`, volume deletion, or database reset.

## Direct Docker run for the minimal layout

Stop the Compose Cyder service before using the same bind mount. The following
is equivalent to the minimal service defaults and keeps the container for
restart:

```bash
CYDER_IMAGE_REF=cyderhub/cyder-api:latest
docker run --detach --name cyder-api \
  --user "$CYDER_RUNTIME_UID:$CYDER_RUNTIME_GID" \
  --restart unless-stopped \
  --stop-signal SIGTERM \
  --stop-timeout 330 \
  --publish 8000:8000 \
  --env CYDER_MANAGER_AUTH_BROWSER_ORIGIN=http://127.0.0.1:8000 \
  --mount "type=bind,src=$CYDER_HOST_DATA_PATH,dst=/data/cyder" \
  "$CYDER_IMAGE_REF"
```

Use `docker stop --time 330 cyder-api` for a graceful stop and `docker start
cyder-api` for an unchanged restart. After stopping, `docker rm cyder-api`
removes only the container; the explicit host bind remains. Never start the
Compose and direct-run containers concurrently against the same data path.

## Diagnostics

Use bounded, targeted checks; do not dump expanded Compose configuration,
container environments, `.env`, YAML, auth material, or Artifact bodies.

```bash
docker compose --env-file .env ps
docker compose --env-file .env logs --tail 200 cyder-api
sudo stat -c '%a %u:%g %n' "$CYDER_HOST_DATA_PATH" \
  "$CYDER_HOST_DATA_PATH/config" "$CYDER_HOST_DATA_PATH/config/config.yaml"
```

Common failure boundaries:

- `permission denied`: data/config directories must be 0700 and YAML 0600,
  owned by the effective `CYDER_USER`.
- configuration invalid: rerun the isolated `check config`; an unknown field is
  a warning, while a recognized invalid or retired field prevents startup.
- PostgreSQL or Redis unavailable: verify dependency health and that `.env`
  credentials exactly match the YAML URLs. Runtime State must not silently fall
  back because the full YAML sets `fallback_to_memory: false`.
- Artifact startup failure: verify the private Bucket exists and the endpoint,
  region, access key, Secret, versioning, Object Lock, Lifecycle, and namespace
  meet the S3 preflight contract.
- Manager `403/1461`: verify exact Origin and required Auth headers. Trusted
  proxy CIDRs affect client-IP attribution only; they never authorize Origin.

Public access requires an administrator-managed HTTPS reverse proxy and public
domain. Preserve the browser's real Origin, keep Manager UI/API same-origin,
and do not infer authorization from Host or forwarding headers. This repository
does not provide or validate an Nginx/Caddy configuration.

## Current User console and Group-access upgrade

The paired SQLite/PostgreSQL chain has **22 ordered steps**. Current startup accepts
the supported contiguous 16- through 22-step registration, plus empty
databases; it migrates a supported source through all pending steps in one
transaction. Rehearse the exact binary and selected YAML on a disposable
restored copy before live startup. Stop new proxy/browser traffic and all old
writers, take a native database backup with the selected YAML, JWT/encryption
Secrets, Artifact and cache namespaces and matching old binary/image, and
verify an isolated restore. Run `cyder-api check config` against the proposed
configuration. The new Key limit is a dedicated database policy, **not** a
YAML or environment override; do not add one to the three configuration
layers.

Step 20 adds encrypted User sensitive-content policies and immutable request
summaries, with no rules enabled by default. Include saved policies in native
database backups and preserve the matching Secret key. Startup key rotation
validates every saved policy, including disabled ones; an invalid policy stops
startup rather than disabling protection. Check the personal page, offline
preview, current-request restoration and historical null summary in rehearsal.
Policy encryption does not encrypt existing Local/S3 Artifact bodies. See
[Sensitive content](sensitive-content.md).

Step 21 adds fixed admin/manager/user roles and all-identity TOTP without
changing User/Key/wallet/Group identities, existing bindings or immutable facts;
its migration itself does not revoke browser sessions. Only admin performs
manager ↔ user conversion or clears another manager/user's TOTP with a separate
one-use scope and both expected revisions. Each command revokes the target's
browser sessions/challenges/tickets; role conversion preserves its binding,
while TOTP clear destroys its recovery codes. The unique admin stays enabled
and cannot be converted/deleted. Password reset preserves TOTP.

Historical step 22 reset rebuildable personal statistics; step 27 removes the approved statistics/cost derived layers. Current reads use retained facts directly with explicit missing-money and quality coverage. There is no statistics rebuild, projection worker or USD backfill command. See [accounting](home-usage-accounting.md), [personal console](user-console.md) and [permissions](user-foundation.md).

After migration, compare User/Key counts, ownership, wallets, Group/default
rows, policy value/revision and immutable request, usage, cost and settlement
facts against the rehearsal. Existing Users have no Group membership; retained
per-Key model ACL rows are inactive for current authorization. Configure and
assign enabled Groups before allowing downstream model calls. Verify one
direct and one Logical request per intended access pattern, all four public
protocol families as applicable, User-scoped model directory, historical
record reads and Key-authenticated wallet balance. Select an enabled default
Group only if future new Users should join it; changing or clearing the
default never backfills existing Users. Disabling or deleting the selected
default clears its reference, but retained memberships remain. That change can
remove or expand access because the Group's rules no longer contribute, so
inspect affected Users and set the replacement before restoring traffic.

The global Key limit starts at **5** non-revoked Key roots per User. Migration
and later limit reductions do not revoke or disable existing Keys. If a User
has more than the limit, issue and rotation/secret replacement are blocked
until the administrator raises the limit or a Key is revoked. At the limit,
issue is blocked but rotation remains available. Revocation releases capacity.
An uncertain one-time secret response must be resolved by listing the current
Key state before a manual retry; a lost secret cannot be recovered through
self API and requires rotation or revocation after inspection. The Manager's
separate reveal/set-secret functions remain administrator-only.

There is no in-place down migration. Before new traffic, rollback restores the
complete backed-up database/configuration/binary/Artifact/cache set. After
new traffic, preserve the new database and all new request and ledger facts;
repair forward instead of restoring an old snapshot over them. See
[User console](user-console.md), [User foundation](user-foundation.md) and
the [self account OpenAPI](openapi/self-account.openapi.yaml).

## Historical User login and fixed-route upgrade (step 18)

The paired SQLite/PostgreSQL chain had **18 ordered steps** at this stage. Step 18
accepts the supported 16-step source, the 17-step User-foundation source, or
an already upgraded 18-step database; it does not accept arbitrary intermediate
schema versions. Stop new proxy and browser traffic and all old writers. Back
up the native database, selected YAML and encryption/JWT Secrets, Artifact
namespace, cache namespace, and matching old image as one recovery set.
Verify the backup can be restored in isolation, then run the new binary and
configuration against a disposable copy before switching the live service.

Remove `base_path` and `CYDER_BASE_PATH` from the selected configuration and
environment. If the old public origin changes, set
`manager_auth.browser_origin` or its existing allowlisted environment override
to the exact new browser origin. Confirm `wallet.default_currency` (USD by
default; CNY may be selected) before the first new wallet is created. Run
`check config` against the proposed YAML, update the Compose probe to
`/api/ready`, and validate `/api/health`, `/api/ready`, `/app/login`, the
administrator `/app/admin` route, and `/ai/*` proxy behavior on the isolated
copy. `/metrics` stays at the listener root with its dedicated optional Bearer
credential.

Step 18 creates a fixed `admin` User with a zero wallet and retains the old
administrator password verifier, TOTP state, and recovery codes. Old Manager
browser sessions are intentionally invalid: sign in again as username `admin`
with the existing password and TOTP/recovery proof. Existing ordinary Users
have no password until the administrator explicitly initializes each one from
Users. New Users receive a generated password only in the successful create
response. Compare User/Key counts, wallet balances and currency, User/Key
ownership, immutable usage/cost/settlement facts, and a complete downstream
request before reopening traffic. Existing API Keys do not need reissue.

There is no in-place down migration. **Before new traffic**, a rollback restores
the complete backed-up database/configuration/binary/Artifact/cache set.
**After new traffic**, stop admission and preserve the new database and all
new facts; restoring the old snapshot over them would lose requests and ledger
history. Recovery then requires a separately validated forward repair.

## Historical User foundation upgrade

The earlier paired SQLite/PostgreSQL chain had 17 ordered steps. User
foundation is step 17 after the accounting, USD and statistics steps. Stop
all proxy writers, take a native database backup and verify restoration to a
separate instance before starting the new binary. Keep the selected YAML,
Secret encryption keys, Artifact namespace, cache namespace and matching old
binary/image with that backup. After migration, verify migrated Users and
subordinate Keys, User wallet balances, Key-authenticated balance reads,
User admission/settlement, Request Record attribution and User statistics
before restoring traffic. An old 16-step binary rejects the upgraded
migration marker. Before new traffic, rollback restores the full pre-upgrade
set; after new traffic, stop admission and use a validated repair that
preserves every new request and ledger fact. See [User foundation](user-foundation.md) for the current
operator sequence and its SQLite/PostgreSQL rehearsal evidence.

## Historical R10.2 retained-data upgrade and rollback

R10.1 is the base migration, followed by the R10.3 and R10.2 increments. A new
database runs the complete chain; an existing R10.1 or R10.3 database runs its
pending increments, and a current R10.2 database has no pending work. Startup
accepts only an empty registration or a contiguous prefix of this chain and
applies all pending migrations in one outer database transaction.

The transition retains Manager credentials, sessions, TOTP recovery codes,
every API key and its lifecycle, ACL, and quota state, Provider configuration
and credentials, Models, Logical Models, Request Patches, pricing adjustments,
FX state, and credit-account balances and non-request transactions. Models and
Logical Models are converted to the R10.2 capability and target contracts.

R10.3 request, Evidence, Usage, Cost, settlement, Artifact metadata, metric, and
analysis data are removed and their R10.2 structures are rebuilt. R10.3 Pricing
V1 Rate Cards are also removed because they cannot be interpreted as R10.2
Pricing V2 cards. A retained `METERED` model remains `METERED`, with no Rate Card
binding; create and bind its R10.2 Rate Card before reopening traffic.

Before upgrading, stop every old writer and back up the complete environment:
database, selected YAML, Artifact tree or S3 prefix, cache namespace, and the
matching binary or image. Run `cyder-api check config` against the proposed
R10.2 YAML, then start the new binary against the same database. Use fresh
Artifact and cache namespaces for the rebuilt request-derived domains.

After startup, verify Manager password and TOTP or recovery access, exercise an
existing downstream key through a complete proxy request, and inspect the new
V17 Evidence, Usage V2, CostFact V4, Settlement V2, debit, and applicable
Artifacts before reopening traffic.

The migration cannot be downgraded in place. Rollback restores the old binary,
YAML, complete pre-upgrade database backup, Artifact namespace, and cache
namespace as one environment. Do not merge facts created after the upgrade
into the old environment. The complete sequence is in
[`docs/r10.2-operator-cutover.md`](r10.2-operator-cutover.md).

## Data and backup responsibility

| Data | Owner and backup boundary |
| --- | --- |
| SQLite/PostgreSQL | Administrator; use filesystem-safe SQLite or PostgreSQL-native backups |
| Local Artifacts | Administrator; back up the Local object tree with filesystem tooling |
| S3 Artifacts | Object-storage administrator; provide persistence and backup outside Cyder |
| Redis | The full layout enables AOF, but this is not a zero-loss or cross-media consistency guarantee |
| `.env`, YAML, `.cyderpc`, passphrases | Sensitive operator material; restrict access and keep Portable package/passphrase separately |

Cyder does not guarantee a point-in-time-consistent backup across database,
Redis, and Artifact media. It adds no retention policy, cleanup command,
automatic object migration, or application-level restore utility.

For the consolidated Manager, Secret, outbound, Artifact, scan, and real
browser acceptance checklist, see
[Security hardening and acceptance](security-hardening.md).

## Current database upgrade

Current31 has43 business tables/401 columns/max30, native V24 writes/reads and
ten supervised owners. Core request/data/tool/Artifact columns are30/28/26/14.
Before any replacement, follow the
[matched upgrade/recovery guide](database-refactor-phase3-upgrade.md).
Step31 requires an empty Source30 tool table and compatible saved per-request
USD; it converts V22/V23 explanation JSON to V24 while retaining entity/version,
wallet/ledger/plan/session/Secret/Artifact-body ownership. It does not rerate,
post a debit or repeat historical28/29 resets. Do not delete tools to bypass
the guard. Rehearse the actual source in a private clone.

For prefixes crossing30, old in-flight notification acceptance may remain
unknown; stop/join before switching. Preserve the complete matching program/UI/
YAML/Secrets/DB/object set. Exact PostgreSQL catalog recovery requires verified
physical backup/WAL. Isolated tests imply no deployment or business migration.

## Historical facts-only upgrade (step 27)

At the frozen step-27 boundary, the paired chain had 27 ordered steps. Empty databases and supported contiguous 16–27-step sources use ordinary startup migration. Step 27 drops only the approved 29 derived tables, each backend's nine summary triggers and nine PostgreSQL functions; it adds three nonunique wallet/FX indexes. The 85 retained business tables (maximum 28 columns), all source/financial/identity facts, current wallet state and the two Transform diagnostic projections remain intact. New terminal transactions save applicable USD atomically; no historical USD scan is available.

Before replacing the container, remove retired fields from the selected YAML: `metrics.enabled`, `rollup_bucket_seconds`, `ingest_batch_size`, `reconciliation_batch_size`, `request_record_query_fallback_enabled`, `reconciliation_worker_interval_seconds`, `reconciliation_worker_recent_window_seconds`, `reconciliation_worker_safety_lag_seconds` (all under `metrics`), and the entire `cost_analysis` reconciliation block. These fields now fail validation, even if false/empty/null. `metrics.provider_runtime_default_window_seconds` remains supported. Set `query_read.timeout_seconds` only if overriding its 300-second program default; an explicit value remains authoritative.

Stop admission and the old container, preserve a tested complete database/configuration/Secrets/Artifact recovery set with the matching old image, then use the normal Compose image replacement and startup. Run the supported read-only `check config` against the proposed configuration before serving; it does not test database/Provider reachability or migrate anything. No manual SQL, down migration or special upgrade CLI is required. Confirm readiness, session/roles, retained facts and wallet, statistics/records, the fixed 12-task catalog and admin performance export before reopening traffic.

The old 26-step image cannot open the new 27-step database. Before new traffic rollback restores the complete pre-upgrade set; after new traffic preserve the new database and repair forward so new request/ledger evidence is not lost. Portable Config remains unavailable and cannot supply a backup or rollback.

Performance files default to `/data/cyder/logs/performance`, already inside both layouts' whole-data-directory bind mount. Keep ownership/0700 directories/0600 files with the selected service account. Default collection, retention/rotation, loss semantics and the admin UTC-range download procedure are in [performance logs](performance-logs.md). Container replacement must keep this mount to preserve previous boot sources. Local build and upgrade/export/restart exercises are development evidence; no production deployment has been performed.

Local HTTP browser origins require the actual TCP peer to be loopback. A Linux Docker bridge presents its bridge peer, so publishing only to 127.0.0.1 does not satisfy that authentication rule. Use operator-owned HTTPS termination with the exact configured HTTPS origin, or a local Linux host-network rehearsal bound to `CYDER_HOST=127.0.0.1` and the chosen `CYDER_PORT`. The local upgrade evidence used the latter; it did not relax origin or peer validation. Do not expose that rehearsal listener publicly.
