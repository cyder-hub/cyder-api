# Candidate User migration

This is the unregistered candidate for version `20260926120000`. Task 10 moves
the verified SQL and preflight into the formal startup chain. Until then,
`TestDatabase` still starts at the 16-step source schema.

The runner rejects every source except the exact committed 16-step tail (or
the already applied candidate marker). It checks all Key roots, including
deleted ones, for strict username syntax, global duplicates, account presence
and broken foreign keys. It allocates independent User IDs with the existing
`IdGenerator`, then holds one database transaction for a temporary Key→User
mapping, DDL, data copy, integrity audit and marker. SQLite disables foreign
keys only on this dedicated migration connection, uses legacy table rename
semantics while rebuilding owner tables, and runs `foreign_key_check` before
commit. PostgreSQL checks deferred constraints before commit. Injected failures
roll back the entire graph and marker.

The original Key, account, request, Cost, USD, Settlement, Artifact, pricing,
ledger and statistics rows remain byte comparable. The old account Key owner
column and quota rollup are deliberately removed; user ownership is stored on
Key, account and request projection. New V20 requests become representable,
while V17–V19 evidence and V3 settlement bytes keep their original meaning.
