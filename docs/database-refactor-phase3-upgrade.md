# Current 32 upgrade and matched recovery

This guide covers Source31 → Current32, Source30 →31 conversion and the frozen
Source29 →30 effects
crossed by earlier prefixes. Only isolated SQLite/PostgreSQL17 and local product
browser rehearsals were performed. This is not deployment authorization or a
record of migrating a development/business database. Historical
[phase one](database-refactor-phase1-upgrade.md) and
[phase two](database-refactor-phase2-upgrade.md) keep their original resets.

## Current contract and source preconditions

The paired chain has 32 registrations, 43 business tables and 401 columns,
maximum 30 per table; the Diesel migration table is excluded. Core
`request_record`/`request_record_data`/`request_record_tool`/`request_artifact`
columns are 30/28/26/14. Step 31 is
`2026-10-30-120000_request_evidence_v24`, registration `20261030120000`.
The appended step 32 is `2026-11-02-120000_provider_go_command`, registration
`20261102120000`. Normal startup supports empty databases, exact contiguous
16–31 prefixes and Current32 validation. Unknown/discontinuous markers or catalog
drift fail closed.

Step 32 extends only the Provider channel/Config V2 TEXT checks for OpenCode Go
and Command Code. SQLite rebuilds `provider_version` in the startup transaction,
preserving every column value, index, foreign key and both immutable triggers;
PostgreSQL replaces only the two checks and preserves table OID. Native V24
parents/tools, wallets, plans, sessions, Secrets, audit results, financial rows
and Artifact bodies remain unchanged. No reset, rerating, extra debit or owner
is added. Current32 restart validates its own exact catalog. Frozen steps 27–31
keep their original SQL/catalog/manifest and behavior.

Step 31 requires Source30's `request_record_tool` to be empty. Any existing tool
row rejects the upgrade before conversion. Do not remove or rewrite tool history
to pass this guard. There is no compatible skip, export/delete or alternate
migration mode. Rehearse the actual source in a private clone first.

Source30 V22/V23 request and billing documents are decoded only at this conversion
boundary. Step 31 preserves entity/version IDs, saved usage, P in pricing
currency, W in wallet currency, U in saved USD, frozen price/FX references,
independent transform states, safe diagnostic meaning, Artifact metadata/body
keys and posted financial facts. Redundant legacy cost representation is
normalized into owner participation. Each request's saved pricing/cost/wallet
USD must agree with the new projection; mismatch fails the entire transaction.
It never uses current FX/prices or another request's offsetting difference.

Native V24 explanation JSON/digests and ordinary columns are written together.
Old JSON byte identity is not promised across conversion. Wallets, ledger,
receipts, enabled plans, sessions, Secrets and object bodies are not changed by
step 31. It adds no debit, diagnostic selection reset, table or supervised owner.
Root/data/tools/Artifact and at most one real debit remain atomic and idempotent;
new calls can save multiple actual tools. Normal writes/reads accept V24 only.
The frozen Current31 boundary validates without converting or repeating resets;
normal startup then appends step 32. A native Source31 tool table may be nonempty.

The whole pending chain shares one transaction. If a Source29 →30 →31 →32 startup
fails, step 30's intermediate cleanup/initialization is rolled back too. Never
edit markers, delete unapproved rows or install compatibility tables to resume.

## Frozen Source29 →30 effects

The following table describes step 30 before step 31 runs. Its historical
43-table/389-column, 30/30/12/14 boundary and original V22/V23 codecs stay frozen.

| Object | Effect |
| --- | --- |
| `request_record`, `request_record_data` | Preserve IDs, times, outcomes, usage, money, original `detail_json`/`billing_json` bytes and format22. Initialize `request_source=STANDARD`, both transform statuses `UNKNOWN`, `diagnostic_json=NULL`. Move the original send offset, including NULL, into the root without changing it. |
| `request_record_tool`, `request_artifact`, Local/S3 bodies | Preserve tool shares, metadata, object keys and body bytes. SQL does not access or remove objects. |
| `diagnostic_settings`, `request_diagnostic_context`, `request_transform_segment_projection`, `request_transform_issue_projection` | Drop these four tables and their old settings/context/projections. Do not copy their contents into new JSON. |
| `operation_audit`, `operation_audit_stage` | Delete the old audit graph, drop stages and rebuild an empty eight-column result table. Old phases are not converted into results. |
| `operations_notification_settings`, `operations_notification_gate`, `operations_event`, `operations_event_stage`, `operations_notification_admission`, `operations_notification_outbox`, `operations_notification_attempt` | Drop all seven tables, including settings, encrypted notification Secrets, history, queued work, leases and attempts. No export copy, recovery queue, resend or compatibility API is created. |
| Users, sessions, challenges, Keys, Provider/model versions, Groups, Patch, pricing/calendars/adjustments, sensitive policies, FX, wallets, transactions, receipts, enabled replenishment plans and other settings/Secrets | Preserve their business rows and ownership. No wallet zeroing, plan disabling, session revocation, Secret rotation or Redis clearing is added by step 30. |


Twelve old tables disappear at step 30; `operation_audit` keeps its name with
the new eight-column result schema. Only this step resets diagnostic selection
to JSON null/revision0 in `system_setting` key `diagnostic.consumer_key_id`.
Admin must reselect a consumer Key after crossing it. Existing Source30
selection survives step 31. Plans/proofs/queues/results remain in memory.

Source29 V22 roots initialized as STANDARD/UNKNOWN/UNKNOWN can retain historical
JSON mentioning ADMIN_DIAGNOSTIC; conversion preserves that uncertainty rather
than inventing reliable observations. No old context/projection is copied back.
Only prefixes crossing historical 28/29 perform their separately approved
wallet, plan, session or accounting resets. Source29/30 upgrades do not repeat them.

