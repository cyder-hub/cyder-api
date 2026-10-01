# Request valuation, cost attribution, wallet debit, and USD facts

The current write path freezes `AccountingMode`, `RatingContext V5`,
`CostFact V6`, `CreditSettlement V3`, and `EvidenceEnvelopeV20` for each new
request. Retained V17–V19 evidence and CostFact V4/V5 remain readable with
their original canonical digests, amounts, settlement and ledger rows; they
are not rerated. Pricing V3 is the new Rate Card write format, while retained
Pricing V2 remains executable, including inline periodic pricing.

## Three different monetary measures

| Measure | Source and meaning |
| --- | --- |
| `VALUATION` | Known rated execution-component amounts in their original currencies, regardless of wallet or cost policy. A missing price is unknown, never zero. |
| `COST` | The subset of valuation attributed to cost (`INCLUDED`). This is an internal policy measure, **not** an observed provider invoice or actual external cost. |
| `WALLET_DEBIT` | The `COST_DEBIT` credit ledger transaction actually posted to the owning User wallet currency. The request detail shows its account currency, exact picos, and component allocation only when the allocation reconciles to the ledger. |

Amounts are exact signed integer picos. Manager statistics and current Request
Record detail expose large values as decimal strings; legacy numeric fields
remain for compatibility and must not be used to reconstruct precision lost
in JavaScript. Never add different source currencies together. A USD amount
is a separate conversion with coverage, not a replacement for source facts.

`AccountingMode` is one domain enum displayed as two independent UI switches:

| Mode | Wallet debit | Cost attribution |
| --- | --- | --- |
| `VALUATION_ONLY` | No | `EXCLUDED` |
| `WALLET_ONLY` | Yes | `EXCLUDED` |
| `COST_ONLY` (new-model default) | No | `INCLUDED` |
| `WALLET_AND_COST` | Yes | `INCLUDED` |

An upgraded model receives a new configuration version: former `FREE` becomes
`COST_ONLY`, former `METERED` becomes `WALLET_AND_COST`. Historical requests
keep their original `FREE`/`METERED` facts. Their cost attribution is
`UNCLASSIFIED`, because current policy cannot be inferred retroactively.
Retained `FREE` stored zero is not a known valuation. A new
`VALUATION_ONLY` request still rates known usage, while a missing price stays
unknown. A wallet-enabled request requires the User wallet and frozen
conversion facts at admission; a cost-only request does not debit that wallet.

For example, if two components are valued at 5 USD and 2 USD, and only the
first has wallet debit enabled, valuation is 7 USD and wallet debit is 5 USD
when that exact debit is present in the ledger. If only the second is cost
included, cost is 2 USD. These three totals cannot be substituted for each
other. Partial or unavailable components remain visible in coverage counts.

The administrator's saved-model and unsaved V3 Rate Card simulations use the
same integer pricing calculation as production. They return original-currency
valuation and coverage, without FX, wallet/cost policy simulation, generation,
or persisted financial facts. Changing the accounting mode does not change
this price calculation. Enabling wallet debit in either single-model or batch
management requires an already-bound Rate Card; batch commands cannot change
that binding. See [Model management](model-management.md).

Ordinary User detail has a narrower contract: `wallet_pricing_components`
contains only the historical components participating in that User's wallet
policy, with frozen original-currency lines, adjustments and available recorded
FX/settlement evidence. It excludes internal valuation and cost-only lines.
Component conversions explain pricing rather than separate debit transactions;
only actual ledger-backed consumption represents wallet debit. Current model,
price or accounting edits cannot change that explanation. See
[self account OpenAPI](openapi/self-account.openapi.yaml).

## Immutable evidence and USD kinds

RatingContext V5 freezes the pricing instant, component identities, Rate Card
versions, selected Pricing V3 Schedule version and digest when applicable,
accounting policy, adjustments, and relevant FX evidence. The finalizer emits
one CostFact V6 with original-currency component lines and issues; terminal
writer commits the V20 graph and settlement atomically. A posted debit is
idempotent by request settlement key and ledger uniqueness. Missing known
usage, price, image specification or FX may produce partial or unknown
coverage; it is not silently converted to zero.

Immutable USD V3 facts are keyed by `amount_kind`:

- `VALUATION` converts known original-currency component valuations at the
  frozen pricing instant. Retained USD V2 facts remain the historical
  valuation source where available.
- `WALLET_DEBIT` converts the actual account-currency ledger debit. An
  explicitly `SETTLED` zero may produce a known zero USD fact without a debit
  row; otherwise a missing debit is not invented.

Each kind has independent source coverage (`COMPLETE`, `PARTIAL`, or
`UNAVAILABLE`), component conversion evidence, fingerprint, and canonical
digest. USD identity conversion needs no FX fact. Missing FX leaves a missing
component without changing original CostFact, settlement, account balance, or
admission outcome. `COST` is selected from the valuation components by frozen
cost attribution; it is not a third USD fact kind. Historical `FREE` values
do not turn into known USD valuation merely because a retained zero exists.

Request Record detail exposes `valuation_usd`, `wallet_usd`,
`cost_components[].valuation_amount_picos`, `valuation_applicable`,
`wallet_debit_enabled`, `cost_attribution`, and a `wallet_debit` object read
from the real ledger. See [Request Record OpenAPI](openapi/manager-request-record.openapi.yaml).

## Derived analysis, backfill, and recovery

Cost Analysis may rebuild derived columns and append missing immutable USD
facts through bounded reconciliation or the existing
`GET|POST /api/admin/cost-analysis/usd-backfill` contract. Backfill uses
a frozen upper boundary and durable keyset cursor; retrying cannot rewrite
CostFact, FX evidence, settlement, ledger, RequestRecord, Usage, or Evidence.
An existing matching fingerprint is idempotent; a conflict is an integrity
error. See [Cost Analysis OpenAPI](openapi/manager-cost-analysis.openapi.yaml).

The earlier R10.2 cutover rebuilt its owned cost/evidence/analysis graph and
is a historical migration boundary; see [R10.2 operator cutover](r10.2-operator-cutover.md).
The later shared Pricing Schedule migration retained its prior facts. The
current dual-database registration has 20 ordered steps: step 14 adds the new
accounting/evidence graph, step 15 adds USD amount kinds, and step 16 adds
rebuildable statistics; step 17 adds User ownership, step 18 browser login,
step 19 the User console, Groups and Key-count policy, and step 20 User sensitive
content policy and immutable request summaries. These steps do not delete
or reinterpret retained V17–V19 financial facts.

Before upgrading, preserve a complete, tested backup of the database and
configuration. After step 17 and V20 facts are written, a source-only binary
rejects the database migration marker at startup. Before new traffic, rollback
may restore the entire pre-upgrade set. After new traffic, stop admission and
use a separately validated repair that preserves all new request and ledger
facts; do not overwrite them with the old backup. There is no automatic database
downgrade or cleanup of historical facts. Restoring only statistics rollups
must never be used to alter the credit ledger.

See [Home and usage accounting](home-usage-accounting.md) for statistics
coverage, projection recovery, time boundaries, and measured finite-load
behavior.
