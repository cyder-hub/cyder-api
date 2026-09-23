# Request cost, settlement, and USD analysis

The current request graph separates three monetary facts with different
ownership:

1. CostFact V5 rates new requests, including requests using retained V2 Rate
   Cards, in each physical execution component's original currency. Historical
   CostFact V4 remains readable without rerating.
2. CreditSettlement V2 converts billable components into one credit account
   currency for admission and debit.
3. USD CostFact V2 provides an immutable analysis projection. It never changes
   the account settlement.

All amounts are signed integer picos. FX uses positive integer numerator and
denominator ratios with checked arithmetic and deterministic half-up rounding.

## CostFact V5 and retained V4

RatingContext V4 freezes the pricing instant, account currency, primary and
optional hosted-tool component identities, billing profiles, Rate Card V2/V3
versions, the selected V3 Pricing Schedule version when applicable, pricing
adjustments, and component FX evidence. Dispatch admission
fails before an upstream call when a potentially billable component lacks the
known pricing or credit facts required for the request.

Usage V2 supplies typed quantities and image-result specifications. Rating
produces one CostFact V5 per new request with one row per execution component,
bounded line items, explicit issues, original-currency subtotals, and one of:

- `RATED`
- `PARTIALLY_RATED`
- `UNRATED`
- `RATING_FAILED`
- `NOT_BILLABLE`

Each component independently records its role, scene, physical Model version,
billing mode, rating status, source currency, adjusted amount, lines, and
issues. V3 periodic components persist the selected schedule ID, version ID,
digest and match result even when the default price was selected. Multiple
original currencies are never summed under the first
component's currency. Missing usage, image specification, price, tier basis, or
FX remains unknown or partial and is not filled with zero.

## CreditSettlement V2

A metered request freezes one account-currency conversion for every billable
component. Each settlement component records the source currency and amount,
the identity or FX fact used, the converted account-currency amount when known,
and a typed issue when conversion is incomplete.

The terminal settlement is `SETTLED`, `PARTIALLY_SETTLED`, or `UNSETTLED`.
Known converted components can be debited while the projection separately
increments unknown exposure. The request settlement key and credit transaction
uniqueness constraints make persistence retries idempotent; they do not add
HTTP retry or fallback behavior. Free-only requests create no debit.

## Immutable USD CostFact V2

Cost Analysis derives a separate USD fact from the persisted CostFact V4/V5. It
converts every known component from its original currency to USD at the frozen
pricing instant and stores:

- request identity and schema version;
- source coverage and optional total USD picos;
- one immutable component projection with source currency/amount, exact FX
  fact and ratio when used, USD amount, or a missing reason;
- an input fingerprint and canonical digest.

USD identity conversion needs no FX fact. A missing rate yields an immutable
missing component rather than changing the original cost, rejecting an
otherwise admissible request, or altering the credit debit. The
`cost_usd_fact` and component rows are append-only; an existing matching
fingerprint is idempotent and a conflicting fingerprint is an integrity error.

## Cost Analysis and bounded backfill

Request rows are the cardinality driver for lists, statistics, and analysis.
Component rows are reduced before joining, so a request with a hosted tool
still counts exactly once. Request summaries expose an original-currency total
only when all known components share one source currency. Mixed-currency
requests keep their component values and may expose the independent USD total.

Normal Evidence persistence asks Cost Analysis to build the request projection
and USD fact. Reconciliation scans a bounded request range for missing derived
analysis rows. The administrator may also start the bounded USD backfill from
`POST /ai/manager/api/cost-analysis/usd-backfill`; status is available from
`GET` on the same route. A run freezes its upper `(created_at, request_id)`
boundary and advances a durable keyset cursor, so retries do not chase new
traffic or duplicate facts.

Backfill and reconciliation may append a missing USD fact or rebuild derived
analysis columns. They never rerate CostFact V4/V5, replace FX evidence, change
CreditSettlement V2, debit an account, or rewrite RequestRecord, Usage,
Evidence, or Artifact facts. See
[`docs/openapi/manager-cost-analysis.openapi.yaml`](openapi/manager-cost-analysis.openapi.yaml)
for the management contract.

## Schema and cutover boundary

The ordered SQLite and PostgreSQL migration chains use R10.1 as their base,
then apply the R10.3 and R10.2 increments. The R10.2 increment creates CostFact
V4 component tables, CreditSettlement V2 component tables, immutable USD V2
tables, and bounded backfill state. Empty, R10.1, R10.3, and current R10.2
registration prefixes are supported. The R10.2 transition deliberately rebuilds
prior cost, evidence, settlement, USD, and analysis rows rather than
interpreting them as current facts. The later periodic-pricing increment is a
different boundary: it adds V3 Pricing Schedules and V18/V5 evidence storage
while retaining every R10.2 Rate Card, request, cost, settlement, debit and
balance fact. See [Periodic pricing operations](periodic-pricing.md) for the
new write contract and rollback limit.

For the historical R10.2 cutover, preserve the old environment as a complete
rollback unit and let startup apply all pending migrations transactionally.
Old Request, Usage, Cost, settlement, USD, and analysis facts were removed as
part of its owned rebuild; non-request Credit state remained. Follow
[`docs/r10.2-operator-cutover.md`](r10.2-operator-cutover.md).

## Verification

The main local checks are:

```text
rtk cargo test --locked -p cyder-domain cost::
rtk cargo test --locked -p cyder-database --test r102_query_v2
rtk cargo test --locked -p cyder-api service::rating_context
rtk cargo test --locked -p cyder-api service::cost_analysis
rtk cargo test --locked -p cyder-api direct_execution_regression
rtk proxy python3 scripts/schema_contract_check.py --backend sqlite
rtk proxy python3 scripts/schema_contract_check.py --backend postgres
```

PostgreSQL checks require the protected loopback test database described by the
test guard. They must never target an operator's development or production
database.
