# Capacity and fault acceptance

> 历史投影实现的验收记录：以下数值与结论保留为历史证据。当前事实直查版本不执行百万测试或旧容量矩阵（SKIPPED_NOT_REQUIRED）；原压测驱动及测试入口已退役，文中命令只对应当时版本，不能用于当前分支。当前有限正确性、双库迁移和Docker证据见 task/evidence/database-facts-only。

R10.2 keeps capacity and fault checks as explicit local release evidence. These
checks verify bounded behavior, recovery, resource return, and shutdown for the
tested finite workload. They are not a maximum-throughput benchmark or a
long-running soak.

## Core finite-resource checks

Run the current image resource suite:

```text
cargo test --locked -p cyder-api --lib \
  proxy::direct_execution_regression::images::r102_resources
```

It covers four concurrent image streams holding the process slots, a fifth
request rejected with 503 before dispatch, slow-consumer slot retention,
release and later recovery, independent SSE event and cumulative limits,
base64 expansion, and Artifact-writer degradation without changing the
business response.

The direct execution suite also covers cancellation, timeout, graceful
shutdown, forced shutdown, buffer return, and single-dispatch evidence:

```text
cargo test --locked -p cyder-api --lib direct_execution_regression
```

## PostgreSQL and schema checks

Use only a guarded, disposable loopback PostgreSQL 17 database selected by
`CYDER_TEST_POSTGRES_URL`:

```text
python3 scripts/schema_contract_check.py --backend postgres
cargo test --locked -p cyder-database --test r102_postgres \
  -- --ignored --exact r102_postgres --nocapture
```

The orchestrator compares Cargo's discovered ignored library tests with its
closed inventory, then runs each case sequentially because they reset the same
database. Current schema acceptance reports the real table count, column count,
maximum table width, constraints, restart behavior, and rollback behavior.

## Object storage

The fixed MinIO checks require the isolated loopback-only container and test
environment used by CI:

```text
cargo test --locked -p cyder-object-store \
  fixed_minio_object_store_conformance -- --ignored --nocapture
cargo test --locked -p cyder-api \
  fixed_minio_artifact_end_to_end -- --ignored --nocapture
```

They verify gzip bytes and hashes, multipart upload, partial capture,
recovery for new requests, lifecycle cleanup, and namespace isolation. Test
resources must carry a unique owner label; cleanup must compare that live label
before deleting a container or directory.

## Browser management checks

Build the production frontend before running the real Chrome entries:

```text
npm --prefix front run build
node front/tests/browser/table-scroll-contract-smoke.mjs
node front/tests/browser/r102-image-management-smoke.mjs
```

These checks use a temporary Chrome profile and local mock Manager API. They
cover desktop and 390px layouts, keyboard and touch paths, capability and
Logical Model editing, image Rate Card specification rows, partial
multi-currency request details, retries, and cancellation of an in-flight
Artifact request. They do not call a real provider.

## Current User foundation finite workload

The User rehearsal used the release-profile workload harness with 1,000,000
retained V13 terminal requests over 90 days, then migrated that source to
step 17. Two Keys belonged to User A and one to User B. Each backend ran a
20-request/s unviewed baseline for 180 seconds and a 20-request/s visible
home/usage page phase for 180 seconds, using a local mock upstream and Chrome.
The dedicated PostgreSQL 17 database and SQLite file were disposable. The
reports are `/tmp/cyder-user-foundation-statistics-sqlite.json` and
`/tmp/cyder-user-foundation-statistics-postgres17.json`.

| Current measure | SQLite | PostgreSQL 17 | Acceptance |
| --- | ---: | ---: | ---: |
| Proxy responses across both phases | 7,200/7,200 HTTP 200 | 7,200/7,200 HTTP 200 | No terminal failures |
| User A/B filtered requests | 4,800/2,400 | 4,800/2,400 | Exact; wrong owner 0 |
| Home API P95 | 2.85 ms | 2.85 ms | ≤1,000 ms |
| Usage API P95 | 484.28 ms | 317.14 ms | ≤2,000 ms |
| Commit-to-Chrome P95 / slowest | 5,019 / 5,400 ms | 4,980 / 5,931 ms | Every request ≤10,000 ms |
| Proxy P95 baseline / visible | 3.31 / 3.55 ms | 167.94 / 6.75 ms | Visible phase adds ≤max(10%, 5 ms) |