## Stop, back up and rehearse

1. Keep matching old/proposed program and built UI artifacts and hashes. Preserve
   the selected startup YAML, explicit JWT/encryption Secrets and any previous
   encryption key needed by that program. Keep service ownership,0700 data
   directories and0600 Secret-bearing files. Configuration retains exactly its
   existing three layers/five field overrides; there is no migration flag.
2. Stop traffic, gracefully stop and join the old process, and confirm exit
   before opening its database with the new program. For pre-30 programs also
   stop notification claims/sends. Cancellation cannot retract a remote
   acceptance; an interrupted old send can remain locally unknown.
3. Take a consistent SQLite backup or a verified PostgreSQL physical backup with
   required WAL/manifest. Preserve matching Local objects or S3 object/version
   sets, config/Secrets, program and UI as one recovery set. Logical dumps are
   not equivalent to exact PostgreSQL catalog recovery. Cyder provides no
   cross-system point-in-time backup utility.
4. Rehearse a private clone with outbound access restricted to local fixtures.
   When crossing step 31, confirm Source30 has no tool rows; do not apply that
   precondition to native Source31 →32. Run the read-only `check config`: it does
   not migrate, initialize runtime, connect to external services or validate
   reachability/credentials. Only ordinary `serve` performs startup migration.
5. Start the matching proposed program/UI/config. Verify readiness,32 markers,
   43/401/max30, core30/28/26/14, constraints and ten supervised owners. For
   Source31 →32 compare all saved business values; when crossing31 check
   approved P/W/U conversion per request, entity/version ownership and unchanged
   financial/body hashes. Check personal/management records, all three money
   views, statistics and retired API absence. Reselect diagnostics only when
   step 30 was crossed, then make a controlled local formal call.
6. Restart and verify no further conversion, cleanup, wallet reset or debit.

```bash
cargo build --locked -p cyder-api --bin cyder-api
npm --prefix front ci
npm --prefix front run build
# CYDER_DATA_DIR/CYDER_CONFIG_PATH must select only the private clone.
target/debug/cyder-api check config --format human
target/debug/cyder-api serve
```

These are source-checkout paths; release operators use the same product binary
commands and matching `/app` asset layout. Never direct a fixture/reset command
at an operator database.

## Recovery after commit

Old programs reject Current32. Do not open it with an old image, edit migration
markers, run down SQL or restore selected retired tables. Stop the new process
and preserve its post-switch database/WAL, objects and configuration separately.

Restore the complete pre-switch set with its matching old program/UI/YAML/
Secrets/objects. SQLite needs the consistent saved database. PostgreSQL needs
the verified compatible physical cluster backup/WAL recovery, including raw
catalog identity where required. Check request/body, financial and session
ownership before admitting traffic. Restoring a pre-30 snapshot also restores
old notification behavior; restrict egress and do not assume unknown leases
cannot send.

Restore discards every post-snapshot request, debit, adjustment, session and
other fact. It is not a lossless downgrade or merge. Preserve post-switch facts
and prefer forward repair when those facts must survive.

## Reproducible isolated verification

The `provider_go_command_migration` target verifies Source31 →32 and every supported
startup prefix, exact 43/401 values, four rollback boundaries, restart/drift,
constraints and unchanged native V24 tools. Its explicit PostgreSQL17 cases use
only the guarded loopback database `cyder_provider_go_command_test`, user postgres.
Both engines were executed; this is separate from ignored cases in default Cargo output.

V24 targets use isolated SQLite by default and guarded dedicated loopback
PostgreSQL17 cases explicitly. The exact database names differ per target:
`cyder_request_evidence_v24_test`, `cyder_request_evidence_v24_terminal_test`,
`cyder_request_evidence_v24_records_test` and
`cyder_request_evidence_v24_statistics_test`. Set only the test variable
`CYDER_TEST_POSTGRES_URL`, list ignored selections first, require a nonzero
selection, and run dedicated/cold-DDL suites sequentially. This variable is
not a product configuration override.

```bash
cargo test --locked -p cyder-database --features test-support --test provider_go_command_migration
# Dedicated cyder_provider_go_command_test URL only, after listing selections:
cargo test --locked -p cyder-database --features test-support --test provider_go_command_migration postgres17_ -- --ignored --test-threads=1
cargo test --locked -p cyder-database --features test-support --test request_evidence_v24_migration
cargo test --locked -p cyder-database --features test-support --test request_evidence_v24_terminal
cargo test --locked -p cyder-database --features test-support --test request_evidence_v24_records
cargo test --locked -p cyder-database --features test-support --test request_evidence_v24_statistics_time
# Set the matching dedicated PostgreSQL URL for each target before:
cargo test --locked -p cyder-database --features test-support --test request_evidence_v24_migration postgres17_ -- --ignored --test-threads=1
node front/tests/browser/pre1-operations-smoke.mjs --section statistics
node front/tests/browser/pre1-user-console-smoke.mjs
node front/tests/browser/database-refactor-phase3-records-smoke.mjs
node front/tests/browser/account-model-layout-smoke.mjs
```

Browser gates require the actual built product/UI and Chrome; they create
private disposable data and use local upstreams. Native V24 money, >512 tools,
exact ranks, no-JSON statistics, cancellation, account fences, formal diagnostics,
Artifact bodies and personal ownership have bounded current coverage. No
existing business database, deployment, real Provider or capacity run is
implied. Million-scale/throughput/production capacity are SKIPPED_NOT_REQUIRED.

## Historical phase-three evidence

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
