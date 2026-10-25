# Request valuation, cost, wallet debit and USD

Current writes use native Evidence V23 and Pricing V5 JSON. Retained V22 facts
remain readable under their original financial meaning and JSON bytes. New
root/data/tool/Artifact facts, saved usage/pricing explanations, exact summaries,
sensitive-content adjunct and at most one actual User-wallet debit share one
atomic, idempotent terminal transaction. No old CostFact/Settlement table is a
current runtime read model. See [usage accounting](home-usage-accounting.md).

## Three distinct monetary views

| View | Meaning |
| --- | --- |
| VALUATION | Known rated owner contributions in original currencies, regardless of wallet/cost participation. Missing quantities or prices remain Unknown. |
| COST | Contributions whose frozen mode includes cost; an internal policy measure, not a Provider invoice. |
| WALLET_DEBIT | Actual User-wallet participation and posting. Positive consumption must match the unique signed COST_DEBIT transaction; known posted zero is independent of complete settlement. |

Amounts and rational conversions use checked exact integers; wide values travel
as decimal strings. Never add different currencies or reconstruct money from
JavaScript floating point. Tools own shares, not extra primary requests or
separate guessed debit transactions. One primary plus one hosted-tool share
must reconcile to the saved request total and actual wallet posting.

The four modes remain independent switches: VALUATION_ONLY off/off,
WALLET_ONLY on/off, COST_ONLY off/on and WALLET_AND_COST on/on (wallet/cost).
New scenes default to COST_ONLY without a card. Wallet modes require a usable
bound card. Missing prices remain Unknown even with adjustment factor zero.
Current management commands deliberately change modes/cards; historical 28's
VALUATION_ONLY/no-card reset does not apply again to Source 29 in step 30.

Pricing V5 fixes one million Tokens and one Image/Request Count as units. One
pricing instant freezes committed model/Rate Card/calendar/adjustment versions,
accounting participation and one effective USD/CNY fact. Every model dispatch
requires that fact in all four modes. Manual FX initializes it; a refresh
failure does not erase an existing valid fact. Draft price simulation uses the
same integer price calculation but creates no request, wallet posting or FX
conversion. See [calendars/pricing](periodic-pricing.md).

## Saved conversion and coverage

`request_record_data` saves separate pricing/cost/wallet original-currency and
USD summaries; `request_record_tool` saves tool USD shares and coverage. Saved
`billing_json` explains component quantities, price/version selection,
adjustments, conversion and settlement. These are immutable terminal facts,
not independently replayed USD rows. The three USD views keep their distinct
participation, exact rounding and known/partial/unavailable coverage.

A positive unpriced quantity remains incomplete. Known zero usage needs no
price; missing evidence never becomes a fake zero. Partially known pricing may
post its real known wallet amount while retaining unknown exposure. A posted
zero can be known even when pricing or settlement is incomplete. Read integrity
failures cannot trigger rerating, backfill, ledger repair or another debit.

Management reads preserve all permitted views; the personal projection exposes
only its current User's actual wallet and permitted historical pricing
explanation, without internal cost or another User's credentials. Current
prices, names, FX and Group changes cannot reinterpret saved ownership or
financial identity. See [request API](openapi/manager-request-record.openapi.yaml)
and [personal API](openapi/self-account.openapi.yaml).

## Upgrade and recovery

Current 30 has43 business tables/389 columns/max30. Step 30 preserves Source 29
request/financial facts, exact JSON bytes, wallet balances/transactions/receipts,
enabled plans, sessions and bodies, apart from the explicitly approved
old diagnostic/audit/notification state. Only prefixes crossing historical 28/29
perform their separately frozen resets. Current restart never repeats them.

Read the [phase-three matched recovery procedure](database-refactor-phase3-upgrade.md).
The old binary rejects30. Recovering a matching old program/UI/YAML/Secret/DB/
object set discards all post-snapshot requests, debits, adjustments and other
facts. PostgreSQL exact catalog recovery requires verified physical backup/WAL;
a logical dump is not equivalent. No fact merge or lossless downgrade is offered.
