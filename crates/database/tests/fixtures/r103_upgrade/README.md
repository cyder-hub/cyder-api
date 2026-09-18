# Independent R10.1 upgrade input

Frozen from clean commit `b6085bda` on 2026-09-18, before R10.3 implementation.
Do not regenerate these files from later migrations, definitions or writers.
`manifest.json` has a separately pinned SHA-256 in `tests/r103_upgrade.rs`.

The two `*_r101.sql` files are complete original DDL, including constraints and
triggers. Three paired data graphs contain success, dispatched failure and
dispatched cancellation. Each has a domain-admitted V15 envelope, V4 events /
Timeline V2, UsageFact, CostFact 3 / RatingContext 2, USD and credit settlement,
and all four Artifact manifests. Artifact capture is explicitly failed with
WRITER_UNAVAILABLE; no invented complete object or external S3 is claimed.

Each graph preserves Provider/model/credential and Logical identities, V1
configuration, a suffix Patch, API-key version/ACL/quota, Rate Card/FX and credit
state, plus Manager password/TOTP/recovery/session persistence. All are synthetic.
The added Manager PHC is a valid Argon2id encoding of
`r103 synthetic manager password` with fixed synthetic salt. Recovery reuses that
valid PHC strictly as a persistence fixture. Opaque encrypted Secret bytes are
preservation sentinels, not decryptable/authenticated upstream credentials.
An additional verifier-only Key hashes `r103-synthetic-downstream-key` and has
explicit governance limits. It does not replace the immutable historical Key.

The old metered request costs 21 USD picos, with USD=21 and credit debit=-21;
retained available credit is 979. Cancellation also retains one unknown exposure.
All canonical envelopes, timeline/rating digests and row counts are independently
stored in the manifest. `channel_configs_v1.json` covers all eight old channels
without policy fields. The loader test restores actual old SQL, exercises real
startup/restart and repository readers, and compares every old table/column value.

The one-time capture was removed from the current writer tests. Future upgrades
must pass against these literal files, including old facts that current writers
are no longer allowed to produce. No production data, config or upstream Secret
was read.
