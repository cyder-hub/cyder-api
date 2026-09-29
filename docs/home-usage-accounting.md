# Home and usage accounting for one administrator

The dashboard and **Usage Statistics** page read retained request evidence
through a rebuildable statistics projection. They show request, token and
money measures for the whole gateway; downstream users continue to call the
proxy with issued API keys. The dashboard has four operational groups:
resource counts, historical request/token totals, today's request/token/money
trend, and Provider/Model/User ranks. The Usage Statistics page offers the
same request, token and money families with a resolved time range and filters;
its three families contain nine charts. Request Record remains the place to
inspect one request's source facts and ledger debit.

Ordinary Users have a separate personal Home at `/app/account`. Its
`GET /api/me/overview` and `GET /api/me/statistics/home` reads bind ownership
to the live browser session and return only that User's wallet, admission
limits, Key capacity, authorized model counts, application-timezone today,
lifetime totals, and today's five-minute trend. The self statistics endpoint
does not accept range or owner parameters and does not expose gateway-wide
ranks, global queue counts, or another User's data. It uses the existing
statistics projection and adds no worker. See [User console](user-console.md).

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
The personal Home follows the same distinction: actual wallet debits are in
the User wallet currency, and known totals remain lower bounds when usage,
valuation, settlement or the projection is incomplete. The UI labels unknown
quantities and freshness instead of treating them as free or zero.

For a two-component request valued at USD 5 and USD 2, with only the first
component debited and only the second cost included, the three measures are
USD 7 valuation, USD 2 cost and USD 5 wallet debit **if** the ledger confirms
that debit. A partial or absent ledger row changes only the known wallet
measure. Exact picos travel as decimal strings; clients should use them for
display and computation instead of JavaScript floating-point conversion.

## Time range, filters and ranks

The application-configured IANA timezone is authoritative. When `timezone`
is unset, it is UTC. `GET /api/admin/statistics/context` returns that
timezone, server time, seven presets, allowed granularities, limits and
paginated selector options including retained deleted entities.
`POST /api/admin/statistics/resolve-range` resolves a preset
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

Usage filters are one Provider **or** one physical Model, one User, one
downstream protocol, one operation, wallet `ALL/DEBIT/NO_DEBIT` and cost
`ALL/INCLUDED/EXCLUDED/UNCLASSIFIED`; different dimensions are ANDed. A
request counts once after matching, while only its matching components
contribute token and money values. The same request may appear in more than
one Provider/Model combination rank, so combination counts must not be
summed as a global count. User ranks count each request once. TTFT ranks
order the mean of known first-token times ascending; null samples do not
become zero and no-sample entities are excluded. Rank labels use current
names when available, otherwise frozen historical names and a deleted flag.
Cost and wallet filters do not infer present-day policy for historical facts.

The Manager contract is [Statistics OpenAPI](openapi/manager-statistics.openapi.yaml).
`POST /api/admin/statistics/home` accepts only `VALUATION` or `COST`;
`POST /api/admin/statistics/usage` also accepts `WALLET_DEBIT`. Home ranks have five entries;
usage ranks have ten. Responses include `snapshot_revision`, `snapshot_ms`,
`projection`, exact request/token sums, per-currency money coverage, trend
and rank arrays. The query cache has one-second TTL and at most 128 keys;
at most two statistics queries run concurrently with a three-second timeout.
A busy query returns HTTP 503 with code `1002`. This is finite-load
protection, not a general proxy throughput limit.

## Projection state and recovery

Terminal Evidence V20 and each immutable USD kind add durable pending markers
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

The SQLite/PostgreSQL registration has 19 ordered steps: accounting,
USD amount kind and statistics are steps 14–16 after the retained Pricing
Schedule step 13; User foundation is step 17, login step 18, and User
console/Groups/Key policy step 19. New writes use RatingContext V5,
CostFact V6, Settlement V3 and Evidence V20; retained V17–V19 and CostFact
V4/V5 stay readable.
Pricing V3 remains the new Rate Card write path and Pricing V2 remains
executable; the legacy schedule check is read-only. Take a complete database
and config backup before migration. Once the new schema or facts exist, do
not point an old two-mode binary at the database. Restore the full pre-upgrade
set only before new traffic; after new traffic, stop admission and use a
separately validated repair that preserves the new request and ledger facts.
No automatic downgrade or old-fact cleanup is provided. See [Request cost and
USD](request-cost-usd.md) and [Periodic pricing](periodic-pricing.md).

## Finite-load acceptance

The current User workload used 1,000,000 retained terminal requests over 90
days, 20 Providers, 100 Models, and three active Keys under two Users. Under
20 new requests per second for two 180-second phases, SQLite and PostgreSQL 17
each returned 7,200 successful proxy responses; User attribution was exact
with no cross-owner rows. SQLite home/usage API P95 was 2.85/484.28 ms;
PostgreSQL 17 was 2.85/317.14 ms. Chrome commit-to-visible P95 was
5,019/4,980 ms, respectively, and the slowest was below six seconds. The
test used a mock upstream and disposable databases; it does not establish
maximum throughput or real-provider behavior. See [capacity
acceptance](capacity-acceptance.md). The earlier [Task 19
report](../task/home-usage-accounting-evidence/task-19.md) remains a
historical Key-dimension baseline, not current User acceptance.