The PostgreSQL unviewed baseline had a higher proxy P95 than its visible
phase; the measured result satisfies the added-latency limit, but does not
establish that browser reads improve proxy latency. The harness checked
terminal User attribution, filtered totals, Writer and projection state,
resource samples, and Chrome visibility. It does not measure maximum
throughput, real upstreams, production hardware or a cold full rebuild.
Run the maintained harness with:

```text
cargo test --locked -p cyder-database --test statistics_performance -- --ignored --nocapture --test-threads=1
node scripts/statistics-load.mjs --backend=sqlite --output=/tmp/cyder-user-foundation-statistics-sqlite.json
CYDER_TEST_POSTGRES_URL=<dedicated-loopback-test-url> node scripts/statistics-load.mjs --backend=postgres17 --output=/tmp/cyder-user-foundation-statistics-postgres17.json
```

The three real-proxy User admission/wallet/cancellation cases live under
`proxy::direct_execution_regression::images::user_foundation`. The four
Redis 7 governance contracts use an isolated test database. Native SQLite
backup/restore and PostgreSQL 17 dump/restore, including an actual old
16-step binary rejection against the upgraded databases, are recorded in
[User foundation](user-foundation.md) and
[the Task 14 completion record](../task/user-foundation.md).

## Historical home and usage statistics finite workload

The historical Task 19 report
(`task/home-usage-accounting-evidence/task-19.md`, not included in this checkout)
records the independently accepted SQLite and PostgreSQL 17 runs, raw JSON,
query plans, failed attempts and fixes. Its dataset has one million terminal
requests over 90 days, with a valid UsageFact per request, 20 Providers, 100
Models, 100 API keys, old and new accounting policies, multicurrency and
multicomponent rows. Six warmed database reads and the real Manager/Chrome
phase are distinct measurements. Each database ran two 180-second phases at
20 new proxy requests per second against the same mock upstream: an unviewed
baseline and a visible home page refreshing about every five seconds. The
visible phase checked each terminal commit through to browser display,
alongside Writer/notification/backlog and RSS samples.

| Accepted measure | SQLite | PostgreSQL 17 | Limit |
| --- | ---: | ---: | ---: |
| Home API P95 | 5.703 ms | 6.101 ms | 1,000 ms |
| Usage API P95 | 454.964 ms | 308.833 ms | 2,000 ms |
| Commit-to-Chrome P95 / slowest | 5,055 / 5,357 ms | 5,036 / 5,332 ms | Every request ≤10,000 ms |
| Proxy P95 increase over baseline | 0.029 ms | 0.096 ms | ≤max(10%, 5 ms) |
| Visible-stage completed/committed/observed | 3,600/3,600/3,600 | 3,600/3,600/3,600 | Exact match |

Both databases finished with no pending statistics, Writer or notification
work; no persistent RSS climb was observed in this finite run. SQLite kept
immutable Evidence/USD facts on WAL `FULL` and rebuildable projections on
WAL `NORMAL`; PostgreSQL processed at most two statistics markers in
parallel. The database-only cold rebuild correctness check used 1,000 rows,
not one million. The fixture's million-row financial rollups are generated
deterministically for read-side load; the live write phase traverses the real
terminal, financial, Manager and Chrome paths. The numbers cannot be used as
maximum throughput, provider network latency or actual provider cost.

Reproduce focused database and browser checks only against disposable databases:

```text
cargo test --locked -p cyder-database --test statistics_performance -- --ignored --nocapture
npm --prefix front run build
node front/tests/browser/home-usage-accounting-smoke.mjs
```

The ignored live-load test is a fixture server and must be driven by
`scripts/statistics-load.mjs`, not run alone as an ordinary test. The exact
20 RPS driver invocation and database selection are in the Task 19 report;
its raw files are the acceptance record. PostgreSQL checks require
the guarded loopback `CYDER_TEST_POSTGRES_URL`. Cold rebuild, BUILDING/LAGGING
presentation and queue drain must be read with the corresponding state
assertions, not inferred from API latency alone.

## Interpretation

Record the exact commands, exit codes, passed and ignored counts, environment,
container identity, and cleanup result. An ignored test counts only after its
dedicated entry point executes it. Resource measurements describe that run on
that host and configuration; they do not establish a theoretical capacity or
paid-provider performance.
