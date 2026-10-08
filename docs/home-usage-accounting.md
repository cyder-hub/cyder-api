# Home and usage accounting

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

Admin and manager can read global operational statistics; all three identities
read only their own personal statistics through `/api/me`. Account and wallet
governance remain admin-only. See [fixed permissions](user-foundation.md).

## Personal whole-request aggregation contract

`cyder-domain::statistics::self_statistics` defines the separate personal
aggregation contract. Statistics epoch 3 maintains separate personal minute/day
projections. The personal usage/context APIs and dedicated
`/app/account/statistics` page are available for every enabled identity.
The operator's component statistics and existing personal Home retain their
established meanings.

Personal ranges are exactly `TODAY`, `YESTERDAY`, `LAST_SEVEN_DAYS`,
`LAST_THIRTY_DAYS`, `THIS_MONTH` and `LAST_MONTH`. They reuse the application
IANA calendar and UTC-millisecond half-open boundaries. Yesterday and last
month are complete local periods; other presets end at server `as_of`.
Rolling ranges start at local midnight six or 29 calendar days before today.
Today/month at their exact starting midnight are an empty range with no trend
buckets; the operator's existing non-empty range validation stays unchanged.
There is no personal this-week preset or custom-date input. Display buckets
reuse the existing DST-aware planner and 1,000-point bound.

Each request belongs to its immutable persisted `request_record.user_id`,
including retained V17–V19 rows without `username_snapshot`. Missing or
invalid User ownership is an integrity failure and cannot be guessed from
current Keys, usernames or groups. The two frozen model dimensions are the
actual PRIMARY physical model and the request's Logical identity. A physical
view assigns the whole request to PRIMARY or unknown. A logical view assigns
it to its Logical model, physical-direct when only PRIMARY is known, or
unknown when neither is known. A known Logical identity with missing PRIMARY
remains in that Logical group. IDs determine groups; names are the latest
frozen labels ordered by `(received_at, request_record_id)` within the selected
range, independent of ingestion order. Later rename, rebind or deletion does
not recategorize historical evidence.
Logical labels use the immutable Logical version's base public name; a called
patch suffix does not rename the Logical group or its historical option.

Physical/Logical model filters, Key-root ID and operation intersect the same
request set, independently of display grouping. They cannot select an owner,
Provider or internal cost. Both group views sum to the same complete-range
summary. A terminal request counts once: total is success plus error plus
cancelled; failures include error and cancelled, with cancelled also retained
as a separate count. Requests use `received_at` for range placement.

Text standard component Token leaves from PRIMARY and tools contribute to the
whole request. Chargeable and retained billable-leaf rows are eligible;
containers, reconciliation totals, detail rows, invocation totals, reasoning
subsets and image quantities do not add another Token total. Duplicate
effective leaves are an integrity error. Explicit known zero, unknown,
not-applicable and absent leaves retain distinct coverage. A cache ratio uses
only complete known uncached/write/read partitions. Images remain request
detail quantities and are never converted to Tokens. Token sums use checked
`u128`, coverage counts use checked `u64`; individual persisted quantities must
fit nonnegative `i64`.

Personal money is actual wallet debit in the User wallet currency, in checked
integer picos (one unit is 10^12 picos). A debit must match the signed ledger
delta, settlement amount and summed component allocation. An explicitly
settled zero is known; an absent unverified charge remains unknown or pending.
Partial settlement adds only the real debit and records incomplete coverage.
Known, unknown and pending counts are mutually exclusive request counts;
partial is a subset of known. A complete amount is unavailable while any
unknown, pending or partial request remains. Aggregate amounts use checked
`i128` and must travel to clients as decimal strings. Different wallet
currencies cannot be silently added. FX/USD projections and valuation
explanations never substitute for this ledger debit. Thus a PRIMARY charge
of one unit plus a tool charge of two units, verified against a three-unit
debit, yields one request and three units in either model view.

`StatisticsRepository::self_usage_snapshot` returns the subject's summary,
display trend, physical group page, logical group page and projection state
from one connection and transaction. PostgreSQL explicitly uses `REPEATABLE
READ READ ONLY`; SQLite establishes its WAL snapshot on the first read. Full
UTC days/minutes use the personal projections; disjoint subminute edges use
retained, subject/time-constrained facts and the active ingestion markers.
SQL aggregates and pages groups before returning them. Four 16-bit integer
limbs preserve exact wide sums across legal persisted `i64` rows without a
floating-point amount or SQLite signed-sum overflow. Both group pages default
to 50 rows and accept at most 100; changing a page does not change the summary
or trend. Trends contain at most 1,000 points.

The repository's `coverage_complete` requires a completed frozen source scan
and no relevant personal family pending work. USD waits alone do not withhold
verified wallet debit. During partial ingestion, request, usage and wallet
families can finish in different orders. Pending wallet coverage is counted
per source request before grouping, rather than inferred by subtracting
aggregated counts. Consequently coverage remains additive across both views
and the trend, while partially ingested family totals are explicitly incomplete.

