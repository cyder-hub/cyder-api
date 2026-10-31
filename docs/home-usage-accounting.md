# Home and usage accounting

Current management and personal reads use immutable native Evidence V24 facts.
The paired SQLite/PostgreSQL chain has 31 registrations, 43 business tables and
401 columns, with a maximum of 30 columns per table. The four core tables
`request_record`, `request_record_data`, `request_record_tool` and
`request_artifact` have 30/28/26/14 columns. Step 31 converts supported V22/V23
sources; normal writes and reads accept V24 only. See the
[current upgrade and recovery guide](database-refactor-phase3-upgrade.md).

## Management pages and independent reads

Admin and fixed managers inspect gateway operations. Account/wallet governance
remains admin-only; every personal page remains bound to its live User session.

Management Home shows current Provider, physical/Logical Model, Rate Card,
User/enabled-User and User Group counts, current USD/CNY, today's Request
summary and retained-history summary. All three monetary views appear together.
Home has no business filters, trends, model table, comparison, navigation cards,
personal wallet or connection Base URL. Resources/FX, today and lifetime can
finish or fail independently; a slow lifetime read does not hide today's data.

Usage Statistics defaults to the last seven dates and REQUEST. Its time,
Provider/physical-model cascade, Logical Model and operation are directly
visible. More filters adds historical User/Key, primary kind and closed request
attributes; all business restrictions combine with AND. Provider previews load
their own model options without changing the applied filter. Reset preserves
the time selection. REQUEST/COMPONENT changes the whole page.

The current summary displays requests, authoritative Tokens and pricing/cost/
wallet together; REQUEST additionally displays success rate and four eligible
performance measures. Expandable analysis loads once on demand and adds
first-response timing and P95/P99 histogram intervals. COMPONENT has no success
rate or independent performance. Three current-only charts show requests,
Tokens and all monetary views. Legends, tooltips and keyboard-accessible data
stay local and do not cause queries or navigation.

One model table groups by Provider, physical Model or Logical Model. Its five
sorts are requests, Tokens, pricing, cost and wallet, in both directions; page
sizes are 20/50/100. Sorting/grouping/paging reads models alone at the existing
anchor. Latest names, disabled/deleted states, duplicate-name IDs and
physical-model Provider prefixes remain explicit. There is no User/Key ranking,
drilldown or chart-driven filter mutation.

The management API under `/api/admin/statistics` consists of GET `context` and
`overview`, and POST `resolve-range`, `today`, `lifetime`, `current`,
`previous`, `models`, `analysis` and `options`. The definition is statistics
epoch 4 / quality 2 / histogram 1. Definition conflicts return 409; clients do
not adopt a future definition automatically. The retired combined `home`/
`usage` and system usage endpoints return 404. Records, User detail and Provider
Runtime links use the native contracts. Record amount and known-Token range
bounds are retired and rejected; `money_metric` remains supported.

Every management block is independent. Only current's summary, quality and
trend share a database snapshot. Other blocks share ranges, filters and cutoff,
without a cross-request MVCC promise. Filters/time/view clear affected blocks;
table controls clear models only. Retrying a failed block preserves the anchor
and other results. Options share the same two-read queue, retain the submitted
search when loading more and discard obsolete responses. Hiding the page
cancels unfinished reads; returning resumes only interrupted blocks. Account
changes clear all prior ownership. URL state stores applied controls, never
anchors, results or unapplied drafts. See
[Statistics OpenAPI](openapi/manager-statistics.openapi.yaml).

## Personal whole-request aggregation contract

The three personal entries are Account overview (`/app/account`), Usage analysis
(`/app/account/statistics`) and Request records (`/app/account/records`). Each
binds ownership to the live session, for admin, manager and ordinary User alike.

Account overview reads `GET /api/me/overview`, `GET /api/me/statistics/today` and
`GET /api/me/statistics/lifetime` independently. Account/credit and today's four
summary values appear before a slower retained-history total. Resources include
owned Key capacity, authorized model count and the actual selectable Base URL.
The cumulative section shows requests, authoritative total/input/output Tokens,
paired cache rate when applicable, and wallet debit. Its range is all retained
own requests before the returned cutoff, independently of analysis filters.

