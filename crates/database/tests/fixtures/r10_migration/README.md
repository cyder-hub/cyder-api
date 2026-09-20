# Frozen R10 migration inputs

The production migration directories contain the registered R10.1 base and
R10.3 increment. This directory adds synthetic retained authentication state
used to exercise those migration prefixes before the R10.2 increment runs.

`*_auth_data.sql` contains only synthetic authentication state plus one
unrelated Provider sentinel. It covers verifier-only and recoverable active
keys, disabled/expired/deleted roots, a revoked credential, Manager password,
TOTP anti-replay state, remaining and consumed recovery-code expectations, and
active/revoked/expired sessions. It contains no production Secret, request,
usage, price, cost, credit history, or Artifact fact.

The known Manager password and API-key plaintexts live in `auth_cases.json`
solely so the self-test can prove the stored verifiers and hashes. The encrypted
API key and TOTP use the synthetic 32-byte key recorded there and are bound to
their real source identity domains. They are safe fixture material and must not
be reused outside tests.
