# Capacity and fault acceptance

R9.8 provides a bounded, local acceptance workflow for the two supported deployment layouts. It is a correctness, recovery, resource-convergence, and shutdown check—not a benchmark for maximum capacity and not a long-running soak.

## Run it

Build one Linux/amd64 production image and run both layouts sequentially:

```text
docker build --platform linux/amd64 -t cyder-api:r98-acceptance .
python3 scripts/r98-acceptance.py run --layout both --image cyder-api:r98-acceptance
python3 scripts/r98-acceptance.py verify-report RUN_DIR
```

`RUN_DIR` is the absolute directory printed by `run`. Before tests or load, the two-layout run rebuilds the current Linux/amd64 Docker context and requires its immutable image ID to match the supplied tag. The final command validates that attestation, source/image identity, both backend results, every required evidence layer, nonzero test executions, request budgets, samples, failures, missing coverage, redaction, and cleanup. A one-layout run is useful for diagnosis but deliberately remains incomplete.

The separate destructive PostgreSQL test entry point is:

```text
python3 scripts/r98-acceptance.py postgres-tests
```

Every run creates only `cyder-r98-*` resources, records exact ownership in `resource-manifest.json`, stores secrets in mode-0600 files below a mode-0700 directory, and cleans only resources whose names and live Docker labels match that manifest. If interrupted, rerun:

```text
python3 scripts/r98-acceptance.py cleanup RUN_DIR
```

## What is covered

- minimal SQLite/Local/memory and full PostgreSQL/Redis/MinIO deployments, each with 2 CPU, 4 GiB, and `restart=no`
- four downstream protocols, direct and Logical Model names, non-streaming and streaming concurrency at 1/4/16/32
- Evidence/Artifact/DB saturation owners, projection competition, 8 MiB responses, slow clients, cancellations, and resource release
- authenticated governance 429 with zero upstream dispatch and a durable error record
- PostgreSQL, Redis, Local, and MinIO outages and recovery, including typed gaps/failures and authenticated gzip/hash readback
- real SIGTERM grace and second-signal force cancellation while four protocol streams are genuinely upstream-active
- the owning Rust suites plus six exact ignored PostgreSQL tests on a fresh PG17 target

The per-layout hard limit is 2,000 HTTP attempts. The planned group limits total 1,932. Metrics are measurements, not fixed release thresholds; compare results only when build, host, profile, request shapes, and sampling method match.

## Reading results

`report.json` is the machine contract. `report.md` is a compact generated index. Private raw logs and request IDs remain in `RUN_DIR/raw`; they are not committed. Normal traffic must have complete RequestRecord/UsageFact/CostFact/Artifact sets and zero unexpected gaps. Injected faults are checked against explicit typed outcomes, and recovery checks only new work—historical failures are not rewritten.

The current measured result is summarized in [`task/r9.8-acceptance-report.md`](../task/r9.8-acceptance-report.md). The result establishes behavior only for the tested finite profile on this host. It does not establish maximum throughput, other-host capacity, long-duration stability, or real paid-provider performance.