Usage analysis first calls `POST /api/me/statistics/resolve`. The configured IANA
timezone resolves eight choices: last 1H, last 24H, today, yesterday, last seven
or 30 calendar dates, this month and last month. The default is last seven days.
Custom ranges include both selected dates, accept at most 31 local calendar
dates and reject future dates. Today ends at the server's whole-second anchor.
The current/previous ranges, automatic granularity and calendar/DST adjustments
are explicit. Calendar selections compare with complete preceding days or months,
including today against all of yesterday and this month against all of last month;
the current range ends at the query cutoff. Seven/30-day and custom selections
compare the same number of complete preceding local dates. Last 1H/24H use adjacent
absolute windows. Personal buckets use minute/five-minute/hour/day for spans up
to 1H/2d/14d/longer, with at most 1000 points. These personal limits remain independent of management time selection.

The same time selection, `as_of_ms` and model/Key/operation filters feed three
independent reads:

- `POST /api/me/statistics/current`: one current-range snapshot and scan for
  core summary, detailed Tokens, success-only performance and trend.
- `POST /api/me/statistics/previous`: prior core summary from ordinary columns,
  without detailed billing, prior trend or model ranking.
- `POST /api/me/statistics/models`: one selected physical or Logical grouping,
  exact full-result descending rank by requests, authoritative total Tokens or
  wallet-currency debit, then a 50-row page by default (allowed 1–100).

Current and models start together; previous starts after current succeeds.
Current failure leaves models usable and marks the unstarted comparison as
not executed. Retrying current retains the anchor and then completes the missing
comparison. Tokens compare known saved totals even with partial coverage;
entirely unavailable usage remains incomparable. Actual posted debit
comparisons require known posting amounts for all requests and the same currency,
independently of pricing or settlement completeness. All four comparisons use
signed relative percentages: a zero baseline with activity is +100%, activity
falling to zero is -100%, and two zeroes are +0%. Success rate uses relative change
as well; an empty period contributes zero for comparison while its main rate
remains labeled No requests.

Only current's summary/details/trend share a read snapshot. Independent blocks
share business ranges and filters, without a cross-request MVCC snapshot. Late
commits can briefly change their counts. Sorting/grouping/paging reads models
alone at the existing anchor. Request, Token and wallet trends are all displayed
from current's existing data, without a metric selector or additional reads. A business
time/filter change clears affected results and resolves a new anchor. The URL
stores only personal controls, never anchors or results; re-entry resolves
relative ranges against the new server time. Time, model, Key and operation
filters are directly visible. Custom drafts remain local until Apply; the
selector then shows both applied dates. Opening a custom draft resolves fresh
TODAY metadata for its server-timezone calendar limit, independently of the
retained result cutoff. This metadata read shares the page's two slots and User
fence, does not replace the result anchor, and cancels on dialog close, hidden
page or account change. There are no personal drilldown or conditional cross-page
links.

`GET /api/me/statistics/context` retains its historical option capabilities. The
personal Key directory omits dates and includes owned revoked and never-used
Keys. Model selection reuses `GET /api/me/request-records/filters`, merging the
complete authorized directory and own retained history, with current labels
preferred. Picker paging retains the submitted search and its raw offset even
when the search draft changes; submitting a new search clears the old result set.
Display grouping remains independent of the business model filter.
All data APIs return `no-store`, reject another User, Provider, internal-cost or
caller timezone, and expose closed busy/timeout reasons. See
[Self Account OpenAPI](openapi/self-account.openapi.yaml).

A terminal request counts once; success, error and cancelled remain distinct.
Tools contribute their saved usage and money, not another primary call. Reads
use saved whole-request token lower bounds and known input/output/cache/image
summaries, covering all applicable modalities and owners. They do not add
parent totals to DETAIL rows or infer Tokens from images. Record details read saved JSON on demand; every statistics block, including
current, analysis and ranking, reads only ordinary columns.
Unknown, known zero and inapplicable values remain distinct. Quantities and
wide sums travel as exact decimal strings; clients use BigInt and convert only
final chart coordinates to floating point. Personal numeric displays omit
repeated lower-bound prefixes; exact numeric hover contains only the full integer.
Numeric and chart hover no longer adds partial-coverage text or a partial-only
hint icon. Trends plot known saved values and use zero for missing/unknown chart
quantities, including incomplete-query points; hover and accessible data use the
same zero display. Source facts and summary comparisons retain their existing
coverage semantics. Distinct colored solid lines match the legend and tooltip
markers; points appear on hover, or persist when the chart has only one bucket.
Missing upstream usage, errors/cancellations without saved usage and inapplicable
Token measures can leave a bucket without a valid quantity. An absent cache-write
detail category displays zero; explicitly unknown detail samples retain their
state. Hover shows exact values once;
day buckets show `YYYY-MM-DD`, finer buckets `YYYY-MM-DD hh:mm:ss`, with an offset
note for intraday ranges spanning offset changes. Wallet axis ticks retain enough
precision to distinguish small amounts independently of aggregate display rounding.

