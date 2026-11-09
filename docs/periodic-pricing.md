# Shared calendars and pricing

Admin and fixed managers maintain prices and shared calendars. A Pricing Schedule owns time matching; a Rate Card version binds `schedule_id` independently of price JSON. Multiple cards can use one calendar, whose new effective version changes later matching without republishing those cards.

## Configure and publish

1. Open **Pricing → Pricing Schedules** at `/app/admin/pricing-schedule`. Set a trimmed unique name, IANA timezone, rules, date overrides and effective time. Names are case-sensitive and unique including archived calendars.
2. Day kinds are `EVERY_DAY`, `MONDAY_TO_FRIDAY`, `SATURDAY_AND_SUNDAY`. Intervals use `[start,end)`; `24:00` is an end only, and a single interval cannot cross midnight or be empty. Exclude dates win; include dates use one selected rule's intervals and ignore its day kind. Dates include their explicit year. There is no holiday import or automatic year rollover.
3. Preview absolute instants around boundaries. The calendar timezone controls matching, including DST. Preview neither publishes nor dispatches a request.
4. Choose standard pricing with `schedule_id=null`, or scheduled pricing with a positive calendar root ID and `default_profile`/`alternate_profile`. A match chooses alternate; otherwise default. Both profiles keep compatible tier/selector/specification shapes and change only allowed prices.
5. Publish with the real root revision and effective time. Selection is the latest uncancelled effective version, with no root current-version pointer or publication sequence. At most one uncancelled future version exists. Only an unreferenced permitted future version can be cancelled; saved primary/tool references, including zero amounts, protect their versions.

Calendar roots retain name/archive state and real CAS revisions. Rate Card roots retain their current identity/name; there is no Rate Card archive feature. Versions have immutable business IDs, effective time, payload and cancellation facts, without payload digests or internal schema numbers. Rename/archive does not rewrite request evidence. See [calendar](openapi/manager-pricing-schedule.openapi.yaml) and [Rate Card](openapi/manager-rate-card.openapi.yaml) APIs.

## Price profiles and units

Exactly one of `standard` and `scheduled` is non-null. A profile has `tier_mode`, `base`, `tiers`:

- `NONE` uses only base, with no tiers.
- `INPUT_TOTAL_TOKENS` uses total input including cache partitions to select the greatest applicable positive threshold. Base begins at zero; thresholds strictly increase. Output or arbitrary modality/cache subdimensions cannot define the tier basis. The chosen tier prices all applicable lines, without progressive marginal charging.

Price lines use the closed Usage selector or primary Request Count contract. Token units are one million; Image/Request units are one. Image spec tables apply only to supported final output image selectors and exact configured dimensions. A fallback is for a known unmatched specification, never an unknown specification. Missing card, quantity or price remains Unknown, including adjustment factor zero. Known zero usage keeps its own coverage semantics.

One currency unit is `10^12` picos. Stored canonical JSON uses exact integers; HTTP money/threshold values are canonical decimal strings, with no floating arithmetic or silent precision loss. The draft simulator uses the production price algorithm for original-currency results only; it does not publish, dispatch, convert FX or post a debit. Changed inputs/bindings invalidate prior results.

## Frozen dispatch and saved facts

One `pricing_at` selects both effective price/calendar versions. Pre-send validation rechecks relevant changes; an already-dispatched stream retains its frozen selection. Calendar publication affects later requests without changing an immutable Rate Card version.

Request components retain exact Rate Card/calendar version references, actual effective time/profile/match, adjustment and independent saved money. Details assemble complete billing objects from the ordinary reference columns and saved billing body. Settlement and ledger use the same frozen graph. Current labels never rerate history. See [saved valuation/wallet/USD](request-cost-usd.md).

## Model adjustments

An adjustment belongs to one model. Integer `factor_permille` ranges from 0 to 1000000; 1000 means one. Multiplier input has at most three decimal places and excess precision fails validation. Creation requires `server_now <= starts_at < ends_at` and no overlapping effective interval. The effective half-open interval ends at the earlier of `ends_at` and `stopped_at`.

Only an active unstopped adjustment can be stopped. Send `{}` to `POST /api/admin/pricing-adjustment/{id}/stop`; the server samples time after acquiring the pricing lock. Clients cannot provide a stop time. Only future, unstopped, unreferenced adjustments can be deleted; active/expired/stopped/referenced rows remain retained configuration. Primary and every actual tool reference protect deletion, including zero-valued owners. See [adjustment API](openapi/manager-pricing-adjustment.openapi.yaml).

Domain owns invariants/calculation, database owns canonical JSON and atomic writes, Catalog owns mutation/publication, proxy owns pre-send checks, and the sole terminal Writer owns atomic request/financial persistence. A committed version remains committed after response loss. Inspect an uncertain receipt by ID before another edit; creation is not automatically replayed. Selected mutations attempt one independent best-effort audit result, without blocking the real business result.
