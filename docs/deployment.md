# Single-instance Docker deployment

Install into a fresh SQLite database or empty PostgreSQL public schema and independent empty Artifact, Redis and performance-log locations. SQLite and PostgreSQL share 43 business tables and 386 columns. The base `20261106000000` is followed by diagnostic accounting migration `20261203000000`. Startup seeds `fx.automatic_enabled`, `user.default_group_id` and `user.max_keys_per_user`. Initialize the first admin through the browser. Keep the database when upgrading. Startup applies pending migrations in order and commits their history and changes together. A gap or an unknown version stops startup.

The first release starts a new migration history. Provision an empty database for the first install and let Cyder create the migration table. Later releases reuse that history.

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
The image sets `CYDER_CONFIG_PATH=/data/cyder/config.yaml`. Local paths resolve beside that YAML, and
`CYDER_LOG_THIRD_PARTY_DEBUG` affects process logging; neither is a config field
override. Only the five allowlisted field overrides are read. Unknown YAML keys are warnings; recognized invalid values fail. Routes are fixed at `/app`, `/api`, `/ai`, plus the independent optional `/metrics`.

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
| MinIO | `ghcr.1ms.run/netvark/minio@sha256:14cea493d9a34af32f524e538b8346cf79f3321eff8e708c1e2960462bd8936e` |
| MinIO client | `ghcr.1ms.run/netvark/mc@sha256:a7fe349ef4bd8521fb8497f55c6042871b2ae640607cf99d9bede5e9bdf11727` |

