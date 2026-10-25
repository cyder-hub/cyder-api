# Phase-three upgrade and matched recovery

This guide describes the implemented Source 29 → Current 30 boundary. Only isolated
SQLite and PostgreSQL17 rehearsals have been performed. It is not a deployment
record or authorization to migrate an existing development or business database.
Historical [phase one](database-refactor-phase1-upgrade.md) and
[phase two](database-refactor-phase2-upgrade.md) retain their original resets.

## Current contract

The paired chain has 30 registrations, 43 business tables and 389 columns, with
at most 30 columns per table. The Diesel migration table is excluded from those
counts. The appended migration is `2026-10-22-120000_database_refactor_phase3`,
registration `20261022120000`; the first 29 steps remain frozen. Empty databases,
supported contiguous 16–29 prefixes and Current 30 are validated by normal startup.
Current 30 restarts do not repeat cleanup. Unknown or discontinuous registrations
fail closed. No down migration can recover the deleted facts.

New requests write Evidence V23. Retained V22 requests remain readable under their
original format. `request_record`/`request_record_data` have 30 columns each;
`request_record_tool`/`request_artifact` retain12/14. Request, applicable financial
facts and at most one actual wallet debit remain one atomic, idempotent commit.
Known posted zero, partial settlement and Unknown remain distinct.

## Exact29 →30 effects

| Object | Effect |
| --- | --- |
| `request_record`, `request_record_data` | Preserve IDs, times, outcomes, usage, money, original `detail_json`/`billing_json` bytes and format22. Initialize `request_source=STANDARD`, both transform statuses `UNKNOWN`, `diagnostic_json=NULL`. Move the original send offset, including NULL, into the root without changing it. |
| `request_record_tool`, `request_artifact`, Local/S3 bodies | Preserve tool shares, metadata, object keys and body bytes. SQL does not access or remove objects. |
| `diagnostic_settings`, `request_diagnostic_context`, `request_transform_segment_projection`, `request_transform_issue_projection` | Drop these four tables and their old settings/context/projections. Do not copy their contents into new JSON. |
| `operation_audit`, `operation_audit_stage` | Delete the old audit graph, drop stages and rebuild an empty eight-column result table. Old phases are not converted into results. |
| `operations_notification_settings`, `operations_notification_gate`, `operations_event`, `operations_event_stage`, `operations_notification_admission`, `operations_notification_outbox`, `operations_notification_attempt` | Drop all seven tables, including settings, encrypted notification Secrets, history, queued work, leases and attempts. No export copy, recovery queue, resend or compatibility API is created. |
| Users, sessions, challenges, Keys, Provider/model versions, Groups, Patch, pricing/calendars/adjustments, sensitive policies, FX, wallets, transactions, receipts, enabled replenishment plans and other settings/Secrets | Preserve their business rows and ownership. No wallet zeroing, plan disabling, session revocation, Secret rotation or Redis clearing is added by step 30. |

Twelve old tables disappear in total; `operation_audit` remains under its existing
name with the new schema. DDL, copying, initialization, constraints, preservation
checks and the registration share one database transaction. Failure leaves the
source database and connection settings unchanged; do not repair it by deleting
unapproved data or adding compatibility tables.

The sole diagnostic setting is `system_setting` key `diagnostic.consumer_key_id`:
JSON positive Key ID or `null`, new revision 0 and migration update time. It does
not inherit the old selection/revision/time. Admin must explicitly select a real
consumer Key again; manager reads and executes with that selection. This does not
change the Key. Plans, proofs, queues, results and assertions stay in process/browser
memory, including when the existing runtime uses Redis. They are not resumed.

Old V22 JSON that mentions `ADMIN_DIAGNOSTIC` can coexist with the initialized
`STANDARD` root. That historical combination is valid. Do not rewrite it, invent
conversion evidence, rerate it or allow an old identity to debit a second time.
New V23 stores reliable independent request/response transform states and optional
safe events; observation failure does not invalidate a legitimate terminal commit.

Only supported historical prefixes cross the frozen step 28/29 resets. In
particular, step 29 still revokes older sessions, zeros wallets and disables plans.
Those effects must never be applied again to an existing Source 29 by step 30.

## Stop, back up and rehearse

1. Prepare the matching old and proposed program/UI artifacts and their hashes.
   Keep the selected YAML, its explicit JWT/encryption Secrets and any old
   encryption key needed by that program. Preserve service ownership,0700 data
   directories and 0600 Secret-bearing files. Configuration remains startup-only:
   typed defaults, one selected YAML and the existing five allowlisted field
   overrides; no migration flag or extra configuration layer is added.
2. Stop new traffic and stop the old process through its existing graceful
   shutdown. Stop notification claims, cancel and join in-flight send owners and
   confirm process exit before opening the database with the new program.
   Cancellation cannot retract a remote acceptance. An interrupted send may be
   accepted remotely while its local outcome remains unknown. Never describe it
   as definitely unsent or fabricate cancellation/recovery facts.
