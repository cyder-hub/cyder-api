# Security Hardening and Acceptance

This is the living security operations contract for the single-administrator
Cyder gateway. It records the active 1.0-pre-release boundaries after R9.7;
the detailed execution evidence and risk adjudication remain in
[`task/r9.7-security-hardening.md`](../task/r9.7-security-hardening.md).

## Supported security baseline

- Portable Config supports exactly Container V1 carrying Resource V2.
  Resource V1 has no production reader, converter, compatibility switch, DTO,
  or UI path. Both database loaders apply the paired R9.7 increment and remove
  only V1 receipts while preserving V2 receipts.
- Cyder is one administrator operating one gateway. Manager sessions and
  downstream API keys are different trust domains; there is no RBAC, tenant,
  team, workspace, or end-user portal.
- Stable Secrets come from the selected mode-0600 YAML. They are encrypted at
  rest where their domain requires it, are never added as general environment
  overrides, and are revealed only by an explicitly authorized command.
- Public proxy execution still selects one target and makes at most one real
  upstream call. Security hardening does not introduce retry, fallback,
  circuit, replay, WAF, or a generic outbound-policy subsystem.
- Request/Usage/Cost Evidence and Artifact metadata remain immutable business
  facts. R9.7 adds no retention, deletion, or application-level backup system.

## Manager browser and authorization boundary

For a non-loopback deployment, terminate TLS and configure the exact HTTPS
origin in `manager_auth.browser_origin` or the one allowlisted
`CYDER_MANAGER_AUTH_BROWSER_ORIGIN` override. Manager UI and API stay
same-origin and never emit CORS allow headers. State-changing or
Cookie-consuming Auth requests require the exact Origin, same-origin Fetch
Metadata, JSON content type, and `X-Cyder-Manager-Auth: 1` before credentials
or request bodies are processed.

The production mediator cookie is Secure, HttpOnly, SameSite=Strict, has no
Domain attribute, and is scoped to `<base_path>/manager/api/auth`. It carries
no Access or Refresh JTI. Refresh material remains server-side; Access tokens
and five-minute `secret_governance` grants exist only in page memory. Do not
put either in LocalStorage, SessionStorage, IndexedDB, URLs, logs, screenshots,
or cross-tab message payloads.

Authorization is intentionally operation-specific:

| Operation | Required authorization |
| --- | --- |
| Manager list/detail/status and RequestRecord queries | Current Manager session |
| Artifact metadata, content view, and raw download | Current Manager session only |
| Portable Inspect | Current Manager session; no package passphrase and no decryption |
| Portable Export, Preview, and Apply | Current session plus non-expired `secret_governance` reauthentication |
| API-key create/rotate/reveal/delete and Provider credential reveal | Current session plus non-expired `secret_governance` reauthentication |
| Ordinary non-secret mutations | Current Manager session unless their own contract states otherwise |

Artifact content deliberately does **not** require the secret-governance
grant. Adding that prompt would couple evidence access to an unrelated Secret
mutation boundary and would regress the current Manager API and Record UI.
Anonymous or revoked sessions still receive a no-store authentication failure.

All Manager API statuses are `Cache-Control: no-store`. Manager HTML, static
assets, API errors, and fallbacks also receive the fixed CSP, frame, MIME,
referrer, and permissions headers documented in
[Web security and client identity](web-security-client-identity.md).

## Secret, identity, and transaction rules

- Manager password/TOTP changes, API-key credential changes, Provider
  Credential changes, and encryption-key startup rotation must commit or roll
  back as their owning database transaction defines. Cancellation after a
  committed credential change cannot suppress epoch publication or cache
  invalidation.
- Root/Version/Credential child records are always checked against their owner.
  Cross-owner IDs, stale revisions, stale caches, disabled credentials, and
  revoked sessions fail closed before a business side effect.
- Secret encryption uses its domain-specific AAD and random nonce. Startup
  current/previous rotation is all-or-nothing; remove the previous key only
  after one successful startup. Logs, Debug values, normal DTOs, configuration
  reports, and errors expose only bounded classifications or masked metadata.
- Portable Preview is stateless. Apply rechecks the same encrypted package,
  expected identifiers/fingerprint, clean target, dependency graph, and
  absolute expiry in one SQLite `BEGIN IMMEDIATE` or PostgreSQL `SERIALIZABLE`
  transaction. Imported IDs and encrypted Secret tuples are target-local.

## Outbound and Artifact boundaries

Provider and S3 destinations use their typed configuration owners. URLs reject
unsupported components, operation paths are joined by the protocol owner, and
authentication headers/query values are applied only after the final target is
known. Every shared HTTP client disables process-environment proxy discovery;
only an explicit validated YAML proxy may be installed. Credential-bearing
requests do not follow redirects.

