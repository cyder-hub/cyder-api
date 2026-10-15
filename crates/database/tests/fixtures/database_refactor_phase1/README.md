# Phase 1 migration fixtures

`source-migrations.json` pins the SHA-256 of both backends' original 27 SQL
increments. Adding step 28 must leave those assets unchanged. The historical
26 → 27 acceptance test uses `FactsOnly27`, independently of production Current.

`target-manifest.json` is the reviewed schema specification, prepared before
step 28 is implemented. It lists each of the 73 tables and 667 columns with
nullability, PK positions, Diesel types, FK actions, unique/partial indexes,
and explicit SQLite CHECK/UNIQUE/trigger definitions. These SQL definitions
are a test oracle, not an alternative production schema initializer.
PostgreSQL must enforce the equivalent contracts using its own SQL and
catalog checks. Only the registered production chain may initialize a database.

The 14 retired tables, 2 new tables, and 27 emptied-but-retained tables are
separate sets. The specification preserves baseline definitions except for
the approved field removals, ownership/reference changes, stronger adjustment
and JSON constraints, capability publication seals, and the Evidence V21 /
CostFact V7 contract switch.
The preserved replenishment `version_no` is unrelated to retired configuration
publication counters and remains part of its unchanged domain.

Step 28's SQLite runner checks every noninternal catalog definition against a
frozen descriptor, including unchanged protections. Token comparison ignores
only comments, whitespace, keyword case and ALTER TABLE identifier quotes;
string literals, CHECKs, composite/deferred FKs and index predicates remain
exact. The descriptor is read only and never executes DDL. Source catalog
drift fails before mutation. Integration tests execute the actual migration,
probe constraints from a second connection, and compare the entire source
catalog, table fingerprints and registration at all five rollback points.
The target specification's task 5 review tightened the cost mode CHECK to the
four approved modes, rate-version time/cancellation constraints, and immutable
adjustment content, without changing the 73/667 inventory.

The source fixture uses the existing synthetic accounting/User transitions,
then advances explicitly to 27. It covers V2/V3 prices, a shared calendar,
request and financial facts, nonzero wallets, enabled replenishment plans and
cycles, revoked downstream credentials, Group configuration, active/revoked
sessions, TOTP and recovery codes, FX, append-only audit, and accepted/pending/
dispatching notifications. Notification payloads and audits are created through
the actual repositories; no delivery worker or external endpoint is started.

Evidence exports are optional and restricted to
`task/evidence/database-refactor-phase1/`. Source reports contain identifiers,
column names, counts and SHA-256 only. They never serialize source credentials,
authentication values or payloads. Catalog exports contain DDL only.

The PostgreSQL fixture checks a literal loopback URL and the dedicated database
`cyder_database_refactor_phase1_test` / user `postgres` before connecting. The
existing reset helper then verifies server-side identity and PostgreSQL 17
before resetting that schema. Its ignored entry is explicitly invoked in the
paired migration stage. Million-scale runs are `SKIPPED_NOT_REQUIRED`.

PostgreSQL 28 has its own transactional DDL, explicit FK teardown/restoration,
and trigger functions; it does not disable `session_replication_role` or create
sequences. Tables with changed columns use explicit projections from the same staging
contract. Capability tables preserve their rows and receive deferred owner FKs
and publication seals; other unchanged tables retain their PostgreSQL definitions
and values. Historical PostgreSQL owner columns were appended in place, so three
source table orders are recorded separately; the unchanged credit-account
order stays intact. Target field types/nullability and composite FK actions
were independently compared with the manifest. Frozen PostgreSQL descriptors
also check every constraint/index/trigger binding and function body, with
explicit validation that protections remain enabled. The actual PG17 tests
cover both upgrade paths, five fault points, rejected writes, invalid source
hash/time, rejected lossy down/catalog drift, and restart preservation.

Task 17 seals physical and Logical capabilities by inserting their rows before
creating the immutable version row. The two capability FKs are initially deferred;
a committed dangling capability is still rejected. Any subsequent capability
INSERT/UPDATE/DELETE is rejected, including current and historical versions.
FOLLOW_TARGET is checked when its version is inserted and cannot carry declared
rows; an empty ALLOW_ONLY remains explicit. Both backends keep the same 73-table,
667-column inventory. The reviewed target catalog/manifest reflects these exact
DDL changes; source27 descriptors and all 54 pinned SQL hashes stay unchanged.