3. After shutdown, take a consistent SQLite backup or a verified PostgreSQL
   physical backup plus the required WAL and backup manifest. Preserve the
   matching Local object tree or S3 object/version set, config/Secrets, old
   program and UI as one recovery set. A logical dump is not equivalent to exact
   PostgreSQL catalog recovery at this boundary. Cyder provides no cross-system
   point-in-time backup utility; the operator owns consistency of the set.
4. Rehearse in a private clone with outbound traffic constrained to controlled
   local fixtures. Use the existing commands below. `check config` is read-only:
   it does not migrate, connect to PostgreSQL/Redis/S3/Providers, validate external
   credentials or initialize runtime services. Only ordinary `serve` performs
   startup migration. No manual product migration command is supported.
5. Start the proposed program with matching built UI and selected YAML. Check
   readiness,30 registrations,43/389/max30, constraints, ten supervised owners,
   retained request JSON/body hashes, wallet/receipt/plan/session/Secret ownership
   and absence of old notification tables/API/metrics. Confirm no old queue is
   continued. Re-select the diagnostic consumer Key through management before a
   controlled formal call. Restart and verify no repeated cleanup or debit.

```bash
cargo build --locked -p cyder-api --bin cyder-api
npm --prefix front ci
npm --prefix front run build
# With CYDER_DATA_DIR/CYDER_CONFIG_PATH pointing only to the private clone:
target/debug/cyder-api check config --format human
target/debug/cyder-api serve
```

The paths above are source-checkout build paths; release operators use the same
`cyder-api` commands from their matched image. Preserve the documented `/app`
static-asset layout when rehearsing outside the image. Do not point a test
fixture or schema-reset command at an operator database.

## Recovery after commit

The old Source 29 binary rejects a Current 30 database without modifying it. Do not
open the upgraded database with an old image, edit migration markers, execute a
down SQL or restore only selected retired tables.

Stop the new process and preserve its database, WAL, objects and config separately.
Restore the entire pre-switch set with the matching old program/UI/config/Secrets
and objects. SQLite requires the consistent saved database; PostgreSQL requires
the compatible physical cluster backup/WAL path and verified recovery, including
raw catalog identities where required. Verify old request/body and session
ownership before admitting traffic. Restoring a Source 29 snapshot also restores
its old notification state and behavior: constrain egress and do not assume old
unknown leases cannot send. Current 30's no-replay promise does not apply to an
old program restored with its old queue.

This recovery discards every request, wallet adjustment, debit, session and other
fact created after the snapshot. It is not a lossless downgrade or a merge. Keep
post-switch facts separately and prefer forward repair when they must survive.

## Reproducible isolated verification

Run the three registered database targets with native Cargo. Default cases use
isolated SQLite. Explicit PostgreSQL cases require the guarded loopback17
`postgres` identity and database `cyder_database_refactor_phase3_test`; list first
and require a nonzero selection, then serialize cases sharing that fixture.
`CYDER_TEST_POSTGRES_URL` is a test variable, never a product config override.

```bash
cargo test --locked -p cyder-database --test database_refactor_phase3_migration
cargo test --locked -p cyder-database --test phase3_requests
cargo test --locked -p cyder-database --test phase3_operation_records
cargo test --locked -p cyder-database --test database_refactor_phase3_migration postgres -- --ignored --list
cargo test --locked -p cyder-database --test database_refactor_phase3_migration postgres -- --ignored --test-threads=1
cargo test --locked -p cyder-database --test phase3_requests postgres -- --ignored --list
cargo test --locked -p cyder-database --test phase3_requests postgres -- --ignored --test-threads=1
cargo test --locked -p cyder-database --test phase3_operation_records postgres -- --ignored --list
cargo test --locked -p cyder-database --test phase3_operation_records postgres -- --ignored --test-threads=1
node front/tests/browser/database-refactor-phase3-smoke.mjs --redis-url=redis://127.0.0.1:6379/
```

The browser gate requires the built product/UI, Chrome (`CHROME_BIN` when needed)
and a dedicated loopback Redis. It covers saved22/23 records plus actual
diagnostic calls/cancellation in memory and Redis modes with a local upstream.
It creates private disposable data and makes no real Provider calls.

Task 27 evidence includes the clean Source 29 program/UI build, actual stop/join,
SQLite matched restore and PostgreSQL `pg_basebackup`, WAL replay,
`pg_verifybackup` and raw catalog comparison. The separate old TLS owner check
preserves an unknown dispatch lease after socket cancellation and proves no
later claim. Task 28 records 3969 workspace passes,334 explicit PG cases,55 Redis
cases and 11 local TLS SMTP cases; task 29 records 754 frontend tests and 18 browser
scenarios. Reports and per-task source manifests are under
`task/evidence/database-refactor-phase3/` in the local task workspace. This
guide's procedures and checked-in tests do not depend on that local directory.

Local/S3 mock integrity is verified; cloud S3 and real Provider/Webhook/SMTP
delivery, existing business database migration, external deployment and remote
CI have not been performed. The additional pinned MinIO conformance image could
not be pulled locally (registry unauthorized), so that extra check is explicitly
unverified. Million-scale and capacity tests are **SKIPPED_NOT_REQUIRED**.
