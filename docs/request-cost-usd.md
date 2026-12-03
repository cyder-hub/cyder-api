# Request valuation, cost, wallet debit and USD

The immutable terminal transaction saves the request/data/tool/Artifact graph, explanations, optional safe sensitive summary and at most one actual User-wallet debit. Saved facts use the current domain contract and ordinary reference columns; readers do not dispatch by an internal format number.

## Three saved owner amounts

Each primary and each actual tool owner saves P in its pricing currency, W in
the User wallet currency and U in USD. They are independent nonnegative i64
picos; request/period sums use checked wide integers and decimal strings.

| View | Original amount | Saved USD |
| --- | --- | --- |
| Pricing / VALUATION | P | U |
| COST, when cost included | P | U |
| COST, when excluded | 0 | 0 |
| WALLET_DEBIT, when W>0 | W | U |
| WALLET_DEBIT, when W=0 | 0 | 0 |

W=0 never contributes a positive U to wallet totals. A tiny positive W with
U=0 remains a real debit. No amount is derived by parent-minus-tool, multiplying
a saved line sum, current FX or reverse adjustment. Explanatory saved line
amounts can differ from authoritative P/W/U.

Accounting flags encode cost participation (1), wallet required (2) and
positive-W wallet USD inclusion (4). Pricing and usage flags separately retain
unpriced/unknown/adjustment and quantity knowledge. Zero money does not establish
complete pricing or settlement. Missing evidence remains explicit.

One request can have zero, one or many tool rows. Tools contribute their own
P/W/U and usage without a second request count, independent TPS or debit.
The one negative COST_DEBIT must equal the sum of W across primary and tools.
A posted zero needs no fabricated ledger entry and is known independently of
settlement completeness.

## Frozen rating and conversion

The four modes are independent wallet/cost switches: VALUATION_ONLY off/off,
WALLET_ONLY on/off, COST_ONLY off/on and WALLET_AND_COST on/on. New scenes default
to COST_ONLY without a card; wallet modes require a usable bound card. Missing
prices remain Unknown, including with adjustment factor zero.

Pricing fixes units of one million Tokens and one Image/Request Count.
Dispatch freezes model, Rate Card, calendar, adjustment and a committed effective
rational USD/CNY fact. Startup supplies a single global `PRESET` fact of
72691/10907 CNY per USD when the entire FX table is empty. Existing facts,
including future-effective entries, are retained. A later effective `MANUAL`
or `ECB` fact can take over. An absent effective fact or unrecovered uncertain
publication blocks dispatch in every mode, including formal diagnostics.

Each owner adjusts and rounds once, and converts directly into the wallet
currency with the frozen fact. Compatible tool observations merge already
rounded P/W/U; incompatible participation or context stays separate. Request
totals sum those facts without another conversion. Simulation creates no request,
posting or historical rerating. See [pricing calendars](periodic-pricing.md).

## Formal diagnostics

New formal diagnostics use the verified management User and saved upstream
target. The primary model and each actual tool retain their original accounting
mode and freeze cost participation independently. `COST_ONLY` or
`WALLET_AND_COST` with an effective card participates. Cost-disabled owners or
owners known to have no effective card are exempt. A card lookup failure in
a cost-enabled mode can leave cost unknown, as can missing usage or unpriced
usage. Known cost subtotals can coexist with incomplete coverage.

All new diagnostic owners have W=0 and wallet settlement `NOT_REQUIRED`.
There is no diagnostic wallet admission or posting. The management record
keeps the actual upstream credential, usage and applicable P/U amounts.
See [formal diagnostics](model-diagnostics.md).

## Read ownership and coverage

Statistics use only ordinary columns and flags, never saved JSON or its length.
Original currencies stay separate and paired with saved U; no current FX
completes historical coverage. Record details alone expand saved usage/price/
image/reference JSON. They display stored amounts even when line sums differ,
and leave an unstored adjusted-before subtotal unavailable.

Management reads permitted pricing, cost and wallet views, including original
debits on historical diagnostic records. Personal request records and statistics
require the current User and `STANDARD`. Historical diagnostic debits remain
in that User's actual ledger without a link to the diagnostic request. These
debits can account for a difference between ledger and request totals.
Ownership, missing required ledger links or other integrity failures fail
closed; reads never repair a ledger, backfill U or charge again.
See [usage accounting](home-usage-accounting.md),
[request API](openapi/manager-request-record.openapi.yaml) and
[personal API](openapi/self-account.openapi.yaml).


## Storage and installation

SQLite/PostgreSQL use the same 43-table, 386-column base. Core request/data/tool/Artifact tables have 30/29/28/14 columns. Price-card and adjustment IDs are ordinary data/tool columns; their saved billing bodies contain only the remaining billing facts. Readers assemble and validate complete owner objects with the saved references. A reference protects its target even when the amount is zero.

New installation uses an empty database and independent empty object/cache/log locations. Subsequent releases apply pending database migrations. Startup preserves posted debits and frozen pricing facts. Backups must preserve the matching program/UI, database, YAML/Secrets and Artifact objects; restoring a snapshot cannot merge subsequent requests or financial postings. See [deployment](deployment.md).
