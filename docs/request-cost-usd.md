# Request valuation, cost, wallet debit and USD

Native Evidence V24 and Pricing V5 are the current contract. Normal terminal
writes and reads accept V24 only; V22/V23 decoding belongs to frozen source
verification and the transactional step-31 conversion. Root/data/tool/Artifact
facts, saved explanations, the sensitive-content adjunct and at most one actual
User-wallet debit share one immutable, idempotent terminal transaction.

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

Pricing V5 fixes units of one million Tokens and one Image/Request Count.
Dispatch freezes model, Rate Card, calendar, adjustment and a committed effective
rational USD/CNY fact. Absence of that fact blocks dispatch in every mode.
Manual FX initializes it; refresh failure does not erase an existing valid fact.

Each owner adjusts and rounds once, and converts directly into the wallet
currency with the frozen fact. Compatible tool observations merge already
rounded P/W/U; incompatible participation or context stays separate. Request
totals sum those facts without another conversion. Simulation creates no request,
posting or historical rerating. See [pricing calendars](periodic-pricing.md).

## Read ownership and coverage

Statistics use only ordinary columns and flags, never saved JSON or its length.
Original currencies stay separate and paired with saved U; no current FX
completes historical coverage. Record details alone expand saved usage/price/
image/reference JSON. They display stored amounts even when line sums differ,
and leave an unstored adjusted-before subtotal unavailable.

Management reads permitted pricing/cost/wallet views. Personal reads expose only
the current User's actual wallet and allowed historical pricing explanation,
without internal cost, upstream credentials or another User's records.
Ownership, missing required ledger links or other integrity failures fail
closed; reads never repair a ledger, backfill U or charge again.
See [usage accounting](home-usage-accounting.md),
[request API](openapi/manager-request-record.openapi.yaml) and
[personal API](openapi/self-account.openapi.yaml).

## Upgrade and recovery

Current 31 has 43 business tables/401 columns/max30; core columns are 30/28/26/14.
Step 31 requires an empty Source30 tool table, preserves saved P/W/U meanings
and checks each request's saved USD participation before committing. It does
not delete tools, rerate historical requests, alter wallets or add a posting.
Converted explanation JSON is native V24; byte identity across that conversion
is not promised. Artifact bodies and retained ledger facts remain unchanged.

Steps 27–30 retain their frozen historical boundaries. Only prefixes crossing
28/29 apply their approved resets. Current restart never repeats them.
The old binary rejects the upgraded schema. Recover the complete matching old
program/UI/YAML/Secrets/DB/object set; PostgreSQL exact catalog recovery requires
verified physical backup/WAL, not an equivalent logical dump. Restore discards
post-snapshot requests, debits, adjustments and other facts. No lossless downgrade
or automatic fact merge exists. See the [matched recovery guide](database-refactor-phase3-upgrade.md).
