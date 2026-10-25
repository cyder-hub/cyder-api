# Phase 3 frozen Source29 and preservation fixtures

Source29 is the real 29-step boundary: 55 business tables, 489 columns, maximum
28 columns, plus the Diesel migration registry. The constructors under
`src/test_support/source29` run the historical chain to 27 and the frozen
phase-one and phase-two conversions. They never invoke Current, load DDL from
this specification, or use an existing development/business database.

`source29/data.json` contains 101 synthetic rows. The five V22 requests were
committed by the native V22 terminal Store and its existing pricing calculator:
ordinary, administrator diagnostic, streaming cancellation, hosted image tool,
and admission failure without dispatch. Four actual request debits and an
enabled plan's actual grant/cycle leave a positive wallet. The diagnostic JSON
retains `ADMIN_DIAGNOSTIC`; the future root source must still initialize to
`STANDARD`. Both NULL and nonzero send offsets are present. Detail/billing JSON
contains deliberately noncanonical whitespace, which must survive byte for byte.

The Source29 FX control key is explicitly `false` at revision 1; this existing
setting must be preserved across step30. A corpus-assembly omission was corrected
before any step30 implementation; the original SQL/catalog and all other table
values are unchanged.

The corpus also includes synthetic historical accounts, active/revoked sessions,
TOTP, Group membership/rules, calendars, an adjustment owned by the seeded model,
old diagnostic settings/context/projections, audit root/stage, events, synthetic
encrypted notification settings and all eight old outbox states. These legacy
rows come from the reviewed Source28 corpus, with the adjustment assigned to
the seeded physical model. No Provider, SMTP or Webhook was contacted. This is
a synthetic Source29 graph, not a claim that step29 preserves old requests.

SQLite restore is confined to a `TestDatabase` temporary directory. Within one
transaction it defers FKs, removes immutable triggers, restores reviewed data,
restores exact trigger definitions, and checks every FK. PostgreSQL restore
validates the literal loopback URL, named database, `postgres` user and actual
server major version 17 before resetting its dedicated schema. All temporarily
removed FK constraints are restored VALIDATED, and all triggers are restored
before commit. Both backends must pass their strict frozen catalogs after
restore and preserve every value on a boundary restart.

`source-migrations.json` pins up/down assets for exactly the first 29 registered
steps. `source29/sha256.json` pins the frozen schema, catalogs, data, constructors,
phase-two conversion code and the acceptance oracles. A future Current switch
does not change this source. Do not regenerate a source oracle from a new target.

`preservation-plan.json` assigns exactly one action to every source table. Only
the twelve approved retirements disappear and only the old audit root is
cleared/rebuilt; the request root/data are extended while preserving old facts.
The remaining forty tables are preserved. The plan names the send-offset move,
historical format 22, exact JSON text preservation and new-field initialization.

The two `*-source-oracle.json` files contain independent, frozen per-table row
counts and SHA256 values over every column and row, including empty tables.
Backend quote encodings differ, so each is compared against its own frozen
oracle. `artifact-oracle.json` maps all four saved bodies to stable object keys,
byte lengths and content/object hashes. Their bytes are the shared synthetic
`artifact-object.json`; no real request body or credential is included in reports.
Actual Local/S3-mock preservation and physical PostgreSQL recovery are verified
in the later migration/recovery tasks, not inferred from these metadata checks.

Run the registered `database_refactor_phase3_migration` test target for SQLite.
For PostgreSQL, set the existing test-only `CYDER_TEST_POSTGRES_URL` to the
dedicated loopback database `cyder_database_refactor_phase3_test`, discover
`postgres -- --ignored --list`, require nonzero discovery, then execute
`postgres -- --ignored --test-threads=1`. No product environment option is added.

Million-scale verification is `SKIPPED_NOT_REQUIRED`. External deployment,
real Provider/SMTP/Webhook traffic and real S3 verification are outside scope.
