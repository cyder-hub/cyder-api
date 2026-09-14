# R9.9 terminal schema contract fixtures

The terminal DDL starts from the clean baseline under
`crates/database/migrations/{sqlite,postgres}_clean/2026-09-07-090000_r99_terminal_baseline`
and is completed by the ordered, explicitly known post-baseline increments in
the same backend directory.

- `valid_graph.sql` is the shared minimum ownership graph. The independent
  checker replaces only the documented Boolean and byte-literal tokens.
- `scripts/schema_contract_check.py` derives the expected table and field set
  from section 4.1 of `task/schema-task.md`, executes the matching clean
  baseline-plus-increment DDL, and runs the same valid and invalid cases against both database
  engines.

PostgreSQL execution is restricted to PostgreSQL 17, UTF-8, the loopback-only
`cyder_schema_test` database, and a temporary per-process schema that the
checker removes on completion.
