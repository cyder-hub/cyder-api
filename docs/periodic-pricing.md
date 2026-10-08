# Reusable pricing schedules

This guide is for the single administrator who maintains gateway prices. A
Pricing Schedule owns calendar and time matching; a Rate Card owns prices and
references a schedule by ID. Several cards can reference one schedule. A new
schedule version changes the matching rule for all of them when that version
becomes effective, without republishing each card.

## Configure one schedule and several cards

1. Open **Pricing → Pricing Schedules** (`/app/admin/pricing-schedule`).
   Create a schedule with a name, `name_key`, IANA timezone, one or more base
   rules, and an effective time. Each base rule has a day kind and one or more
   intervals. The UI accepts `24:00` as an end time.
2. For a DeepSeek-style weekday schedule, choose `Asia/Shanghai`,
   `MONDAY_TO_FRIDAY`, and intervals `09:00–12:00` and `14:00–18:00` on one
   rule. Enter specific holiday dates in **Exclude dates**. For example,
   `2027-05-01` illustrates a manual exclusion; this guide does not assert an
   official holiday calendar. Each date belongs to its stated year and must be
   maintained again for later years.
3. If a weekend is a working day, add its exact date to **Include dates** and
   select the rule whose intervals should apply. For example, include
   `2027-05-08` using the weekday rule to apply the two intervals on that date.
   Inclusion uses only that rule's intervals, regardless of its normal day
   kind. If the same date is also excluded, exclusion wins. Preview an absolute
   time near each boundary and inspect the local date, match and reason.
4. Open each Rate Card editor. Select this schedule, then set a **default
   price** and an **alternate price**. A matched interval selects the alternate
   price; all other instants select the default price. Either price can be
   higher. The card stores the schedule ID and its two price profiles, not a
   copy of the rules. Save each card as Pricing V3. The schedule detail shows
   current, future and historical referencing cards.

Intervals are `[start, end)`: `12:00` is outside `09:00–12:00`.
`00:00–24:00` covers a full local day. Crossing midnight in one interval,
equal endpoints and custom weekday sets are invalid. Base rules are combined
as a union when neither date override applies. There is no bundled holiday
calendar, import, automatic year rollover or network sync.

## Publish changes and inspect evidence

Open a schedule's detail, copy an existing version into the editor, change
rules or dates, preview, and **publish a new immutable version** with its
effective time. The editor keeps the original version intact. Publishing uses
the schedule revision to reject a concurrent stale edit. A schedule has at
most one uncancelled future version; cancellation is limited to a future
version and is refused when it would leave a referencing Rate Card without an
effective schedule at its start. Renaming or archiving the root does not
rewrite versions or past request evidence.

At send time, the gateway uses one `pricing_at` to select the effective Rate
Card and schedule versions. If time or a publication crosses the pre-send
boundary, the gateway rechecks the selection before dispatch. A stream that
has already dispatched keeps its captured versions and price throughout the
stream. A new schedule version can therefore change both cards in the example
while leaving an in-flight stream on the previous version. The Rate Card
version digest stays the same; the selected schedule version changes the new
request's rating input fingerprint.

For a billed request, open the Request Record cost facts. Its component shows
the Rate Card ID/version/schema, selected price profile, and the **actual
schedule ID/version/digest and matched result**, including when the default
price was chosen. Cost lines, CreditSettlement and credit debit use this
frozen evidence. Cost Analysis does not rerate old requests when a schedule
changes. Missing usage may produce a partial settlement with known amounts
debited and unknown exposure recorded separately.

## Convert old inline periodic cards

Old Pricing V2 versions remain readable and executable with their original
inline timezone/windows, prices and digest. A new card or version must use
Pricing V3. In the Rate Card editor, select an old version to reuse its price
parameters, including tiers and image specification prices. Its old inline
conditions appear read-only; choose a shared schedule before publishing the
new periodic version. The editor blocks a periodic submission without a
schedule. Existing versions and already settled costs are never rewritten.

Use **Pricing → Rate Cards → Legacy schedule check**
(`/app/admin/rate-card/legacy-schedule-check`) after conversion. The
read-only check scans every card and version in one database snapshot, including
archived or unbound cards. `CURRENT` and uncancelled `FUTURE` V2 inline
periodic versions block configuration transition. `HISTORICAL` and
`CANCELLED` versions remain listed but do not block that status; ordinary V2
standard prices are excluded. The result carries one `checked_at`, counts,
details, and `configuration_transition_ready`. Refresh to obtain a new
snapshot. A failed or incomplete check cannot mean ready.

