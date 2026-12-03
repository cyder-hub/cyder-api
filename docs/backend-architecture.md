# Backend architecture

Cyder is a single-admin gateway. The fixed admin/manager/user identity and per-operation permission matrix govern browser access; downstream calls use User-owned API Keys. Services preserve User ownership across roles, Keys, Groups, wallets, sessions and retained evidence. See [identity and permissions](user-foundation.md).

## Dependencies and ownership

```text
cyder-api
├── cyder-domain
├── cyder-database ── cyder-domain
├── cyder-transform ─ cyder-domain
└── cyder-object-store

controller → service → domain/database/object-store
proxy → service/domain/database/transform
main → configuration, startup, application composition and shutdown
```

`cyder-domain` owns pure contracts, invariants, state transitions and IDs. It does not depend on Diesel, Tokio, configuration, HTTP controllers or application services. `cyder-database` owns SQLite/PostgreSQL mapping, transactions, repositories, startup migrations and bounded database execution. `cyder-transform` owns protocol decoding, IR, encoding, streams, sensitive field access and transform quality. `cyder-object-store` owns generic byte-transparent Local/S3 transport, conditional publication, multipart, scans and safe errors; it does not interpret request identities or financial facts.

Application services coordinate these contracts. Controllers map authentication, permissions, input and output. Proxy owners resolve one execution plan, materialize one upstream request, dispatch once and finalize evidence. Lower layers never depend back on controllers or proxy orchestration.

| Path | Responsibility |
| --- | --- |
| `crates/domain/src/channel` | Nineteen current Sources across four wire families, configuration shapes, API registry, constraints and generation policy |
| `crates/domain/src/cost`, `fx`, `credit` | Pricing arithmetic and coverage, frozen FX, User wallets and natural-cycle replenishment |
| `crates/domain/src/request_evidence` | Immutable terminal, usage, pricing, transform and Artifact contracts |
| `crates/database/src/bootstrap`, `startup` | New-base transaction, schema/connection/settings validation and Secret preparation |
| `crates/database/src/catalog` | Current model, billing-profile and Rate Card repositories |
| `crates/database/src/terminal` | One atomic request/data/tools/Artifact/sensitive-summary and applicable wallet/ledger transaction |
| `crates/database/src/query`, `statistics` | Retained request projections and exact bounded fact aggregation |
| `crates/database/src/runtime` | Pool/admission/deadline ownership, transaction execution and observations |
| `server/src/config`, `cli.rs`, `main.rs` | Typed configuration, offline fixed commands, process composition and signals |
| `server/src/service/bootstrap`, `app_state.rs` | Production component composition and shared application dependencies |
| `server/src/service/auth` | Three-role User authentication, sessions, password/TOTP and scoped reauthentication |
| `server/src/service/admin` | Authorized management workflows and Catalog mutation/publication |
| `server/src/service/catalog`, `user_model_access` | Trusted execution/pricing snapshots and independently published Group access |
| `server/src/service/user_keys` | Shared admin/self credential commands and global per-User Key-count policy |
| `server/src/service/runtime` | Provider credential selection and User request leases, using memory or Redis |
| `server/src/service/fx_rate`, `rating_context`, `credit_replenishment` | Protected FX publication/freeze, request pricing context and User plan execution |
| `server/src/service/request_evidence`, `artifact` | Finalization, bounded sole terminal Writer, capture, reads and reconciliation |
| `server/src/service/self_account` | Current-User-only personal projections, safe failures and connection capabilities |
| `server/src/service/model_diagnostics`, `proxy/model_diagnostics` | Bounded in-memory plans/proofs and formally governed execution |
| `server/src/service/sensitive_content`, `proxy/runtime/sensitive_content` | User policy publication, bounded CPU work, final request protection and response restoration |
| `server/src/service/provider_balance`, `account_balance` | Manual upstream allowance and independent Key-owner wallet reads |
| `server/src/service/operation_audit` | One independent best-effort result after selected business mutations |
| `server/src/service/metrics`, `performance_log` | Fact-only reads, current-process metrics and bounded observation files |
| `server/src/service/lifecycle`, `http_server.rs` | Eight supervised owners, startup barrier, HTTP/request ownership and bounded shutdown |

Generated Diesel schema files are reviewed against their SQL base and generator/input changes. `db_object!` provides dual-backend module mapping; generated visibility is not permission to broaden handwritten APIs. The [protocol matrix](protocol-compatibility.md) is generated from its YAML and generator.

## Installation and startup

