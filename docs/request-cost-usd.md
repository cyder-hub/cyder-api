# Request USD cost contract

This document describes the request-level USD valuation added beside the
original-currency `CostFact`. It is an operator and maintainer contract for
the single-administrator gateway. It does not define account settlement or a
second pricing system.

## Ownership and units

`cyder-domain::cost` owns the USD value objects and their invariants.
`cyder-database::cost_usd` owns the immutable rows and the SQLite/PostgreSQL
transactions. `CostAnalysisService` owns the one historical backfill task and
the projection refresh notification. `EvidenceFinalizer` is the only request
terminal path that can submit the initial USD capture to the bounded Evidence
writer.

All monetary values are integer picos: `10^-12` units of the currency named by
the value. USD amount picos, source amount picos, and exact FX numerator and
denominator are never converted through a floating point number. A rational
FX ratio means `USD / source_currency`; it is reduced and applied with checked
integer arithmetic. Negative amounts, non-positive ratios, and conversion
overflow are rejected or represented as an explicit unavailable valuation;
they are never saturated or changed into zero.

The source is an immutable `CostFact` identified by the same
`request_record_id`. It carries the original `pricing_at`, rating input
fingerprint, and detail digest. The USD row accepts only the two usable source
shapes:

- `COMPLETE` with a rated calculated amount;
- `PARTIAL` with a known subtotal from a partial or technically failed rating;
  the original `RatingStatus` and issues remain unchanged in the source
  `CostFact`.

An unknown or unrated source does not become a USD fact. A source already in
USD uses the explicit 1:1 snapshot and needs no FX readiness anchor. A
non-USD source needs a matching FX fact and observation with both
`effective_at <= pricing_at` and `observed_at <= pricing_at`. The persisted
row repeats the source identity and FX identity so a database trigger and the
domain constructor can reject mismatched content.

## Realtime request path

At the dispatch pricing boundary, the request freezes the source CostFact
context and the account settlement context at the same `pricing_at`. Account
FX readiness continues to follow the existing proxy admission rules. The USD
lookup is an independent best effort: a missing USD FX fact, a lookup failure,
or a checked conversion overflow makes the USD result unavailable while the
request can still execute when its normal account rules allow it.

The terminal finalizer creates `EvidenceEnvelopeV16`. V16 freezes the selected
Channel API and request contract alongside the optional initial USD
source/valuation capture. If the valuation was unavailable, its source
amount and reason remain in the initial capture when they are known. The
bounded Evidence writer persists the RequestRecord, UsageFact, original
CostFact, USD initial payload, successful USD fact, credit settlement,
transaction, balance projection, diagnostics, and artifact manifests in the
existing atomic terminal transaction. A missing USD value is therefore
observable without blocking request persistence.

`cost_usd_fact` is immutable and has one row per `request_record_id`. A
successful realtime row uses `capture_source = REALTIME`. Repeating the same
business content is idempotent; a different content hash, source identity, or
FX identity is a content conflict. The USD row never replaces the original
CostFact and never changes an account transaction.

## Historical backfill

The Manager endpoints are:

- `GET /ai/manager/api/cost-analysis/usd-backfill` returns the latest run or
  `null` when no run exists.
- `POST /ai/manager/api/cost-analysis/usd-backfill` starts one run with an
  empty JSON object.

Starting a run captures a fixed `(created_at, request_record_id)` upper bound.
The database scans eligible CostFacts with that upper bound and a keyset
cursor. Each batch is a transaction that selects at most 500 candidates,
inserts only successful missing USD facts, and commits the cursor and counters
with the facts. Rows committed after the upper bound wait for realtime capture
or a later run. A late historical FX import is not used unless its observed
and effective times satisfy the original CostFact `pricing_at` constraint.
The worker never uses the current FX value as a historical fallback.

The run status is one of `RUNNING`, `COMPLETED`, `INTERRUPTED`, or `FAILED`.
The response exposes the fixed upper bound, cursor, scanned/succeeded/
skipped/failed counters, timestamps, and a safe error code. Missing CostFact,
unknown source coverage, missing FX, and arithmetic overflow remain skipped or
unavailable according to the candidate contract. Storage, integrity, or
process errors terminate the run without committing a partial batch. A
successful USD fact is never overwritten.

Only one run may be `RUNNING`, enforced by the database and the service owner.
Starting during process draining returns `USD_BACKFILL_SHUTTING_DOWN` (1524);
starting with no candidate work returns `USD_BACKFILL_NO_WORK` (1523); a
concurrent start returns `USD_BACKFILL_ALREADY_RUNNING` (1522) with the
existing run in the error data. A process restart converts an orphaned
`RUNNING` row to `INTERRUPTED`, after which the administrator may retry. The
browser can close while the server task continues and can later resume the
GET status query.

