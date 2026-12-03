# Home and usage accounting

Management and personal reads use immutable request evidence. The paired
SQLite/PostgreSQL base contains 43 business tables and 386 columns. The four
core tables `request_record`, `request_record_data`, `request_record_tool` and
`request_artifact` have 30/29/28/14 columns. Installation requires a fresh
database and independent empty storage locations; see [Deployment](deployment.md).

## Management pages and independent reads

Admin and fixed managers inspect gateway operations. Account/wallet governance
remains admin-only; every personal page remains bound to its live User session.

Management operational totals include ordinary and formal diagnostic requests.
Consumer User and Key filters and options require a saved downstream Key. Exact
consumer filters therefore include matching historical diagnostic rows with a
real Key. Management record rows identify the diagnostic initiator, using the
recorded historical consumer when the row predates actor-based execution.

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
`previous`, `models`, `analysis` and `options`. Records, User detail and Provider
Runtime links use these native contracts. Record lists retain `money_metric`;
amount and known-Token range bounds are not supported.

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
binds ownership to the live session and includes only `STANDARD`, for admin,
manager and ordinary User alike. This predicate applies to filters, options,
totals, ranks and detail lookup.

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

`GET /api/me/statistics/context` provides its option capabilities. The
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
The independent wallet ledger retains actual historical diagnostic debits.
Those entries omit the diagnostic request link and can account for a difference
between the wallet ledger and personal request/statistics debit totals.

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
modes require a usable card. Missing prices remain Unknown. Pricing uses
fixed units of one million Tokens and one Image/Request Count.

Each dispatch freezes its model, Rate Card, calendar, adjustment and committed
effective rational USD/CNY fact. Missing FX blocks dispatch in all four modes.
Startup supplies the global `PRESET` ratio of 72691/10907 CNY per USD when the
FX table is empty.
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
New formal diagnostics have W=0 and wallet settlement `NOT_REQUIRED`.
Their actual primary and tool costs follow each owner's original mode and
effective Rate Card. Exempt, known zero and incomplete pricing have separate
states.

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

## Bounded reads and records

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

Current focused correctness tests cover both database backends and real
product-browser flows. Performance evidence is a separate finite six-group
baseline under `benchmarks/baseline`; it does not establish production capacity
or a latency SLA. Million-scale datasets are SKIPPED_NOT_REQUIRED.