SQLite and PostgreSQL share a 43-table, 386-column business schema. The four core request/data/tool/Artifact tables have 30/29/28/14 columns. The migration history is base `20261106000000` followed by diagnostic accounting migration `20261203000000`. Bootstrap owns the outer transaction, the three current setting seeds and an initial global `PRESET` FX fact only when the FX table is empty. The current settings are `fx.automatic_enabled`, `user.default_group_id` and `user.max_keys_per_user`. Browser bootstrap creates the first admin.

Treat released migrations as immutable. Use one version per change by default and pair the SQLite and PostgreSQL migrations. Split versions only when the upgrade requires separate migration boundaries. Startup checks that the applied versions form a prefix of the embedded migrations and runs the pending suffix in order within the outer transaction. Database contract tests compare the schema with its reviewed snapshot and exercise both empty initialization and retained evidence from the applied base. New installation uses independent empty Artifact, Redis and performance-log locations. See [deployment](deployment.md).

SQLite enables foreign keys and uses the immediate bootstrap transaction. PostgreSQL owns public-schema advisory lock `(731702201,0)` with the bounded lock wait. Startup checks the connection, migration history and required settings before continuing with Secret and FX initialization.

The synchronous CLI handles help, `config example [--full]` and `check config` before logging, Tokio, global runtime configuration, directory preparation and network clients. `serve` validates configuration, initializes the database and Secrets, builds `AppState` through `create_app_state` and its initial Catalog clear/reload, starts/seals the fixed task catalog, crosses the startup barrier, binds the listener and drives the owned HTTP runtime and shutdown.

## Execution, Catalog and request identity

Names containing `/` resolve direct Provider/Model identity. Other names resolve exactly through the Logical public-name registry, including derived suffixes, with no physical fallback. Logical calls authorize the public name and physical target under the Group contract; direct calls additionally require direct access. Hosted tools independently authorize their physical model under the same Provider.

Execution-affecting mutations acquire the Catalog fence, perform their transaction and publish a complete trusted snapshot. Rollback/no-op republishes authoritative state. Invalid or uncertain publication fails closed until recovery; readers do not use a partial snapshot. Group writes publish their own trusted access snapshot. Memory/Redis caches retain current business keys and invalidation only; no old namespace is read, adopted or scanned for cleanup.

Availability Explain uses the trusted Catalog and Group snapshots without selecting/decrypting credentials, consuming a lease, probing upstream or creating evidence. Generation chooses an applicable same-wire API, instance default or legal minimum-loss alternative according to the code-owned priority. After freezing the public/physical identities, Source/API, credentials, capabilities, Patch and pricing context, runtime dispatches once. Failure does not choose another target or API.

The proxy generates the canonical UUID `X-Request-ID`; a valid bounded `X-Client-Request-ID` remains untrusted troubleshooting input. Reserved identity and tracing headers are protected from Patch and filtered before upstream dispatch. See [observability](observability.md) and [client identity](web-security-client-identity.md).

## Financial evidence and reads

Wallet admission reads the committed User account row. There is no balance cache, wallet lease, unknown-exposure counter or all-history verification. RPM/concurrency leases remain a separate live governance owner. API Keys do not own wallets or quotas.

The four accounting modes are independent wallet/cost switches. Every dispatch freezes a committed effective rational USD/CNY fact with its pricing instant, model/profile, price/calendar versions and adjustment, after applicable wallet admission. Missing FX blocks dispatch in every mode. The initial `PRESET` ratio is 72691/10907 CNY per USD. FX writes remain protected through database commit, uncertain-result recovery and snapshot publication. Failure to recover rejects new freezes, and clock rollback cannot select an older fact. In-flight requests retain their frozen context.

Each primary and actual tool saves independent P in its pricing currency, W in the wallet currency and U in USD, plus participation, usage and pricing flags. Zero is distinct from missing price/usage or incomplete settlement. Request totals sum saved owner facts, never parent-minus-tool or current FX. Wallet USD includes U only when W is positive; a positive W with zero U remains a real debit. Compatible tool observations merge already-rounded amounts.

The sole terminal transaction writes the immutable request graph and at most one negative `COST_DEBIT` equal to the sum of owner W. Retry identity lookup returns the committed result without comparing an invented digest or posting again. Ordinary reference columns protect all saved price/calendar/adjustment/FX identities, including zero-valued owners. Details decode the selected saved explanations and assemble domain objects from those references. Reads do not repair or rerate history. See [money and FX](request-cost-usd.md) and [pricing calendars](periodic-pricing.md).

