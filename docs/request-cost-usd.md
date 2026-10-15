# Request valuation, cost attribution, wallet debit, and USD facts

The only current terminal path freezes `AccountingMode`, `RatingContext V6`,
`CostFact V7`, `CreditSettlement V3`, and `EvidenceEnvelopeV21`. Pricing V4 and
schema-1 shared-calendar JSON are the current configuration contracts. Step 28
clears the approved old request/financial history; historical Source tests remain
pinned to their old boundary, rather than providing a production V2/V3 price
execution path. New V21 facts keep their original digests, prices and debits.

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

At step 28, every retained model scene becomes `VALUATION_ONLY` with no card;
new models default to `COST_ONLY` with no card. Rebinding and enabling wallet
policy are deliberate Manager operations. A missing effective V4 price remains
unknown, even with a zero adjustment factor; it does not become a free known
zero. A wallet-enabled request requires the owning User wallet and frozen
conversion facts at admission; a cost-only request does not debit that wallet.

For example, if two components are valued at 5 USD and 2 USD, and only the
first has wallet debit enabled, valuation is 7 USD and wallet debit is 5 USD
when that exact debit is present in the ledger. If only the second is cost
included, cost is 2 USD. These three totals cannot be substituted for each
other. Partial or unavailable components remain visible in coverage counts.

The administrator's saved-model and unsaved V4 Rate Card simulations use the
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

RatingContext V6 freezes the pricing instant, component identities, Rate Card
versions, selected schema-1 shared Schedule version and digest when applicable,
accounting policy, adjustments, and relevant FX evidence. The finalizer emits
one CostFact V7 with original-currency component lines and issues; terminal
writer commits the V21 graph and settlement atomically. A posted debit is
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

## Atomic USD and recovery

New V21 terminal commits create applicable VALUATION and WALLET_DEBIT USD facts
in the same transaction as CostFact7, Settlement3 and posted ledger facts. Missing
FX or source money records typed missing coverage; reads do not create USD,
rerate, backfill or post another debit.

The paired chain has 28 steps and 73 business tables/667 columns. Frozen step 27
removed 29 derived tables while preserving its then-current 85-table source;
step 28 performs the separately approved 27-table request/financial reset,
wallet zeroing, plan disabling and configuration conversion. FX, operation audit
and notification state remain. Source-27 historical facts are not promised to
survive that reset. New Current facts are never reset on restart.

Read the [phase-one upgrade and recovery procedure](database-refactor-phase1-upgrade.md)
for complete DB/configuration/Secret/Artifact backups, conversion gaps and
rollback. A down migration cannot recover cleared history, and an old binary
cannot open a new database. If new traffic must be retained, preserve the new
DB and use a separately validated forward repair. No fact merge is provided.
