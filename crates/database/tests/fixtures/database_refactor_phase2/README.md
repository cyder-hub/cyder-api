# Phase 2 migration acceptance fixtures

`source-migrations.json` pins both up and down SQL for the first 28 increments.
`src/test_support/source28` pins the real 73-table / 667-column schema and both
backend catalogs, independently of future Current. Its SQLite constructors run
the registered chain to 27 and the frozen phase-one runner to 28; they never
call current startup or initialize a database from the catalog specification.

`source28/data.json` contains 135 synthetic rows. Its V21 request was calculated
and committed through the existing domain/terminal Writer: a priced primary
with an unpriced hosted-image tool, producing a partially rated request and one
wallet debit. The snapshot includes positive, negative and zero wallets, a
CLOSED wallet, enabled/disabled plans, last-saved future versions, a real grant
cycle/ledger pair, retained calendar/card/adjustment/accounting configuration,
active/revoked sessions, TOTP, audit and all eight notification outbox states.
No sender, Provider or real account was used. The scheduled card's free Token
items use the standard million-token basis, leaving their zero prices intact.

Data restore is restricted to a `TestDatabase`-owned temporary SQLite directory.
It changes no schema/registration. In one transaction it defers FK checks,
temporarily removes immutable fixture triggers, restores the exact reviewed
rows and trigger definitions, checks all FKs, then commits. Catalog validation
afterward proves protections were restored. This is test support, never a
product import/restore feature. PostgreSQL's catalog is frozen here; actual
PG17 construction and migration evidence belong to tasks 10/11/32.

`target-manifest.json` is an independent declarative acceptance oracle, not a
production schema initializer. It defines 55 tables / 489 columns / max 28,
every column's type/nullability/key/source, exact unchanged SQLite objects/FKs,
and the changed keys/indexes/trigger/check contracts. Backend-specific DDL and
catalog equivalence are verified in the migration tasks. Semantic `checks`
describe constraints that need a mixture of SQL, domain validation and Writer
locking; they do not claim SQLite CHECKs can resolve JSON historical references.
The 26 cleared, 20 removed and 2 added table sets remain independent. An action
for every source table and explicit preservation/reset rules prevent silently
broadening deletion or rerunning phase-one configuration resets.

Evidence exports contain counts, column names and digests only. Frozen dataset
credentials and payloads are synthetic, but are still excluded from reports.
Million-scale validation is `SKIPPED_NOT_REQUIRED`.