The task is owned by `CostAnalysisService`; it is not a thirteenth Supervisor
task. During shutdown, Cost Analysis closes admission, cancels the backfill,
waits until the shared absolute deadline, and reports completion, timeout,
abort, or unfinished work through the existing lifecycle drain. A successful
USD insert may notify projection refresh independently. If that refresh is
temporarily unavailable, the USD fact remains committed and the existing
reconciliation retry set can repair the derived projection.

## Cost Analysis and rebuilds

Cost Analysis stores USD coverage, USD amount picos, and capture source only in
its rebuildable measure projection. It reads the immutable USD fact when
refreshing a request and excludes unavailable USD from USD totals while
retaining coverage/gap information. Rebuild status, epoch, health, and the
schema-upgrade error describe the projection only; they do not describe or
mutate the financial facts.

The Dashboard period summary presents monetary totals, trend series, and Top 5
values in their original currencies. USD valuation is used only as the private
comparison key that orders the cost Top 5 across currencies; the response does
not expose a converted USD total or trend and does not replace the original
amount shown for a ranked Provider/Model pair.

The 2026-09-15 projection migration adds the USD columns and marks a populated
old projection as requiring rebuild. A clean installation has no old rows and
does not require this rebuild. Process startup never starts or resumes the
rebuild automatically; it only changes an orphaned `REBUILDING` state to an
interrupted failure so the administrator can start it again. The management
console reports the schema-upgrade or interrupted marker once after entry, and
the administrator starts the bounded rebuild from Settings. The rebuild reads
RequestRecord, CostFact, and `cost_usd_fact` and is safe to repeat because it
uses the immutable source facts and projection epoch.
It does not rerate requests, create new CostFacts, alter Evidence hashes, change
credit balances, or rewrite historical FX observations.

## Migration and prohibition on history rewrites

The paired migrations are append-only in both backends:

- `crates/database/migrations/sqlite_clean/2026-09-15-090000_request_usd_cost`
  and the matching PostgreSQL directory add the initial payload, backfill run,
  and immutable USD fact tables plus their indexes, checks, foreign keys, and
  identity triggers.
- `crates/database/migrations/sqlite_clean/2026-09-15-100000_cost_analysis_usd_projection`
  and the matching PostgreSQL directory add rebuildable USD projection
  columns and mark an existing projection epoch for rebuild when needed.

Startup accepts only the known clean migration prefix for each backend. The
schema contract check exercises both SQLite and PostgreSQL 17, including
identity constraints, rollback behavior, overflow rollback, query shapes, and
the 32-column Diesel boundary. An upgrade must not update or recalculate old
RequestRecord, Evidence, UsageFact, CostFact, credit, FX, or successful USD
fact rows. Historical USD correction requires a new explicit domain contract;
it must not be implemented as an in-place rewrite.

## Verification

The focused contract checks are:

```text
rtk cargo test --locked -p cyder-domain cost::
rtk cargo test --locked -p cyder-database cost_usd::
rtk cargo test --locked -p cyder-database migration_smoke_tests::
rtk cargo test --locked -p cyder-api controller::cost_analysis_end_to_end
rtk cargo test --locked -p cyder-api service::billing_context
rtk cargo test --locked -p cyder-api service::cost_analysis
rtk cargo test --locked -p cyder-api service::lifecycle
rtk cargo test --locked -p cyder-api direct_execution_regression
rtk proxy python3 scripts/schema_contract_check.py --backend sqlite
rtk proxy python3 scripts/schema_contract_check.py --backend postgres
```

The PostgreSQL test cases require the dedicated loopback
`CYDER_TEST_POSTGRES_URL` database and are intentionally ignored when that
variable is absent. The schema contract script uses the PostgreSQL 17
container when no local `psql` is available.

## R10.3 channel identity and observation

New evidence writes use V16, Diagnostic Event V5 / Timeline V3 and frozen
Rules V2. Historical Rules V1 / Evidence V15 remain immutable readers. The
current Provider default or disabled API settings never reinterpret old
UsageFact, CostFact, USD valuation or Credit settlement. DeepSeek Chat,
Responses and Messages and ClinePass Chat select dedicated Usage producers
from the frozen API, preserving unknown meters rather than manufacturing zero.

ClinePass non-streaming usage is inside `data.usage` of the platform success
wrapper; downstream completion delivery is separately validated. Reported
`cost`, `gateway_cost`, provider metadata and platform internal attempts do
not determine Cyder prices, account debits or dispatch count. Reasoning output
is a non-additive detail already included in output tokens. Failed dispatched
requests retain independently trustworthy usage and exact known partial
settlement; missing or invalid data remains unknown. See
[DeepSeek and ClinePass](deepseek-clinepass.md) for operator checks.