Artifact capture preserves application bytes and can therefore contain highly
sensitive prompts, tool input, media, or Provider error bodies. Gzip is not
encryption. Local storage uses directory-relative, no-follow operations and
private permissions; S3 uses a dedicated, preflighted namespace and never
returns a presigned URL. The browser receives content only through the Manager
session route, removes temporary anchors, revokes Object URLs, and clears
cancelled or superseded state.

See [Request payload Artifacts](request-payload-artifacts.md) for the complete
storage and read-integrity contract.

## Deployment checklist

1. Pin the exact Cyder and dependency images. Prepare data/config directories
   as 0700 and Secret-bearing YAML/operation files as 0600 under the numeric
   service uid/gid.
2. Replace every public example dependency password before first startup and
   synchronize the matching YAML manually. Do not inject `.env` into Cyder.
3. Run `cyder-api check config` in the final image with no network, a read-only
   root filesystem, and the final numeric user. A valid result proves local
   configuration only, not dependency or Provider reachability.
4. Expose only Cyder. Keep PostgreSQL, Redis, and MinIO internal. For a public
   Manager endpoint, terminate TLS, preserve the real browser Origin, and use
   the production cookie path/origin contract.
5. Use a dedicated private Local root or S3 bucket/prefix. Internal HTTP S3 is
   allowed only on a trusted isolated network and still requires SigV4 and the
   normal integrity/redirect protections.
6. Give Docker's stop timeout enough time for the configured global shutdown
   budget. Never use volume deletion as an upgrade, rollback, or password reset.

The full deployment procedure is in [Docker deployment](deployment.md).

## Local security verification

These repository scripts are local release evidence tools; R9.7 does not add
them to CI. Run them with `rtk` as the outer command runner. Reports may contain
component names, counts, versions, paths, and hashes, but never finding source
lines, Secret matches, credentials, Cookie values, package contents, or
Artifact bodies.

```bash
CYDER_R97_IMAGE_REF='set this to the locally built immutable validation image'

rtk python3 scripts/r97-security-scan.py \
  --image "$CYDER_R97_IMAGE_REF" \
  --output-dir /tmp/cyder-r97-scan

rtk python3 scripts/r97-security-runtime.py \
  --layout both \
  --image "$CYDER_R97_IMAGE_REF" \
  --output-dir /tmp/cyder-r97-runtime \
  --keep-for-browser

rtk node front/tests/browser/r9-7-security-smoke.mjs \
  --environment /tmp/cyder-r97-runtime/browser-environment.json

rtk python3 scripts/r97-security-runtime.py \
  --cleanup \
  --output-dir /tmp/cyder-r97-runtime
```

The scanner returns a findings exit code when a scan completed with findings;
that is distinct from a tool failure. Review the structured result and the
risk register instead of hiding the exit status. The runtime cleanup validates
its manifest schema, run/output identity, Compose project prefix, and fixture
PID start identity before it removes owned resources. It is safe to repeat.

The browser environment file is mode 0600 and intentionally contains temporary
test credentials. It must stay outside the repository, must not be attached to
an issue, and is removed by cleanup. Only the low-sensitivity runtime/browser
reports and deliberately body-free screenshots may be retained.

## Accepted and deferred risk

- The user explicitly accepted the applicable High/Critical findings in the
  pinned MinIO OSS image for this R9.7 delivery. The findings remain visible;
  no scanner suppression, allowlist, false fixed-version claim, or product
  downgrade was added. Revisit when MinIO OSS publishes an applicable fixed
  image or the deployment storage decision is reopened.
- On 2026-09-14 the user accepted the documented retained findings for this
  delivery: three Rust maintenance/unsoundness notices (`bincode`, `paste`,
  and an `lru` path whose affected operation is not called), 42 PostgreSQL
  Medium/Low/Unknown image findings, and 76 `mc` Medium/Low/Unknown image
  findings. They remain maintenance inputs rather than hidden passes; revisit
  them when compatible dependency/image updates ship or the deployment/call
  boundary changes.
- R9.8 still owns stepped concurrency, SQLite burst contention, long streams,
  slow clients, dependency faults, resource-pressure behavior, and soak. The
  short real-deployment acceptance here is not capacity evidence.
- R9.10 still owns the final public-contract and Schema freeze. R9.11 still
  owns the actual final pre-1.0 rebase, unique formal baselines, release
  metadata/signing workflow, and source-to-release-image consistency.
- Manager authentication hardening remains bounded to the current single-admin
  model. Do not infer RBAC, user management, teams, workspaces, a security-audit
  product, generic SSRF policy, or a WAF from this work.

## Reporting a suspected regression

Record only the affected surface, stable error/status, build identity, database
and Artifact backend class, and a bounded reproduction. Do not attach expanded
Compose output, YAML, `.env`, Portable packages/passphrases, raw scan matches,
authorization/query credentials, Cookie values, request bodies, Artifact
content, or full SDK errors. Preserve the original environment privately until
the owner-specific transaction, cache, network, or object-store boundary is
understood.