`self_history_options` also uses one repeatable transaction for its count and
page. It reads only the subject's retained requests in the selected range,
with frozen physical/Logical names, Key-version names and operations. Revoked
Keys remain present in owned history. Search treats wildcard characters as
literal text; pagination accepts at most 100 options. Current groups, target
bindings and global model directories cannot add options or change labels.
`POST /api/me/statistics/usage` accepts only a fixed preset, typed physical or
Logical model filter, own historical Key filter, operation, and separate
physical/logical pages. `GET /api/me/statistics/context` accepts the same preset
plus option kind, literal search and paging (default 20, maximum 100). The
server returns the exact second-aligned `as_of_ms` used for its range; callers
cannot provide an owner, custom dates, timezone, Provider or cost filter.
Identity, Token sums and integer monetary amounts use exact strings. The
projection response exposes only selected-subject range/filter queues and
data-update time, without global rebuild cursors, source IDs or financial
internals. See [Self Account OpenAPI](openapi/self-account.openapi.yaml).

Both endpoints and personal Home use the existing `MetricsService` cache
instance shared with administrator statistics: one-second TTL, at most 128
ready/in-flight keys, two accepted backend reads and a three-second response
timeout. Personal keys contain query namespace, User, credential epoch,
timezone, exact range/as_of, filters, search and paging. Authentication runs
before cache lookup. Timeout or cancellation relinquishes response/in-flight
state, while an already accepted read retains its concurrency permit until
the database operation finishes. Queued cancelled reads never start; late
results cannot populate a cleared or replaced cache cell. Capacity and timeout
responses are safe 503 messages, and personal responses use `no-store`.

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

## Operations time ranges, filters and model pages

Management Home and Usage support REQUEST and COMPONENT views over one repeatable read-only snapshot. REQUEST counts each retained request once, including hosted-tool requests; COMPONENT analyzes matching execution components and cannot be summed as a unique request total. WALLET_DEBIT is available only in REQUEST view and comes from posted ledger facts. Personal endpoints remain session-bound, whole-request and User-owned.

The configured IANA timezone governs preset and local-time resolution, including explicit ambiguous DST offsets and rejection of nonexistent local times. Each query selects one fixed previous-period comparison: an unfinished calendar preset uses the same local progress in the previous period, while a custom range uses the immediately preceding equal-length interval. Calendar truncation, differing coverage lengths, definition mismatch and zero baselines are explicit. Current and comparison series share the 1,000-point limit.

Provider, physical/Logical model, User, historical Key, protocol, Channel API, operation, response mode, traffic source, request status and closed failure category filters apply together to the same frozen component, rather than matching different leaves of a hosted request. Historical selectors use the same range/predicate and retained names, including deleted objects. A historical Key selector is a narrow operations read, never general User or Key administration. Model groups use database ordering and bounded pages; links to Request Records preserve the resolved absolute range, view and exact predicates.

Duration and dispatched-primary TTFT use versioned sparse integer histograms and exact moments. P95/P99 return bounds and coverage/low-sample information; missing or inapplicable samples do not become zero. Streaming primary output rate uses valid complete output and its defined interval. These historical quality facts differ from coarse current-process Prometheus buckets. Currency amounts remain exact decimal pico strings; currencies, valuation, internal cost and posted debit stay separate.

The shared query cache retains a one-second TTL, 128 ready/in-flight keys, two accepted reads and a three-second caller budget. An accepted backend keeps its slot after caller timeout/cancellation until completion. Clear cancels queued reads, completes all waiting callers and prevents old results from refilling the cache. Bounded rejection and projection state are explicit. See [Statistics OpenAPI](openapi/manager-statistics.openapi.yaml).

## Projection state and recovery

Terminal Evidence V20 and each immutable USD kind add durable pending markers
in their own transactions. The existing Metrics supervisor worker consumes
them after commit every second; no new supervisor task or in-request aggregate
scan was added. The six minute/day request, token and money rollups plus
lifetime, ingest and rebuild state are derived from retained facts. Two additional
`statistics_self_minute`/`statistics_self_day` tables hold whole-request personal
dimensions and coverage, with User/time and User/Key, physical, Logical and
operation/time indexes. REQUEST, USAGE and wallet SOURCE each update their
personal and operator deltas with their ingest marker in the same transaction.
Wallet unknown observations also receive a source marker; settled zero needs no
debit ledger row, and unavailable charges never become known zero. USD completion
updates operator money only. `BUILDING`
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
current Manager API exposes status through statistics pages but offers admin-only reconcile/repair commands under the existing SystemGovernance permission; manager remains read-only for repair and commands have durable execution phases. It does **not** offer an ordinary User rebuild endpoint. Do not delete projection tables or
manually adjust the ledger as a recovery shortcut. Escalate an integrity
conflict in immutable facts rather than forcing a derived number to match.

