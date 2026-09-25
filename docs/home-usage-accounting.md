# Home and usage accounting for one administrator

The dashboard and **Usage Statistics** page read retained request evidence
through a rebuildable statistics projection. They show request, token and
money measures for the whole gateway; downstream users continue to call the
proxy with issued API keys. The dashboard has four operational groups:
resource counts, historical request/token totals, today's request/token/money
trend, and Provider/Model/API-key ranks. The Usage Statistics page offers the
same request, token and money families with a resolved time range and filters;
its three families contain nine charts. Request Record remains the place to
inspect one request's source facts and ledger debit.

## Configure and interpret accounting

Each new physical Model has one `accounting_mode`; the edit UI presents it as
independent **Wallet debit** and **Cost included** switches. The default for
a new Model is `COST_ONLY` (wallet off, cost included). The four combinations
are `VALUATION_ONLY` (off/off), `WALLET_ONLY` (on/off), `COST_ONLY` (off/on), and
`WALLET_AND_COST` (on/on). A Model upgrade writes a new version mapping former
`FREE` to `COST_ONLY` and former `METERED` to `WALLET_AND_COST`. Historical
request policy and financial facts are retained, so old `FREE`/`METERED`
requests are `UNCLASSIFIED` for cost attribution. In particular, a retained
`FREE` zero is not a known valuation.

`VALUATION` is rated value in each component's source currency. `COST` is the
valuation subset whose frozen policy is `INCLUDED`; it is not a measured
provider invoice. `WALLET_DEBIT` comes from an actual `COST_DEBIT` ledger row
in account currency, or an explicitly settled zero, not from a guessed
settlement or valuation. Request
details display a per-component wallet allocation only if it reconciles to
that row. USD valuation and wallet conversion are separate immutable facts
with `amount_kind` and coverage. An unavailable price, unknown usage, missing
FX, pending projection or historical `UNCLASSIFIED` component remains visible
as coverage; it is not shown as zero or silently added across currencies.

For a two-component request valued at USD 5 and USD 2, with only the first
component debited and only the second cost included, the three measures are
USD 7 valuation, USD 2 cost and USD 5 wallet debit **if** the ledger confirms
that debit. A partial or absent ledger row changes only the known wallet
measure. Exact picos travel as decimal strings; clients should use them for
display and computation instead of JavaScript floating-point conversion.

## Time range, filters and ranks

The application-configured IANA timezone is authoritative. When `timezone`
is unset, it is UTC. `GET /ai/manager/api/statistics/context` returns that
timezone, server time, seven presets, allowed granularities, limits and
paginated selector options including retained deleted entities.
`POST /ai/manager/api/statistics/resolve-range` resolves a preset
or local `YYYY-MM-DDTHH:MM:SS` pair to UTC-millisecond `[start_ms,end_ms)`.
Nonexistent local times are rejected; a repeated DST time returns its two
valid offsets and requires an explicit choice. The maximum range is 1,827
days and a series has at most 1,000 points. Today, this week and this month
end at the current server snapshot; yesterday and last month use complete
calendar boundaries. Presets are resolved again on refresh, so a visible
dashboard rolls over at local midnight.

The dashboard always shows today's five-minute display buckets. Usage
Statistics uses five-minute buckets through two days, hour buckets through
14 days, day buckets through 366 days, then month buckets. Persistent minute
and UTC-day rollups are an acceleration layer; query boundaries remain exact
even when a range begins or ends inside a minute. The response includes
`partial_start`, `partial_end`, `local_start`, and `utc_offset_seconds` for
each display bucket. The browser timezone never overrides the application
timezone.

Usage filters are one Provider **or** one physical Model, one API key, one
downstream protocol, one operation, wallet `ALL/DEBIT/NO_DEBIT` and cost
`ALL/INCLUDED/EXCLUDED/UNCLASSIFIED`; different dimensions are ANDed. A
request counts once after matching, while only its matching components
contribute token and money values. The same request may appear in more than
one Provider/Model combination rank, so combination counts must not be
summed as a global count. API-key ranks count each request once. TTFT ranks
order the mean of known first-token times ascending; null samples do not
become zero and no-sample entities are excluded. Rank labels use current
names when available, otherwise frozen historical names and a deleted flag.
Cost and wallet filters do not infer present-day policy for historical facts.