Personal money is actual posted debit in the User wallet currency, not
valuation or a guessed future settlement. A positive request debit must match
the one signed `COST_DEBIT`; inconsistent ownership/amount or a missing required
ledger association fails closed. A posted zero is known even when usage,
pricing or settlement is incomplete. Partial pricing retains actual known
wallet debit and separately reports incomplete coverage. It does not create
pending projection/FX work or authorize an automatic later debit. Aggregates
sum exact picos with checked wide integers; different currencies are not
silently added. One primary contribution plus any number of actual tool contributions remains
one request and at most one real debit in either personal grouping.

## Owner pricing, wallet and saved USD

Each primary or actual tool owner stores three independent nonnegative i64
pico amounts: P in its pricing currency, W actually charged in the User wallet
currency, and U as its frozen saved USD amount. Cost participation projects P/U
only when the owner's cost bit is set. Wallet projects W/U only when W is
positive. W=0 contributes neither wallet original money nor wallet USD, even if
U>0; W>0 with U=0 remains a real tiny debit. Request totals sum these owner facts.
They never subtract a tool from a parent total or reconstruct a primary amount.

The four modes retain independent Wallet debit / Cost included switches:
`VALUATION_ONLY` off/off, `WALLET_ONLY` on/off, `COST_ONLY` off/on and
`WALLET_AND_COST` on/on. New scenes default to COST_ONLY without a card; wallet
modes require a usable card. Missing prices remain Unknown. Pricing V5 keeps
fixed units of one million Tokens and one Image/Request Count.

Each dispatch freezes its model, Rate Card, calendar, adjustment and committed
effective rational USD/CNY fact. Missing FX blocks dispatch in all four modes;
login and health/readiness remain available so management can initialize FX.
An owner applies its own adjustment and half-up rounding once. Tool conversion
goes directly from its original currency to the wallet currency. Compatible
tool observations merge only after their P/W/U values have been rounded;
different contexts or participation remain separate. Request totals are not
adjusted or converted again. Current prices/FX never rerate saved facts.

The accounting bits mean cost included (1), wallet required (2), and positive-W
wallet USD included (4). Pricing bits distinguish unpriced usage, unknown usage
and adjustment; the request adjustment bit includes any owner adjustment.
Usage flags distinguish known zero, unknown and inapplicable quantities.
Saved JSON explains usage, price lines, images and frozen references; ordinary
P/W/U amounts remain authoritative even if explanatory line sums differ.
A before-adjustment subtotal is not reconstructed. Tools contribute usage and
money, never another primary request, TPS or guessed ledger entry. One terminal
graph posts at most one real debit equal to the sum of all W values.

Aggregates use checked wide integers. Counts, quantities and amounts travel as
exact decimal strings; the UI uses BigInt until final chart coordinates.
Original currencies are kept separate and paired with saved USD. Aggregate
money displays three decimal places while record/model amounts retain exact
saved precision. Zero displays as zero without implying complete usage,
pricing or settlement. See [USD ownership](request-cost-usd.md).

## Management time, comparisons, TPS and cache

Management has 11 presets: last hour, last 24 hours, today, yesterday, last
seven/30 dates, this/last month, this/last year and last 365 dates. The configured
IANA timezone and a whole-second server cutoff determine the range. There is
no THIS_WEEK. Custom local date-times require seconds and explicit resolution
of ambiguous offsets; nonexistent times, future ends and spans over 1827
absolute days are rejected. Custom has no previous period. Calendar presets
compare complete prior calendar periods; rolling hour/day windows compare
adjacent equal absolute spans. Buckets stay within 1000 points, selecting
minute/five-minute/hour/day/month and coarsening when necessary. Personal
eight-preset and 31-local-date contracts above remain unchanged.

