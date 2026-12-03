# Security Hardening and Acceptance

This document defines the security boundaries of the single-administrator
Cyder gateway with fixed admin, manager and user browser identities.

## Supported security baseline

- Cyder has one immutable admin, fixed manager delegates and ordinary users.
  Browser sessions and downstream API Keys are separate trust domains; the
  closed per-operation permission matrix is not editable RBAC. Personal
  surfaces are User-bound; there are no tenants, teams or workspaces.
- Stable Secrets come from the selected mode-0600 YAML. They are encrypted at
  rest where their domain requires it, are never added as general environment
  overrides, and are revealed only by an explicitly authorized command.
- Public proxy execution still selects one target and makes at most one real
  upstream call. Security hardening does not introduce retry, fallback,
  circuit, replay, WAF, or a generic outbound-policy subsystem.
- Request/Usage/Cost Evidence and Artifact metadata remain immutable business
  facts. Backup and retention remain operator responsibilities.

## Manager browser and authorization boundary

For a non-loopback deployment, terminate TLS and configure the exact HTTPS
origin in `manager_auth.browser_origin` or the one allowlisted
`CYDER_MANAGER_AUTH_BROWSER_ORIGIN` override. Manager UI and API stay
same-origin and never emit CORS allow headers. State-changing or
Cookie-consuming Auth requests require the exact Origin, same-origin Fetch
Metadata, JSON content type, and `X-Cyder-Auth: 1` before credentials
or request bodies are processed.

The production mediator cookie is Secure, HttpOnly, SameSite=Strict, has no
Domain attribute, and is scoped to `/api/auth`. It carries
no Access or Refresh JTI. Refresh material remains server-side; Access tokens
and five-minute `secret_governance` grants exist only in page memory. Do not
put either in LocalStorage, SessionStorage, IndexedDB, URLs, logs, screenshots,
or cross-tab message payloads.

Authorization is intentionally operation-specific:

| Operation | Required authorization |
| --- | --- |
| Operational records/statistics and saved Artifact metadata/body/download | Current admin or manager according to the fixed matrix |
| Performance-log collection settings and export | Current admin session |
| Provider/Model/Logical/Request Patch/pricing/Group and membership operations | Current admin or manager session and normal owner/revision guards |
| Upstream credential plaintext reveal | Current admin or manager plus own one-use secret_governance approval |
| Account/role/other-User TOTP, wallet/plan/limits/Key and Key-count governance | Current admin; protected commands additionally require their independent approval scope |
| Formal diagnostics and saved Provider checks | Admin or manager execution under the verified management identity |
| Own console/Keys/password/TOTP/recovery | Current enabled User and self ownership; protected actions use self reauthentication scopes |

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
  current/previous rotation follows each domain's validation and persistence
  contract; remove the previous key only after one successful startup. Logs, Debug values, normal DTOs, configuration
  reports, and errors expose only bounded classifications or masked metadata.
- All enabled identities may maintain and recover their own TOTP. Role
  conversion preserves the binding and User ownership, but revokes the target's
  browser sessions/challenges/tickets. Admin TOTP clear removes another
  manager/user's binding and recovery codes; password reset preserves TOTP.
  Dual revisions and independent one-use scopes protect these commands. See
  [fixed identity permissions](user-foundation.md#fixed-browser-identities-and-permissions).
- Personal records never return Artifact bodies, Provider messages or internal
  wallet adjustment notes. Closed error categories/actions and current read
  reasons localize safe guidance; manual contact uses only an owned record's
  actual Request ID. Guidance never dispatches inference or sends notifications.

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

Use `scripts/security-scan.mjs` to scan the current dependency locks, source,
reachable Git history and deployment images. Its reports retain component
identities, counts and hashes while excluding Secret matches and source lines.
A completed scan with findings and a failed scan tool have distinct exit codes.
MinIO is an external dependency. Its optional scan results are informational;
they are not a Cyder acceptance gate or a security guarantee. MinIO verification
covers availability and the gateway's S3 transport and Artifact contracts.

```bash
node scripts/security-scan.mjs \
  --image 'locally-built-immutable-image-reference' \
  --output-dir .tmp/security-scan
node front/tests/browser/console.mjs
```

The browser suite creates private synthetic configuration and independent
fixture processes, then closes those processes and removes their profiles.

## Reporting a suspected regression

Record only the affected surface, stable error/status, build identity, database
and Artifact backend class, and a bounded reproduction. Do not attach expanded
Compose output, YAML, `.env`, private backups, raw scan matches,
authorization/query credentials, Cookie values, request bodies, Artifact
content, or full SDK errors. Preserve the original environment privately until
the owner-specific transaction, cache, network, or object-store boundary is
understood.
