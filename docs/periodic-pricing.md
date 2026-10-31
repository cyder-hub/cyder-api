# Shared calendars and Pricing V5

Admin and fixed managers maintain prices and shared calendars. A Pricing Schedule owns time matching; a Rate Card version binds its `schedule_id` separately from its price JSON. Multiple cards can bind one schedule. Publishing a new calendar changes matching at its effective instant without republishing those cards.

## Configure and publish

1. Open **Pricing → Pricing Schedules** (`/app/admin/pricing-schedule`). Choose a trimmed name, IANA timezone, base rules, date overrides and effective time. Names are case-sensitive and unique including archived roots. Calendar versions store the validated JSON payload as schema 1.
2. Use fixed day kinds and intervals such as `MONDAY_TO_FRIDAY`, `09:00–12:00` and `14:00–18:00`. Intervals are `[start,end)`; `24:00` is permitted only as an end. A single crossing-midnight or empty interval is invalid. Include dates select one saved rule's intervals; exclude dates win over inclusion. Dates carry their explicit year; there is no holiday import or automatic year rollover.
3. Preview an absolute instant near each boundary. The schedule timezone determines local matching, including DST. Preview does not publish or send a request.
4. In a V5 Rate Card, choose either standard pricing with `schedule_id=null`, or scheduled pricing with a positive saved schedule ID and `default_profile`/`alternate_profile`. A match selects alternate; a non-match selects default. Both profiles must have the required compatible item shape.
5. Save with a future `effective_from`. Publishing uses root revision CAS. Effective selection is the latest uncancelled version at the requested instant, rather than a root current-version pointer or publication sequence. At most one uncancelled future version is allowed. Cancel only a future version, subject to existing referencing-card validity checks.

Names and archive state remain on roots. Versions have stable IDs, `effective_from`, payload/hash and cancellation metadata; there is no `version_no`. A root rename/archive does not rewrite past request evidence. See the [Schedule API](openapi/manager-pricing-schedule.openapi.yaml) and [Rate Card API](openapi/manager-rate-card.openapi.yaml).

## Closed V5 tiers

`pricing_schema_version=5` is the only current price write/read format. Exactly one of `standard` and `scheduled` is non-null. Each profile has `tier_mode`, `base` and `tiers`:

- `NONE`: base only, no tiers.
- `INPUT_TOTAL_TOKENS`: base begins at zero; positive, strictly increasing tier thresholds use total input tokens, including all cache partitions. Output, cache/modality subdimensions and arbitrary tier selectors are not accepted as the tier basis.

The selected tier prices all applicable lines; this is not progressive marginal pricing. Existing selector, integer price, rounding and image-spec rules still apply. A draft simulator uses the same V5 calculation without publishing, dispatching, converting currency or posting a debit. Changing inputs or bindings invalidates its previous result.

The canonical price digest covers the independent `schedule_id` together with the price payload. Calendar schema-1 JSON has its own digest. Native V24 request/financial facts freeze these identities. Token prices use fixed million-Token units and Image/Request Count uses one; no editable pricing basis is accepted. A missing card or usage remains Unknown, including when an adjustment factor is zero.

## Dispatch and history

One `pricing_at` selects both effective versions. Pre-send validation checks changes before dispatch; an already-dispatched stream retains its captured versions. A calendar publication can change a later request's input fingerprint while the bound Rate Card version digest remains stable.

Request Record components show the saved Rate Card ID/version, actual `effective_from`, schema, selected profile and actual schedule ID/version/digest/match. Settlement and ledger use the same frozen graph. Current names may be displayed beside those stable IDs; current prices do not rerate historical requests. See [valuation and wallet facts](request-cost-usd.md).

## Model adjustments

Adjustments belong to a model and use integer `factor_ppm` from 0 to 10,000,000. Creation requires `server_now <= starts_at < ends_at` and no overlapping effective interval. The effective interval ends at the earlier of `ends_at` and `stopped_at`, with a half-open end.

Only an active, unstopped adjustment can be stopped. Send `{}` to `POST /api/admin/pricing-adjustment/{id}/stop`; the server samples its clock after acquiring the pricing lock. Clients cannot supply a stop time. Only future, unstopped, unreferenced adjustments can be deleted. Active, expired, stopped or referenced rows remain historical configuration. See the [Adjustment API](openapi/manager-pricing-adjustment.openapi.yaml).

## Upgrade boundary

Historical step 28 converts supported V3 versions to V4, discards V2 and unsupported special-tier versions, and resets the approved old request/financial history. Step 29 establishes current V5 fixed units. There is no current V2 execution path, legacy schedule-check route or editor. A retained root may have a time gap or no effective price; only model scenes crossing historical 28 are reset to `VALUATION_ONLY` with no card and require deliberate rebinding. Newly created models default to `COST_ONLY` with no card.

The earlier inline-periodic transition is historical. Calendar matching, price publication and request facts now use the JSON contracts above. Read the [current upgrade/recovery procedure](database-refactor-phase3-upgrade.md) before a cutover. Step 30 preserves Source 29 wallet/plan/request facts; only upgrades crossing historical 28/29 apply those phases' separately approved resets.

Domain owns calendar/price invariants; database owns JSON persistence and atomic business writes; Catalog owns mutation fences/publication; proxy owns pre-send validation; the one native V24 Writer owns atomic request/financial persistence. Publication cancellation or response loss cannot undo a committed version. A committed-but-unsynchronized receipt must be inspected by ID before another edit; creation is not automatically replayed. Selected mutations attempt one independent best-effort result with actual typed changes and exact version references; no Secret, full rules or arbitrary errors. Step 30 clears old staged audit records rather than converting them.
