# Committed User migration source

This fixture is synthetic and starts from commit
`6e41abea0112437de2a111cef2bef4a39247eabf`. It installs the complete
16-step source chain ending at `20260924140000`, then seeds real V18 requests,
legacy V17 history on a deleted Key, pricing versions and bindings, downstream
and upstream credentials, ACL, Manager authentication, an Artifact reference,
two currencies, a zero-amount replenishment cycle, USD valuation and wallet
projections, statistics rollups, and the existing accounting graph.
`snapshot.json` is the fixed machine comparison for candidate migration tests;
it must not be regenerated to hide an unintended source change. Generated
ledger IDs and wallet USD hashes are compared within each database before and
after startup because their values differ across fresh fixture installations.

`CYDER_WRITE_USER_BASELINE=1` is an explicit fixture maintenance command. A
regular test run only compares against the checked-in snapshot. The production
migration preflight is implemented separately. The fixture's name oracle shows
that the old schema admits uppercase, whitespace, overlong and duplicate
deleted Key root names, and a Key without an account. All roots must be
checked before writing User rows.

Existing `accounting_terminal` tests cover the actual Evidence V19 / Cost V6 /
Settlement V3 writer and idempotent retry; this fixture preserves its source
schema and financial graph. Earlier migration prefixes are outside this data
upgrade path.