The common upstream transport reserves an Evidence Writer queue slot and a finalizer slot before dispatch, including Images, utilities and formal diagnostics. Reservation waits use the existing bounded waiter count and admission timeout; overload returns service unavailable before consuming upstream. The finalizer permit remains owned through the actual terminal transaction, independently of User RPM/concurrency leases. Cancellation drops a reservation that has not been submitted; once frozen, supervised finalization and persistence retain ownership even if the response waiter disappears.

Finalization resolves Artifact captures, prepares the immutable terminal and transfers its reserved queue slot to the Writer. Prepared inputs wait for the existing admitted-byte budget instead of dropping on the short dispatch-admission timeout. This wait uses the database operation deadline. Native preparation is serialized so at most one additional prepared input waits outside that byte budget; live request facts and Artifact captures retain their separate bounded contracts. An individually oversized or invalid input remains an explicit failed completion, never a confirmed success.

Non-streaming success waits for the committed terminal and atomic wallet posting, within the proxy total deadline. Streams deliver ordinary content incrementally and withhold their final success events or normal EOF until commit is confirmed; persistence failure terminates the body without a success marker. A streaming HTTP 200 header alone does not prove a successful stream. Disconnect or confirmation timeout does not cancel an already owned transaction, and Writer retries still return its committed identity without a second debit. Permanent persistence failure, exhausted retries or a worker panic reject further upstream dispatch and make readiness unavailable; repair the cause and restart before accepting new billable work. The queue remains process-local: SIGKILL, power loss and host loss have no durable recovery journal.

Formal diagnostics retain independent upstream assertion and terminal completion outcomes. The response consumer checks the upstream payload and waits for the actual commit receipt before reporting persistence and currency-specific known cost. Diagnostics acquire the common pre-dispatch capacity and retain the same persistence owner. Verified management execution is the sole entry into this path.

Database writers explicitly use write admission. SQLite serializes these operations before connection checkout, retaining the permit until the owned operation actually completes; waiting writers do not occupy reader capacity or connections. Reads remain parallel, and PostgreSQL keeps its bounded concurrency and transaction locks. External SQLite writers can still cause Busy and use the existing finite retry policy; WAL and full synchronization are unchanged. Management result audit remains one independent best-effort write after the business result, without an audit-specific admission or release barrier.

Gateway benchmark success requires retained terminal graphs and exact debits for every accepted request, with zero Writer gaps. Successful HTTP latency now includes commit confirmation. Historical response-only timings and admission gaps remain historical evidence and are not interchangeable with current committed throughput.

Saved Evidence `total_duration_ms` remains the execution duration frozen before persistence, and `persisted_at` remains the terminal preparation timestamp. Client response/stream completion additionally includes commit confirmation. Performance logs expose the intervening stages; these timing scopes must not be treated as identical or used to invent a post-commit update to immutable history.

Statistics read ordinary columns and flags only, in independently bounded 512-row parent/tool batches. Ranking uses exact integers and bounded selected groups; tools never add a primary request count. Management and personal records/statistics share two executing reads and at most 128 accepted reads, including running reads, with the startup-only 300-second default budget. Cancellation retains backend ownership and permits until actual completion/drain. Independent page blocks do not promise one shared MVCC snapshot. There is no query-result cache or statistics worker. See [accounting and statistics](home-usage-accounting.md).

## Artifacts, protection and diagnostics

Artifact policy belongs to the application; transport receives generic object keys and encoded bytes. Local/S3 is selected once at startup. The Artifact owner preserves independent content and object byte SHA values, conditional small-object publication, multipart from the 8 MiB boundary, bounded cancellation and orphan protection. Switching storage does not move or adopt objects. Reads verify saved bytes through the authenticated content route. See [Artifacts](request-payload-artifacts.md).

Sensitive policy plaintext belongs only to the current User. The service freezes the current compiled policy, processes final supported Conversation fields after transforms/Patch, and restores supported finite/stream response fields through request-owned maps. Four immediate CPU permits and owned cancellation/drain bound work. Finalizer retains only the safe summary, which joins the terminal transaction; no map or plaintext policy is persisted in evidence or Redis. Summary absence is not proof that protection ran. See [sensitive content](sensitive-content.md).

Formal diagnostics use the verified management actor and saved upstream target. Plans, proofs, queues, assertions and results remain in memory. Three immediate application permits bound execution. The common dispatch fence, Evidence, Artifact and cancellation contracts apply. New diagnostic roots store the actor User with a null downstream Key pair and exclude wallet and consumer sensitive-policy processing. A saved Provider check enters this path. Draft checks have their own temporary connection path. See [diagnostics](model-diagnostics.md).

