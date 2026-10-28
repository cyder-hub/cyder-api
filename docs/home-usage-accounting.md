# Home and usage accounting

Management Dashboard and Usage Statistics read immutable V22/V23 request facts and
posted wallet transactions. Admin and manager inspect gateway operations; all
three enabled browser identities use only their own session-bound personal
Account overview and Usage analysis. Account/wallet governance remains admin-only.
Current migration and recovery are described in the [phase-three guide](database-refactor-phase3-upgrade.md).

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
to 1H/2d/14d/longer, with at most 1000 points. Management selection is unchanged.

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
parent totals to DETAIL rows or infer Tokens from images. Explicit detailed
usage expands `billing_json`; ordinary totals and ranking do not parse JSON.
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
silently added. One primary contribution plus one tool contribution remains
one request and one real debit in either personal grouping.

## Configure and interpret accounting

Each supported model scene has an `accounting_mode` and optional card binding.
The UI presents independent Wallet debit and Cost included switches:
`VALUATION_ONLY` is off/off, `WALLET_ONLY` on/off, `COST_ONLY` off/on and
`WALLET_AND_COST` on/on. New scenes default to `COST_ONLY` with no card; missing
prices remain Unknown. Wallet modes require a configured usable card. Source 28
modes/bindings are retained through 29/30; only an upgrade crossing historical 28
first applies that phase's `VALUATION_ONLY`/no-card reset.

Pricing V5 fixes Token units at one million and Image/Request Count at one.
USD/CNY prices, schedules and adjustment versions are frozen before execution.
One effective committed USD/CNY fact is shared by wallet conversion, tool
normalization and all three saved USD totals. No effective fact blocks model
dispatch in all four modes; login and health/readiness remain available.
Initialize FX through management. A refresh failure retains an already valid
fact; current prices or FX never re-rate saved requests.

`VALUATION` includes applicable rated owner contributions. `COST` includes only
owners whose frozen mode includes cost; it does not claim a Provider invoice.
`WALLET_DEBIT` is actual wallet participation and posting. Each owner applies
its own adjustment and half-up rounding once. Tool wallet conversion goes
directly from its original currency to the wallet currency. Request totals
are not adjusted again. Saved original-currency and USD summaries remain
separate, with explicit partial/unknown statuses. A zero amount does not by
itself establish complete settlement.

For one request valued at USD 5 plus a USD 2 tool, where only the primary debits
the wallet and only the tool includes cost, the totals are valuation USD 7,
cost USD 2 and wallet USD 5 if those are the actual saved/posting facts. In a
component view the saved USD tool share plus primary remainder equals the
request USD total for each measure. Unknown contributions are not fabricated
as zero, and tools do not gain independent request counts or TPS.

## Time ranges, filters, TPS and cache

Management REQUEST and COMPONENT views read one repeatable read-only snapshot.
The first counts unique parent requests; the second separates primary/tool
contributions and supports all three money measures, including saved wallet
USD shares. The selected money measure and exact filters reach SQL before
pagination and are preserved in record drilldowns. Personal statistics always
remain User-owned whole requests and wallet money.

The configured IANA timezone resolves presets and local boundaries, including
explicit DST offsets and rejection of nonexistent local times. Fixed previous
period comparisons retain their progress/equal-length definitions and coverage.
Historical identity selectors use retained versions and current permission
checks, not current model/Key metadata as a substitute for request ownership.

For a record, N is saved primary output Tokens, E total duration, S upstream
send offset and T first-token offset. Valid streaming output with N>1 and E>T
uses `(N-1)*1000/(E-T)`; non-streaming or supported fallback uses
`≈N*1000/(E-S)`. Invalid/missing bases are unavailable, never zero or infinity.
Aggregate generation TPS uses summed valid successful `(N-1)/(E-T)` samples;
end-to-end TPS uses summed valid successful `N/(E-S)` samples, each scaled by
1000 and displayed with its own coverage. Ratios are not averaged and tools
have no independent speed. Duration/TTFT quality retains bounded integer
histograms and applicable-sample information, distinct from Prometheus buckets.

Cache rate uses known C/I only when I>0 and 0<=C<=I. C=0 is valid 0%; unrelated
partial output does not hide known input. Aggregate numerator and denominator
come from the same eligible request set, including selected success/error/
cancelled requests. Buckets/groups merge counts, not percentages. Detailed
owner cache values use that owner's JSON usage, not duplicated parent totals.

## Query budget and current migration

Management/personal records and statistics share two executing slots and at most
128 accepted reads per AppState, including the executing reads. The startup-only `query_read.timeout_seconds` default is
300 seconds, including waiting, SQL and response preparation. Cancellation
retains the backend permit until actual cleanup; cancelled queued work never
starts. Each data read uses one snapshot with bounded pages and checked exact sums,
without a result cache or persisted statistics projection. Today, lifetime and
previous use ordinary columns. Model paging validates the matching range with
bounded ordinary reads before exact ranking, then accumulates only selected
groups; paging is not a zero-scan or fixed-latency promise. Only current loads
detailed billing JSON. Each personal page schedules at most two data reads,
including option searches and the funding dialog. Hiding the page cancels
unfinished work; same-account visibility/verification recovery resumes only
interrupted blocks, preserving successful and failed terminal blocks. Local
read retries do not refresh other blocks. See
[Statistics OpenAPI](openapi/manager-statistics.openapi.yaml).

The current30-step chain reaches 43 tables/389 columns (maximum 30); core request
tables have 30/30/12/14 columns. Step 30 preserves Source 29 request JSON, money,
wallets, enabled plans and sessions while replacing diagnostic/audit/notification
state. New writes are V23; retained V22 remains readable. Only earlier prefixes
cross the frozen28/29 resets. See the
[current upgrade guide](database-refactor-phase3-upgrade.md). Missing-price, unknown-usage and incomplete-settlement coverage remain
explicit. MISSING_FX/PENDING_PROJECTION are retired categories, not current
background work. Integrity errors do not trigger rerating, ledger repair or
another debit.

The following capacity/projection acceptance sections are historical evidence
for their named implementations. They do not describe current query storage,
current migrations or new performance guarantees. Million-scale validation is
SKIPPED_NOT_REQUIRED; current bounded correctness/SQL-plan/real-browser evidence
is recorded in tasks 34/35.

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