Deployment and CI use the same MinIO RELEASE.2025-09-07T16-13-09Z image and digest. GitHub runners pull directly from GHCR. The [netvark community mirror](https://github.com/netvark/minio-docker-build/blob/main/mirror-tags.txt) preserves the upstream manifest; [毫秒镜像](https://1ms.run/guide/temp) proxies its public GHCR images for deployment. The client image uses the same public proxy. MinIO is an external dependency: Cyder checks its availability and S3 compatibility, and does not provide a MinIO security guarantee or use its scan findings as an acceptance gate. Verify registry access for the exact images selected; see [security verification](security-hardening.md). This guide does not deploy or replace an image automatically.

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

For the full layout, fill in the three required passwords in `.env` first, as described under [Complete-layout credentials](#complete-layout-credentials).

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
it at `/data/cyder`. The host instance directory contains `config.yaml` and a separate `data/` subdirectory. With the default bind source, these are `./data/config.yaml` and `./data/data/` on the host.

Select the runtime identity, create the private data tree, and install the YAML
example for a new deployment. Change these two shell values when `CYDER_USER`
is overridden:

```bash
CYDER_RUNTIME_UID=1000
CYDER_RUNTIME_GID=1000
sudo install -d -m 0700 -o "$CYDER_RUNTIME_UID" -g "$CYDER_RUNTIME_GID" \
  "$CYDER_HOST_DATA_PATH" "$CYDER_HOST_DATA_PATH/data"
sudo install -m 0600 -o "$CYDER_RUNTIME_UID" -g "$CYDER_RUNTIME_GID" \
  config.example.yaml "$CYDER_HOST_DATA_PATH/config.yaml"
```

Verify the required `db_url` in the selected YAML. The minimal layout uses `./data/db/cyder.sqlite` and the full layout selects the Compose PostgreSQL service.

Generate the two required Cyder Secrets and place them in
`$CYDER_HOST_DATA_PATH/config.yaml`; do not paste command output into
logs or commits:

```bash
openssl rand -base64 48
openssl rand -hex 32
```

The first value replaces `jwt_secret`; the second replaces
`secret_encryption.encryption_key`. Changing `jwt_secret` invalidates all browser sessions. Encryption rotation uses the new current key plus
`previous_encryption_key` for one successful startup as documented by the
tracked [complete configuration reference](../config.example.full.yaml).
`wallet.default_currency` defaults to USD for new wallets; set it to CNY in
YAML if that is the desired new-user default. Existing wallet currencies do
not change. Neither currency nor these Secrets have environment overrides.

### Complete-layout credentials

Set the three required dependency passwords in the full layout’s `.env` before running any Compose command. Generate each value independently with:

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
  --mount "type=bind,src=$CYDER_HOST_DATA_PATH/config.yaml,dst=/data/cyder/config.yaml,readonly" \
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
MC_IMAGE_REF=ghcr.1ms.run/netvark/mc@sha256:a7fe349ef4bd8521fb8497f55c6042871b2ae640607cf99d9bede5e9bdf11727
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
`/api/admin/*` by itself. Admin creates Users at `/app/admin/user`; creation returns a random password once. Copy it before closing. After an uncertain creation/reset response, inspect the current User/revision before explicitly resetting; do not replay the mutation automatically. Admin and fixed managers manage Groups and memberships, while wallets, plans, shared admission limits, Keys and the global Key limit remain admin-owned. All identities use their own six personal pages plus Profile under `/app/account`. The personal Home copies aggregate and protocol-specific `/ai` base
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
short default kill the process during persistence drain. Ordinary stop, restart and replacement never use `down -v`, volume deletion, or database reset.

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
  "$CYDER_HOST_DATA_PATH/data" "$CYDER_HOST_DATA_PATH/config.yaml"
```

Common failure boundaries:

- `permission denied`: data/config directories must be 0700 and YAML 0600,
  owned by the effective `CYDER_USER`.
- configuration invalid: rerun the isolated `check config`; an unknown field is
  a warning, while a recognized invalid value prevents startup.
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
and do not infer authorization from Host or forwarding headers. Compose does not provision or validate an external reverse proxy.

## Initial inputs and independent data locations

Use an unused data directory owned by the service identity. Relative database, Local Artifact and performance paths follow the selected YAML directory. Verify absolute paths and external service locators independently. Never initialize by overwriting, clearing or relabelling an existing installation.

| Resource | New-install requirement |
| --- | --- |
| SQLite/PostgreSQL | Empty selected database/public schema. Startup atomically owns DDL, migration registration, three current settings and the initial FX fact when required. |
| Local Artifact | Independent empty private root; no adoption or cleanup of other objects |
| S3 Artifact | Dedicated private bucket with an independent empty nonoverlapping prefix, satisfying the authoritative preflight |
| Redis | Unused prefixes for both configured Catalog/cache and Runtime State consumers; do not scan/delete another namespace or run FLUSHDB |
| Performance files | Dedicated private directory, default `./data/logs/performance` beside the selected YAML |
| YAML/Secrets | Explicit current configuration and fresh intended keys; no package/migration import or generated Secret fallback |

After admin bootstrap:

1. Set manager browser origin and trusted proxies for the real deployment; verify same-origin login and role boundaries.
2. Create Providers with current Source/API configuration and encrypted credentials, then saved physical/Logical Models with explicit capabilities.
3. Verify the committed effective USD/CNY fact. Startup supplies the global `PRESET` ratio of 72691/10907 CNY per USD when the FX table is empty. Every dispatch requires an effective fact. A later effective ECB or manual rate can take over.
4. Bind price cards/calendars and choose wallet/cost participation deliberately. New scenes start `COST_ONLY` with no card; missing prices are Unknown.
5. As admin or manager, run a bounded formal diagnostic against a saved target. Verify the management initiator, upstream credential, usage and applicable cost in Records. A fresh installation can run this check before issuing a Key, crediting a wallet or refreshing FX over the network.
6. For consumer traffic, configure Groups and model access, create Users, set User admission, wallet and plan policy, then issue subordinate Keys.

Upstream model discovery is a normal bounded administrator read with explicit import selection. Business record/Artifact/performance downloads remain available; none is an installation migration/export package. See [identity](user-foundation.md), [models](model-management.md), [pricing](periodic-pricing.md), [FX/money](request-cost-usd.md) and [diagnostics](model-diagnostics.md).

## Backup, restore and acceptance

Operate one Cyder process against a database/Artifact namespace. Stop new traffic and quiesce owned writers before a consistent backup. Preserve the matching program/image and UI, database with registration/constraints/functions/triggers, selected YAML, JWT/encryption material and complete Artifact objects. Follow the database's native backup procedure and prove an isolated restore before relying on it. Dependency accounts, access policies, private file ownership and monitoring/log retention have their own operator responsibility.

Restoring a snapshot cannot merge later requests, debits, adjustments, plans or account changes. Use a matching binary for a restored database. To upgrade a restored installation, start the newer release with its existing data locations so it can apply pending migrations.

Acceptance checks liveness/readiness, actual database and both configured Redis consumer states, saved Artifact readability, one governed local test call and exact single debit, current login/role isolation, and ordered SIGTERM shutdown. Readiness observes database/Evidence ownership and is not a proof of every external service or credential. Offline configuration checks and isolated mock/MinIO tests do not establish production reachability, paid upstream behavior or image vulnerability clearance.

Million-scale datasets are `SKIPPED_NOT_REQUIRED`. Use [current correctness gates](backend-architecture.md#verification) and the [fixed benchmark contract](../benchmarks/contract.md); raw baseline observations are not production capacity certification.