The SQLite/PostgreSQL registration has 25 ordered steps: accounting,
USD amount kind and statistics are steps 14–16 after the retained Pricing
Schedule step 13; User foundation is step 17, login step 18, and User
console/Groups/Key policy step 19, sensitive content step 20, fixed roles and
User TOTP step 21, and personal statistics step 22. Step 22 atomically resets
all eight rebuildable minute/day rollups and ingest/lifetime/rebuild state to
epoch 2. It preserves source requests, identity, usage/cost/USD facts, settlements,
ledger and wallet balances. Existing Metrics performs the bounded rebuild;
statistics remain BUILDING until the frozen scan and pending work drain, and
LAGGING while USD completion is outstanding. Step 23 adds durable operation records; step 24 adds eight operations projection tables and resets only rebuildable statistics to epoch 3; step 25 adds notifications. Production writers use one fixed
epoch 3 constant; test-only fixtures explicitly pinned before step 22 retain
their historical epoch 1 contract. New writes use RatingContext V5,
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
acceptance](capacity-acceptance.md). The earlier Task 19 report
(`task/home-usage-accounting-evidence/task-19.md`, not included in this checkout)
remains a historical Key-dimension baseline, not current User acceptance.


### Whole-request personal query acceptance (PRE1-02)

The following retained PRE1-02 evidence used the then-current 22-step schema and
statistics epoch 2. Its historical fixture retained 1,000,000 requests across 90 days,
with two authenticated Users and wallets, six historical Keys, 100 physical
Models, six Logical Models, frozen renames/rebindings, hosted-tool leaves and
unknown evidence. It has no reduced-size acceptance override. Source rows and
personal projections were seeded for read measurements; bounded recovery then
uses the real repositories and one newly persisted Evidence V20 receipt.

Each repository backend runs 54 shapes: all six presets without filters, with
physical/Key/operation and Logical/Key/operation filters, four historical-option
kinds, and both group-page boundaries. Every shape has one first read and 20
sequential direct reads with exact request, leaf Token, wallet-coverage, trend,
group-order, label and pagination assertions. These reads bypass the HTTP
cache. EXPLAIN captures the actual query builders; retained requests and personal
projections use subject/time or trusted owned-Key/time indexes. The SQLite
reader orders params/segments before rollups and materializes only bounded
subminute edge records, preventing unused day arms and edge expansion from
scanning full history.

The production-router gate repeats the same 54 shapes and reports cache hits,
coalesced waiters and actual bounded read starts separately. A one-second
`as_of` change can produce a new key while the previous result is still cached;
repeat calls are therefore not automatically counted as cache hits. The mixed
administrator/two-User usage/context test fills 128 keys, observes two read
owners, rejects a 129th key, cancels queued callers, verifies timeout cleanup
and fences late results before retrying. Existing Metrics runs a 500-source
scan and consumes 1,500 resulting work items without changing financial facts.
No additional supervisor task or product configuration is introduced. Instance
observers and gates exist only under the development `test-support` feature.

| Gate | SQLite 3.50.2 | PostgreSQL 17.10 |
| --- | --- | --- |
| Repository, 54 shapes / 20 reads each | Passed; maximum 1,356.77 ms | Passed; maximum 1,213.72 ms |
| Production API, 54 shapes / 20 repeats each | Passed; maximum 1,299.31 ms | Passed; maximum 1,182.46 ms |
| Mixed 128-key / two-owner API budget | Passed | Passed |
| Bounded source recovery / restart | Passed | Passed |

These measurements used Linux x86_64, an AMD Ryzen 9 7950X and Rust 1.97.1;
repository reads used a fixed nearly complete month-end day, while production
API reads used the server's actual clock. The three-second limit applies to the
complete request, including admission, snapshot aggregation and both pages.
The recovery test scans three batches of 500, ingests a concurrent real receipt,
checks duplicate ingestion and resumes at cursor 1,500 after reconnecting. One
SQLite write-contention result retained its unfinished marker and completed on
one serial retry, matching the existing worker contract. Financial facts,
settlements, ledger and balances stay unchanged. This proves bounded partial
recovery; it does not claim a completed million-request rebuild or production
throughput. Both final production API runs passed. The raw timing, plan and recovery
records are retained with the PRE1-02 task 15 verification log; subsequent
query, index, ingestion or cache changes require the affected current finite gate to rerun. All million-scale tests/verification are now SKIPPED_NOT_REQUIRED and are never a current completion requirement.

### Current operations capacity boundary

The required current fixture is fixed at 100,000 source requests across 90 days, with both SQLite and PostgreSQL 17, complete bounded rebuild, 90 READY query shapes, one cold and 20 hot reads each, exact source/financial digest checks and the production-router 20-caller ownership gate. The three-second/two-read/128-key limits remain unchanged. Still-valid large results may be reused after relevant source hashes and fixture contracts are checked. All million-scale data tests and verification are explicitly SKIPPED_NOT_REQUIRED, including personal and production HTTP variants.

The controlled resource regression separately records four concurrent loopback proxy calls per phase, without operations load and then with 10,000 pending notifications, 20 statistics callers and an actual management CAS write. It checks exact wallet/Evidence and shutdown ownership. The baseline precedes the loaded phase, so cache warmup and fixture order affect their difference; /proc process high-water RSS is cumulative. These measurements verify isolation and bounds, not vendor or whole-system capacity.