“Configuration transition ready” means that no current or future legacy
inline periodic version was found at `checked_at`. It does **not** authorize
deleting old conditions or tables, and it does not check in-flight request
drain. The old mechanism's retirement is a separate release. Existing real
legacy blockers do not prevent deploying this transition.

## API and ownership

All paths below are under the fixed `/api/admin` root and require administrator
authentication. The schedule API offers
`GET /pricing-schedule/list`, `POST /pricing-schedule`,
`GET|PUT /pricing-schedule/{id}`, `POST /pricing-schedule/{id}/version`,
`POST /pricing-schedule/{id}/version/{version_id}/cancel`, and
`POST /pricing-schedule/preview`. The Rate Card API writes
`pricing_schema_version: 3`; periodic pricing contains `default_profile`,
`alternate_profile` and `schedule_id`. The read-only check is
`GET /rate-card/legacy-schedule-check`. See the
[Pricing Schedule OpenAPI](openapi/manager-pricing-schedule.openapi.yaml),
[Rate Card OpenAPI](openapi/manager-rate-card.openapi.yaml), and
[Request Record OpenAPI](openapi/manager-request-record.openapi.yaml) for
field contracts.

The domain crate owns matching and version invariants; database repositories
own relational storage and the single-snapshot legacy scan; the admin service
owns publication; the runtime Catalog owns the mutation fence and trusted
generation; the proxy owns pre-send revalidation; the Evidence Writer owns
atomic V20/CostFact V6, schedule-reference and CreditSettlement V3 persistence.
No complete schedule JSON is copied into each card or request. The database
increment adds eight relational tables to both SQLite and PostgreSQL while
preserving the prior twelve-step data prefix.

Configuration is startup-only, but schedule and Rate Card publication are
Manager operations that take effect at their published times. The shared
schedule migration is retained history; current accounting/evidence writes
use V20/V6/Settlement V3 without retiring the Pricing V2 execution path or
changing the read-only legacy schedule check. After the new schema or facts
have been written, an old binary is not a supported rollback target. Before
new traffic, restore the complete pre-upgrade set to roll back; after new
traffic, stop admission and use a separately validated repair that preserves
all new request and ledger facts. Do not point an old binary at the upgraded
database. There is no automatic downgrade or historical-table cleanup.

## Test a price without publishing

Use the shared price simulation dialog in a saved model's scenario panel or
the new/edit V3 Rate Card editor. A saved-model simulation selects the effective
card, schedule and adjustments at one absolute `pricing_at`, and rejects stale
model/profile revisions or changed read context. The V3 draft entry uses the
unsaved price structure while resolving a referenced saved schedule at that
same instant. The time input is converted from browser local time to an
absolute timestamp; the schedule's IANA timezone controls matching, including
DST and `[start, end)` boundaries. A cancelled future version is not selected.

Enter usage or choose an editable preset and inspect original-currency lines,
selected default/alternate profile, adjustment and coverage. The calculation
uses production integer pricing and rounding; no generation, publication,
wallet conversion, settlement or request fact is created. Draft structural
validation is separate from publication-time validation. Editing inputs or
bindings invalidates a prior result. Retained V2 saved cards keep their original
pricing semantics. See [Model management](model-management.md) and the
[Rate Card simulation API](openapi/manager-rate-card.openapi.yaml).

Current management writes retain an immutable operation record in the same
transaction as each Rate Card, Pricing Adjustment and Pricing Schedule change.
The record contains the verified operator, resource and version IDs, approved
currency/time/factor values and the known outcome. Names, descriptions, schedule
rules, cancellation reasons and manual FX reasons are excluded. A failed audit
append rolls back the business write. Historical price, FX and CostFact facts
retain their existing meaning.

If a schedule was saved but runtime publication failed, its saved identity is
returned and the console reads that schedule before another edit. It does not
repeat creation. FX source configuration is committed before the existing
immediate refresh. A failed follow-up cannot erase the saved settings; the
console reads the current status and shows a saved-settings message. Network
execution stages are handled separately from these database configuration facts.