The Manager contract is [Statistics OpenAPI](openapi/manager-statistics.openapi.yaml).
`POST /ai/manager/api/statistics/home` accepts only `VALUATION` or `COST`;
`POST /ai/manager/api/statistics/usage` also accepts `WALLET_DEBIT`. Home ranks have five entries;
usage ranks have ten. Responses include `snapshot_revision`, `snapshot_ms`,
`projection`, exact request/token sums, per-currency money coverage, trend
and rank arrays. The query cache has one-second TTL and at most 128 keys;
at most two statistics queries run concurrently with a three-second timeout.
A busy query returns HTTP 503 with code `1002`. This is finite-load
protection, not a general proxy throughput limit.

## Projection state and recovery

Terminal Evidence V19 and each immutable USD kind add durable pending markers
in their own transactions. The existing Metrics supervisor worker consumes
them after commit every second; no new supervisor task or in-request aggregate
scan was added. The six minute/day request, token and money rollups plus
lifetime, ingest and rebuild state are derived from retained facts. `BUILDING`
means a cold or repaired projection has not reached its frozen upper bound;
`LAGGING` means pending or awaiting-USD work remains; `READY` means neither
condition is known. Check `pending_count`, `awaiting_usd_count`, rebuild
cursor/upper bound, `last_success_at` and `data_updated_at` together. A quiet
system may have an old `data_updated_at` without being behind. Frontend
polling runs about every five seconds while visible, stops while hidden, and
retains the last good view on a transient failure.

If statistics disagree with retained Request Records, first inspect the
projection state and Cost Analysis USD backfill status. Wait for bounded
pending work to drain; if source facts are intact but derived rows are bad,
the repository's bounded full rebuild replays retained evidence under a
schema epoch and frozen keyset upper bound. It does not rerate requests,
post ledger debits, change balances, or rewrite immutable USD facts. The
current Manager API exposes status through statistics pages but does **not**
offer an administrator rebuild endpoint. Do not delete projection tables or
manually adjust the ledger as a recovery shortcut. Escalate an integrity
conflict in immutable facts rather than forcing a derived number to match.

The new SQLite/PostgreSQL registration has 16 ordered steps: accounting,
USD amount kind and statistics are steps 14–16 after the retained Pricing
Schedule step 13. New writes use RatingContext V5, CostFact V6, Settlement
V3 and Evidence V19; retained V17/V18 and CostFact V4/V5 stay readable.
Pricing V3 remains the new Rate Card write path and Pricing V2 remains
executable; the legacy schedule check is read-only. Take a complete database
and config backup before migration. Once the new schema or facts exist, do
not point an old two-mode binary at the database. Restore the full backup or
stop new traffic and use a separately validated migration boundary. No
automatic downgrade or old-fact cleanup is provided. See [Request cost and
USD](request-cost-usd.md) and [Periodic pricing](periodic-pricing.md).

## Finite-load acceptance

The measured local workload used 1,000,000 retained terminal requests over
90 days, 20 Providers, 100 Models and 100 API keys, with historical and new
policies, multi-component and multi-currency samples. Under 20 new requests
per second for 180 seconds and a visible Chrome page refreshing every five
seconds, SQLite and PostgreSQL 17 stayed below the agreed one-second home
and two-second usage API P95 limits. All 3,600 visible-stage requests per DB
committed and reached the page; the slowest measured commit-to-Chrome delay
was 5.36 seconds, below ten seconds. Projection backlog drained, and the
proxy P95 increase was under 0.1 ms in both runs. The test used a mock
upstream and a disposable database; it does not establish maximum throughput,
real-provider cost or million-row cold rebuild duration. Environment,
fixtures, query plans, failures and raw measurements are in the [Task 19
report](../task/home-usage-accounting-evidence/task-19.md) and [capacity
acceptance](capacity-acceptance.md).
