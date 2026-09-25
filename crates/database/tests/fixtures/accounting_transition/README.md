# Accounting transition fixture

The fixture reads the single production SQL source in each backend's
`2026-09-24-120000_home_usage_accounting` migration directory. Task 7 registers
that fourteenth increment together with the new configuration and V19 writer.

The fixture installs the frozen thirteen-step prefix before seeding retained
V17/V18 finance. Candidate application uses a separate connection and one
transaction for DDL, appended profile versions and the migration marker. SQLite
disables foreign keys before that transaction and checks the full graph before
commit; PostgreSQL forces deferred constraints before commit.

`accounting_migration` verifies empty and retained upgrades, repeat application,
failure after all migration statements, revision overflow, unchanged financial
goldens and ledger IDs, retained legacy versions, four-state repository updates,
CAS/rollback, and the new relational invariants. Synthetic V19 relational rows
exercise database constraints only; they do not stand in for task 7's real V19
writer tests. The actual registered startup/restart path is also tested in task 7.

The ignored PostgreSQL case requires PostgreSQL 17 on loopback, user `postgres`,
and the dedicated database `cyder_accounting_migration_test`. Its fixture resets
only that explicitly guarded database. The legacy baseline uses a different
dedicated database so both targets can run independently.
