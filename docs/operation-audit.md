# Durable operation audit

Management operation records are an append-only durable domain, separate from ordinary best-effort Manager logs and immutable request/financial Evidence. The current SQLite/PostgreSQL chain has 29 steps. Historical steps 23/27/28 retain their frozen audit boundaries; step 29 preserves audit rows and payload formats while clearing its approved request/financial graph, zeroing wallets, disabling retained plans and revoking old browser sessions. Old request links can resolve as missing; no audit rows are rewritten to invent a live association. Native wallet/plan targets bind the User without inventing a separate resource ID; historical target payloads remain readable. See [phase-two upgrade](database-refactor-phase2-upgrade.md). Retired maintenance operation enums remain readable in historical audit; their routes and new producers are removed.

## Admission, commit and phases

Only a live authenticated production identity becomes a verified Actor. Its fixed role, User identity and current operation permission determine admission. The closed 76-kind contract covers Provider/credential, physical/Logical Model, Request Patch, pricing/FX, account/security/Group, administrative Key policy/wallet/plan, sensitive reads, diagnostics and operations settings/event commands; historical retired repair kinds remain decodable. Ordinary User-owned Key maintenance and ordinary list/statistics reads are excluded from management audit.

A database mutation and its COMMITTED record share the same durable business transaction. Audit failure rolls back that mutation. The derived SQLite NORMAL pool never owns these records. Cache/runtime synchronization follows commit and appends its own known phase; COMMITTED_SYNC_FAILED does not turn a durable business commit into an uncommitted write. Bulk commands have a parent and independently committed children, so partial results preserve each child receipt.

External commands record durable admission before work. STARTED, SUCCEEDED, FAILED and INTERRUPTED describe known execution phases under the existing command owner. They do not invent an upstream dispatch receipt, final billing result or client receipt. Startup settles unfinished work from the previous process as interruption. Lost responses and unknown phases must not trigger automatic replay; read current state before issuing a new explicit command.

Sensitive access verifies authority and resource existence first, then persists READ_STARTED before decrypting a Secret or opening/releasing saved Artifact bytes. Audit unavailability prevents release. READ_COMPLETED is appended only after the server completes its verified output and known state update. Disconnect, HEAD, open/read/write failure and failed terminal append retain the known start/interruption boundary. Completion does not prove client receipt or human reading, and PARTIAL capture never becomes complete original content.

## Permission and privacy

Admin and manager use the operation-record page and `GET /api/admin/operation-records`, `/options` and `/{id}`. Current business permissions filter list/count/options/detail and associated targets; a manager cannot read account, wallet, administrative Key or other forbidden records by guessing IDs. SELF records remain bound to their Actor/subject. An ordinary User cannot enter this management API. Missing and inaccessible associations share safe responses.

Summaries contain fixed enums, booleans, exact monetary strings, stable identities and bounded metadata. They omit credentials, passwords, TOTP/recovery material, Prompt/Response bodies, arbitrary URLs/headers and free error text. Historical snapshots remain frozen when objects are renamed or deleted; current authorization still governs access. Wallet operation replay does not duplicate monetary facts or audit, and known commit receipts are never automatically resubmitted.

Default list size is 50, maximum 100, using a stable keyset cursor with explicit time/Actor/target/kind/phase/result filters and permission-controlled associations. Audit records are long-lived and excluded from notification retention cleanup. There is no arbitrary export or editable permission model.

## Verification and ownership

Pure contracts live in `crates/domain/src/operation_audit`; durable repositories in `crates/database/src/operation_audit`; verified admission, sensitive barriers and execution phases in `server/src/service/operation_audit`. Business repositories own atomic COMMITTED. The current [OpenAPI](openapi/manager-operation-audit.openapi.yaml) is the API authority.

Run `cargo test --locked -p cyder-database --test pre1_operation_audit` and its explicit `postgres17_ -- --ignored --test-threads=1` counterpart against the dedicated loopback PostgreSQL17 `cyder_database_refactor_phase2_test` database. The target includes all business transaction families; the production router gate is `cargo test --locked -p cyder-api --test pre1_operation_audit_http`. Frontend state and the ordinary-product browser audit scenario cover account changes, late responses, permission boundaries and durable receipts. A skipped/zero-selected PG case is not a pass. Million-scale tests/verification are SKIPPED_NOT_REQUIRED.

See [observability](observability.md), [operations notifications](operations-notifications.md) and [fixed identity permissions](user-foundation.md).

Management TOTP enrollment/replacement start records `SELF_TOTP_SECRET_ISSUE` through the sensitive access barrier before releasing setup seed bytes. It records `READ_STARTED` and server response consumption, never a TOTP enablement commit. Confirmation retains its separate atomic enrollment/replacement mutation. Authenticated role denials persist only DENIED evidence with an unresolved target; they cannot be promoted to execution.