Counts, Tokens and money use signed relative changes, with New for a zero
baseline and new activity, -100% when activity falls to zero and +0% for two
zeroes. Management success rate uses signed percentage-point subtraction.
Money comparisons/axes use a sole original currency only when the effective
currency union permits it; otherwise they use saved U, never current FX.

For a record, N is saved primary output Tokens, E total duration, S upstream
send offset and T first-token offset. Valid streaming output with N>1 and E>T
uses `(N-1)*1000/(E-T)`; non-streaming or supported fallback uses
`≈N*1000/(E-S)`. Invalid/missing bases are unavailable. Aggregate generation
and end-to-end TPS divide summed eligible successful quantities by summed
eligible durations rather than averaging per-request ratios. Mean duration,
TTFT and analysis intervals retain their own valid sample counts. Histogram
P95/P99 return the actual containing interval, without invented point values.

Cache rate uses known C/I only when I>0 and 0<=C<=I. C=0 is valid 0%; unrelated
partial output does not hide known input. The numerator and denominator share
the same eligible request set, including selected success/error/cancelled
requests. Buckets/groups merge counts, not percentages.

## Bounded reads, records and migration

All statistics read ordinary columns only: no detail/billing/diagnostic JSON,
JSON length or JSON parsing. Primary and tool scans use independent batches of
at most 512 rows; a single parent with more than 512 tools is not truncated.
Request counts occur once on the primary; filters apply to the actual owner
in COMPONENT. Model ranking uses exact integers, keeps known zero before
unknown, uses stable ID ties and accumulates at most 100 selected groups.

Management/personal records and statistics share two executing slots and at most
128 accepted reads per AppState, including running reads. Startup-only
`query_read.timeout_seconds` defaults to 300 seconds including admission, SQL
and response preparation. Cancellation retains ownership until actual cleanup;
cancelled queued work never starts. There is no result cache, statistics worker,
projection table, rerating or USD backfill. Ranking/paging is not a fixed-latency
or zero-scan promise.

Record lists use narrow ordinary summaries and saved owner totals. Explicit
record details read saved JSON and all tools by ordinal; Artifact bodies load
only on request. Personal detail exposes permitted wallet pricing and actual
posted consumption without internal cost, transforms or upstream credentials.
Retained facts, body bytes and wallet transactions are not rewritten by reads.

Current 31 requires Source30's tool table to be empty before conversion and
refuses incompatible saved money atomically. Do not delete historical tools to
satisfy that guard. Historical steps 27–30 remain frozen; only prefixes crossing
28/29 apply their resets. Matched program/UI/YAML/Secrets/DB/Artifact recovery
requires the documented complete set and PostgreSQL physical backup/WAL path.
See the [upgrade guide](database-refactor-phase3-upgrade.md).

Current bounded correctness, paired PostgreSQL and real product-browser gates
are recorded by the registered V24 tests and browser fixtures. Million-scale,
throughput, production capacity/deployment and real Provider validation are
SKIPPED_NOT_REQUIRED. The following measurements remain historical evidence for
their named implementations and do not describe the current storage or SLA.

## Historical finite-load acceptance (projection implementation)

The prior projection implementation used 1,000,000 retained terminal requests over 90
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

### Historical operations capacity boundary

The previous projection-stage fixture was fixed at 100,000 source requests across 90 days, with both SQLite and PostgreSQL 17, complete bounded rebuild, 90 READY query shapes, one cold and 20 hot reads each, exact source/financial digest checks and the production-router 20-caller ownership gate. These historical three-second/two-read/128-key settings describe the previous implementation. The facts-only phase does not rerun this capacity matrix. All million-scale data tests and verification are explicitly SKIPPED_NOT_REQUIRED, including personal and production HTTP variants.

The controlled resource regression separately records four concurrent loopback proxy calls per phase, without operations load and then with 10,000 pending notifications, 20 statistics callers and an actual management CAS write. It checks exact wallet/Evidence and shutdown ownership. The baseline precedes the loaded phase, so cache warmup and fixture order affect their difference; /proc process high-water RSS is cumulative. These measurements verify isolation and bounds, not vendor or whole-system capacity.