Upstream allowance queries use seven fixed code strategies and current saved credentials. Ollama Cloud reads included and purchased USD balances from its fixed official host. The strategies preserve money/point/window units and proven owner grouping, and never become admission, billing or historical consumption facts. `GET /ai/account/balance` independently returns only the authenticated Key owner's posted User wallet. See [allowance](provider-balance-and-usage.md) and [wallet balance](provider-balance.md).

## Supervision and shutdown

The fixed catalog contains eight owners:

| Task | Policy |
| --- | --- |
| `request_evidence_persistence` | Critical |
| `request_artifact_writer` | Degradable |
| `request_artifact_reconciler` | Degradable |
| `catalog_memory_cache_cleanup` | Degradable |
| `fx_rate_refresh` | Degradable |
| `credit_replenishment` | Degradable |
| `manager_session_cleanup` | Degradable |
| `performance_log_writer` | Degradable |

The bind-time barrier requires every owner to register and reach its allowed startup state. Critical Evidence failure initiates shutdown and a failing process result. Manager, Dashboard and Prometheus project state read-only; they do not restart owners.

Shutdown stops accept, linearizes the dispatch fence and allows bounded request/stream grace, then force-cancels and reaps remaining connections/requests. Evidence/Artifact and protected mutation owners drain before workers/database close, preserving Writer ownership and Join. Every phase shares the absolute global deadline; Unix signal setup precedes the startup milestone. No new business dispatch is admitted after the fence.

## Operational observations

Operation audit captures the actual selected result and typed content, then attempts one independent best-effort insert. It has no audit admission, transaction attachment, Secret/Artifact release barrier, retry queue or worker. Current permissions filter queries and historical associations before pagination. See [operation records](operation-audit.md).

Prometheus describes only the current process and fixed bounded series, never persistent history replay. Its optional root `/metrics` uses its own optional Bearer secret and bounded scrape admission. Performance logs are bounded lossy JSONL observations with admin-only export, separate from business facts. Server/client clocks, SQL observations, dropped data and incomplete flushes keep their explicit limitations. Business pages use entry/filter/page/save or explicit refresh, without automatic polling. See [metrics](prometheus-metrics.md) and [performance logs](performance-logs.md).

## Verification

In GitHub Actions, `rust-test-build` packages Cargo's native test executables for the backend, PostgreSQL 17/18, S3 and console browser jobs. A frontend-only run builds just the browser fixture. Each consumer executes its own tests and owns its own services. Reruns can restore the compiled suite for the same checked-out commit, runner image, toolchain and build settings. Cargo documentation tests run in the build job. Release benchmarks and the production Docker image use their respective release builds.

Use native Cargo/npm/Docker commands. Unit and integration contracts are built from the current base and domain constructors; there are no historical fixture or schema-chain gates. Dedicated resources must be selected and discovered explicitly; zero cases or ignored cases alone do not pass.

```bash
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo test --locked --workspace
cargo test --locked -p cyder-database --features test-support --test contracts
cargo test --locked -p cyder-database --features test-support --test contracts postgres -- --ignored --test-threads=1
cargo test --locked -p cyder-object-store --features test-support --test contracts
cargo test --locked -p cyder-object-store --features test-support --test contracts s3_ -- --ignored --test-threads=1
cargo test --locked -p cyder-api --features test-support --test management_http --test personal_http --test proxy_http --test config_cli --test lifecycle_process -- --test-threads=1
cargo test --locked -p cyder-api --features test-support --test runtime_redis --test artifact_s3 -- --ignored --test-threads=1
cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick
cargo run --locked -p cyder-api --bin log_lint
cargo run --locked -p cyder-api --bin persistence_boundary_lint
cargo run --locked -p cyder-api --bin compatibility_matrix -- --check
node front/tests/browser/console.mjs
node scripts/benchmark/run.mjs --group all --check --output .tmp/benchmark-check
```

PostgreSQL uses a fresh loopback test resource and validated ownership; reset-style tests serialize that resource. Redis uses an independent namespace and MinIO a dedicated bucket. Test-only connection variables are not product configuration overrides. Different global YAML configurations require separate processes; `--test-threads=1` does not reset LazyLocks. The browser driver owns native fixture processes, Chrome and cleanup. Million-scale datasets are `SKIPPED_NOT_REQUIRED`. The [benchmark contract](../benchmarks/contract.md) defines formal sample counts, failure reporting and measurement limits without historical comparison or performance thresholds.
