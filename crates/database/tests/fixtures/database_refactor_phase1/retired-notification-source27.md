# Frozen Source27 notification rows

Captured before phase-three M13 retirement using the original repository from
`38d10174626421d3c30916ed96d9f7f8ea04951e`. The existing
`sqlite_nonempty_source_covers_preservation_and_reset_domains` test ran the
unchanged `seed_notifications` implementation and exported all columns from its
nine notification/audit tables. All values are synthetic. Capture passed; its
log and original repository hashes are in
`task/evidence/database-refactor-phase3/05-freeze-source27-notifications.log`
and `05-before-code-sha256.json`.

The JSON is pinned by `phase1_historical_read_snapshots_remain_frozen_and_test_only`.
The SQL fixture restores these bytes for historical migration tests, without a
runtime repository or active notification contract. Original migrations,
Source27 read snapshots and Source28/29 frozen assets remain unchanged.
