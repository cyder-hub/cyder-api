# Capacity and fault acceptance

R10.2 keeps capacity and fault checks as explicit local release evidence. These
checks verify bounded behavior, recovery, resource return, and shutdown for the
tested finite workload. They are not a maximum-throughput benchmark or a
long-running soak.

## Core finite-resource checks

Run the current image resource suite:

```text
rtk cargo test --locked -p cyder-api --lib \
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
rtk cargo test --locked -p cyder-api --lib direct_execution_regression
```

## PostgreSQL and schema checks

Use only a guarded, disposable loopback PostgreSQL 17 database selected by
`CYDER_TEST_POSTGRES_URL`:

```text
rtk proxy python3 scripts/schema_contract_check.py --backend postgres
rtk cargo test --locked -p cyder-database --test r102_postgres \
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
rtk cargo test --locked -p cyder-object-store \
  fixed_minio_object_store_conformance -- --ignored --nocapture
rtk cargo test --locked -p cyder-api \
  fixed_minio_artifact_end_to_end -- --ignored --nocapture
```

They verify gzip bytes and hashes, multipart upload, partial capture,
recovery for new requests, lifecycle cleanup, and namespace isolation. Test
resources must carry a unique owner label; cleanup must compare that live label
before deleting a container or directory.

## Browser management checks

Build the production frontend before running the real Chrome entries:

```text
rtk npm --prefix front run build
rtk proxy node front/tests/browser/table-scroll-contract-smoke.mjs
rtk proxy node front/tests/browser/r102-image-management-smoke.mjs
```

These checks use a temporary Chrome profile and local mock Manager API. They
cover desktop and 390px layouts, keyboard and touch paths, capability and
Logical Model editing, image Rate Card specification rows, partial
multi-currency request details, retries, and cancellation of an in-flight
Artifact request. They do not call a real provider.

## Interpretation

Record the exact commands, exit codes, passed and ignored counts, environment,
container identity, and cleanup result. An ignored test counts only after its
dedicated entry point executes it. Resource measurements describe that run on
that host and configuration; they do not establish a theoretical capacity or
paid-provider performance.
