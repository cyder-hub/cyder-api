# Request and Response Payload Artifacts and Analysis

Cyder R4.8 stores complete application-Body evidence and readable atomic stream prefixes in exactly one startup-selected Artifact backend: Local or S3. R4.9 analyzes that evidence on demand in the administrator's browser without adding a server-side analyzer, index, or derived Artifact. Artifact schema v4 has four canonical stages:

1. `DOWNSTREAM_REQUEST`: exact application bytes collected after downstream API-key authentication and before protocol parsing.
2. `UPSTREAM_REQUEST`: final serialized bytes passed to the selected upstream transport after Transform, Request Patch, Conversation sensitive-content protection, and final shape validation.
3. `UPSTREAM_RESPONSE`: a finite decoded application Body, or the exact accepted upstream SSE records and normal-EOF tail.
4. `DOWNSTREAM_RESPONSE`: a finite Body materialized by the gateway, or the exact serialized downstream events accepted before guarded delivery, after any supported current-request marker restoration.

Conversation, independent image generation/edit, Embedding, Rerank, and CountTokens attempt the stages they reach. JSON, multipart attachments, Base64 content, and streaming image events remain byte-transparent application bodies; the Artifact subsystem never fetches a referenced remote image. A legal zero-length Body is `COMPLETE`; a stage that never forms has no placeholder row. Models List is a local authenticated operation and creates no Artifact. Actual response shape, not request `stream` intent, owns response capture. A normal terminal forms `COMPLETE`, an atomically readable prefix may form `PARTIAL`, and a capture failure forms `FAILED`.

Artifact failure is evidence degradation, not an execution dependency. Admission, capacity, compression, storage, timeout, reconciliation, read, or database failure does not change the already-selected proxy response. Cyder does not retry, backfill, sample, mirror, or fall back to another backend for an Artifact business write.

## Security boundary

Captured bodies can contain prompts, tool arguments, embedded media, application secrets, generated content, and complete Provider error details. Cyder preserves those application bytes without field deletion, reserialization, or sanitization.

- Artifact gzip is compression, not encryption or sanitization. Protect the Local root or S3 bucket, backups, and Manager Session as sensitive data.
- [Sensitive-content protection](sensitive-content.md) encrypts saved User policies, not Artifact content. A Conversation's downstream request retains the original, upstream request retains the actual protected body, upstream response retains original Provider output, and downstream response retains the actual restored body/error/prefix. Pre-dispatch blocking creates no fabricated upstream stages. An ordinary User's safe protection summary does not grant Artifact-body access.
- Body bytes exist only in the selected object backend. They are not stored in RequestRecord, Request Diagnostic, receipt, metrics, ordinary logs, browser storage, or Pinia.
- The relational database stores closed typed metadata, including logical `objects/v1/...` identity, sizes, hashes, and `LOCAL | S3`; it never stores a Local absolute path or physical S3 endpoint, bucket, prefix, credential, upload ID, or fully joined key.
- Authentication headers, cookies, query parameters, original URLs, downstream API keys, Provider credentials, and upstream response headers are outside all four capture points.
- Ordinary logs may retain backend, operation, low-cardinality error class, status, attempt, and retryability. They must not contain Body bytes or hashes, Artifact hashes, request IDs from the Artifact runtime, object locators, credentials, or full SDK errors.
- Manager content always passes through the authenticated gateway. There is no presigned URL, static object route, arbitrary object-key/path access, or direct S3 download.
- Artifact metadata and content require the current Manager Session, but never a `secret_governance` reauthentication grant. Anonymous or revoked sessions fail with `no-store`; adding a Secret-governance prompt is not an Artifact security feature.

## Startup configuration

`request_artifact` is startup-only and YAML-only. Put one discriminated backend mapping in the resolved base `config.yaml`, then restart. There are no `CYDER_REQUEST_ARTIFACT_*` overrides and no runtime backend switch.

Local default:

```yaml
request_artifact:
  backend:
    type: LOCAL
    root: null
    min_free_bytes: 1073741824
    min_free_percent: 5
  queue_capacity: 256
  worker_concurrency: 2
  max_buffered_plaintext_bytes: 536870912
  completion_timeout_seconds: 120
  shutdown_drain_timeout_seconds: 120
  orphan_grace_seconds: 3600
  reconcile_interval_seconds: 300
  reconcile_batch_size: 128
```

S3 shape, with deliberately invalid placeholders:

```yaml
request_artifact:
  backend:
    type: S3
    endpoint_url: https://s3.example.invalid
    region: us-east-1
    bucket: replace-with-a-dedicated-bucket
    key_prefix: replace-with-a-dedicated-prefix
    access_key_id: "<required access key id>"
    secret_access_key: "<required secret access key>"
    connect_timeout_seconds: 5
    operation_attempt_timeout_seconds: 30
    operation_timeout_seconds: 120
    stream_idle_timeout_seconds: 30
  queue_capacity: 256
  worker_concurrency: 2
  max_buffered_plaintext_bytes: 536870912
  completion_timeout_seconds: 120
  shutdown_drain_timeout_seconds: 120
  orphan_grace_seconds: 3600
  reconcile_interval_seconds: 300
  reconcile_batch_size: 128
```

`LOCAL` and `S3` are mutually exclusive. Retired flat `local_root`, `min_free_bytes`, and `min_free_percent` fields are rejected with a migration error. `root: null` resolves once to `<resolved data_dir>/artifacts`; an explicit Local root must be absolute. The Local adapter fails closed for unsafe permissions, symlinks, wrong types, substituted entries, dangerous paths, or an unowned non-empty directory.

Common validation bounds are:

| Setting | Contract |
| --- | --- |
| `max_body_size` | 1 MiB–512 MiB |
| `queue_capacity` | 1–65,536 |
| `worker_concurrency` | 1–32 |
| `max_buffered_plaintext_bytes` | At least `max(max_body_size, proxy_request.non_stream_response.decoded_body_limit_bytes)` |
| completion and shutdown-drain timeouts | 1–3,600 seconds |
| `orphan_grace_seconds` | 60–604,800 seconds |
| `reconcile_interval_seconds` | 60–3,600 seconds |
| `reconcile_batch_size` | 1–4,096 examined entries or rows per pass |
| Local `min_free_bytes` | Positive integer |
| Local `min_free_percent` | 1–50 |

### S3 locator and timeout grammar

- `endpoint_url`, `region`, `bucket`, `access_key_id`, and `secret_access_key` are required. `key_prefix` omitted, null, or empty selects the whole dedicated bucket. Session tokens are unsupported.
- Endpoint is exactly `http(s)://host[:port]`: no userinfo, query, fragment, or non-root path. HTTP is accepted without classifying or resolving the host, but must be confined to a trusted isolated network. It does not make the Bucket public or bypass SigV4, integrity verification, or redirect rejection.
- Bucket length is 3–63 and uses lowercase ASCII letters, digits, dots, and hyphens with alphanumeric edges. Consecutive dots, IP-address form, and AWS-reserved prefixes/suffixes are rejected.
- Region length is 1–64 and uses lowercase ASCII letters, digits, and hyphens with alphanumeric edges.
- A non-empty key prefix is at most 512 ASCII bytes and uses letters, digits, `.`, `_`, `-`, and `/`. It cannot start/end with `/`, contain `//`, or contain `.` or `..` segments. Cyder performs no normalization.
- Connect timeout defaults to 5 seconds and allows 1–60; attempt defaults to 30 and allows 1–300; operation defaults to 120 and allows 1–3,600; stream-idle defaults to 30 and allows 5–300. Operation must be at least attempt and no greater than `completion_timeout_seconds`.
- Credentials come only from this YAML. Cyder does not use AWS environment variables, profiles/shared config, IMDS/ECS, Web Identity, SSO, or an `aws-config` default chain. Rotate credentials by updating the base YAML and restarting; there is no live reload or overlap mechanism.

## S3 bucket and namespace preflight

The administrator must create the bucket and credentials before starting Cyder. Production code never creates or deletes a bucket, changes a bucket policy, or enables/disables Versioning, Object Lock, or Lifecycle.

Use a bucket and namespace dedicated to one Cyder instance. The namespace marker is `.cyder-request-artifact-root-v1` under the selected prefix. First claim succeeds only for an empty namespace; an existing marker must have the exact managed content. Unknown objects are preserved and make observation degraded. The marker is not a lock, so two writers must never share the namespace.

Startup fails closed unless all of these checks pass in fixed order:

1. HeadBucket and explicit authorization.
2. Versioning has never been enabled; both `Enabled` and `Suspended` are rejected.
3. Object Lock is absent or disabled.
4. Every enabled Lifecycle rule is provably disjoint from a non-empty namespace. Empty-prefix deployments reject all enabled rules; tag, `And`, empty, complex, or overlapping filters are rejected.
5. Namespace listing/marker ownership.
6. Conditional Put, Head, full Get, and Delete probe.
7. Create, UploadPart, exact ListMultipartUploads, and Abort probe.

The client uses path-style requests, fixed standard retry with at most three attempts, and required-only SDK checksum behavior. The deterministic Artifact SHA-256 values—not ETag, provider checksum, or object metadata—remain integrity authority. Fixed MinIO is an archived amd64 CI protocol fixture only; it is not a production deployment or security-update recommendation.

## Object publication and reads

Local and S3 use one deterministic standard gzip level-6, mtime-0, OS-255, single-member codec. The same application bytes produce the same gzip bytes, sizes, and SHA-256 values on both backends. Response `content_encoding` describes captured application content and remains `IDENTITY`.

S3 compressed output below 8 MiB, including empty input, uses conditional PutObject. Output at or above 8 MiB uses sequential 8 MiB multipart parts and conditional CompleteMultipartUpload. A duplicate with identical bytes converges through a complete Get; different bytes at the deterministic key are `OBJECT_CONFLICT`. Cyder never performs an unconditional overwrite. Failure, timeout, cancellation, and shutdown attempt AbortMultipartUpload; uncertain resources are left for reconciliation.

Manager reads use one sequential GetObject—never Range, parallel segments, or presigned access. The reader withholds up to the final 64 KiB until stored size and object SHA-256 pass. Internal identity verification also checks gzip, decoded size, and content hash. A 404 becomes `MISSING`; integrity failure becomes `CORRUPT`; transport, TLS, timeout, authorization, throttling, or service failures leave object state unchanged and make runtime health degraded.

The immutable capture outcomes are `COMPLETE`, `PARTIAL`, and `FAILED`. COMPLETE/PARTIAL may be `PRESENT`, `MISSING`, or `CORRUPT`; FAILED is `NOT_CREATED`. PARTIAL has exactly one of `EXECUTION_INTERRUPTED`, `CLIENT_CANCELLED`, `TIMEOUT`, `BODY_LIMIT_EXCEEDED`, `CAPTURE_CAPACITY_EXHAUSTED`, `CAPTURE_STORAGE_INTERRUPTED`, or `SHUTDOWN_INTERRUPTED`.

## Reconciliation and runtime health

Reconciliation uses independent cursors for startup probe objects, multipart uploads, final objects, and database `PRESENT` rows. It advances cursors only after a successful page and processes only strict canonical keys older than the grace boundary.

- Unknown objects/uploads are never deleted or aborted.
- Final objects require an authoritative database absence check before deletion.
- Database uncertainty preserves objects.
- S3 multipart enumeration is bucket-wide for MinIO compatibility, then canonical namespace parsing enforces known-only actions. This is why the bucket must be dedicated even when `key_prefix` is non-empty.
- HeadObject patrol changes only 404 to `MISSING` and size mismatch to `CORRUPT`; it does not download every object.
- Recovery re-runs the full namespace/policy/ordinary/multipart gate before reopening writes. There is no manual reset or Local fallback.

Authenticated `GET /api/admin/request-artifacts/runtime` returns exactly schema version, `LOCAL | S3`, lifecycle, accepting, 14 low-cardinality error counts, last error class/time, and recovery time. It rejects query parameters and never returns a locator, credential, URL, full SDK error, object/request identity, or hash.

## Backend and location changes

R4.8 is a direct startup cutover, not migration or replication. Before changing Local↔S3, Local root, or any S3 endpoint/bucket/prefix:

1. Stop the single Cyder instance and take the required database/object backup.
2. Ensure all request-derived evidence is empty: RequestRecords, their Artifact/diagnostic rows, and derived request/rollup state. There is no runtime auto-clear command; use an operator-owned empty target or separately verified backup/reset procedure before changing the backend.
3. Change the base YAML and restart. Startup rejects any Artifact row whose stored backend differs from the selected backend.

The switch does not copy, adopt, or delete physical objects. Local→S3 leaves old Local files; S3→Local or S3 location changes leave old S3 objects. Cleanup, retention, migration, and manual deletion remain separately designed future work. Do not point the new backend at those old objects and assume they have been adopted.

## Manager API and Record Payload tab

The living contract is [manager-request-record.openapi.yaml](openapi/manager-request-record.openapi.yaml).

- `GET /api/admin/request-records/{request_id}/artifacts` returns schema version 4, actual response facts, and zero to four canonical entries. `storage_backend` is `LOCAL`, `S3`, or null for FAILED.
- `GET /api/admin/request-records/{request_id}/artifacts/{artifact_kind}/content` accepts the four fixed lower-case kinds and serves the verified stored gzip representation.
- `GET /api/admin/request-artifacts/runtime` exposes only the frozen operational projection described above.

Metadata and runtime responses never expose an object key, physical locator, database ID, or Body. Content rejects queries and Range. An absent `Accept-Encoding`, explicit acceptable gzip, or applicable wildcard succeeds; explicit gzip rejection returns `1307/406`. Success uses `no-store`, `nosniff`, exact stored `Content-Length`, `Content-Encoding: gzip`, and a canonical ASCII attachment filename.

The Record drawer loads metadata only when Payload is selected and content only after an explicit analysis or download action. The four stages keep independent loading/error/cancel state. Browser HTTP decoding exposes application bytes; source-encoded content remains download-only. Metadata hash comparison is COMPLETE-only.

## Browser Payload Analysis Workbench

The Payload tab is one four-stage evidence matrix plus one active workbench. It is deliberately scoped to the current Request. The list never reads Body content, and changing Request, closing the drawer, losing the Manager Session, or unmounting clears all inputs and results. Leaving the Payload tab cancels active network and Worker work but may retain at most one bounded completed result for each of Inspect, Compare, Search, and Events until that Request boundary ends. No Body, query, filter, or result is written to the URL, Pinia, LocalStorage, SessionStorage, IndexedDB, or Cache API.

Each stage presents three independent facts:

1. **Capture evidence:** whether the gateway formed `COMPLETE`, `PARTIAL`, or `FAILED` evidence, including the fixed partial reason or failure code.
2. **Current object/read evidence:** `PRESENT`, `MISSING`, `CORRUPT`, or `NOT_CREATED`, plus whether an application-byte read reached checked EOF. `Content-Length` is the stored gzip wire length and is never the application-byte progress denominator.
3. **Browser analysis evidence:** complete, truncated/controlled stop, no result, failed, cancelled, or not run. A complete capture does not imply a complete analysis, and a PARTIAL saved prefix does not imply an unverified read.

### Eligibility and semantics

- **Inspect** accepts readable identity JSON or UTF-8 text. Text inline inspection is capped at 2 MiB. Strict incremental JSON accepts one stage up to 8 MiB, preserves duplicate-key errors, exact numeric lexemes and JSON Pointer paths, and never uses `JSON.parse` as evidence parsing. A syntactically complete PARTIAL JSON prefix remains explicitly marked partial.
- **Compare** operates on the fixed request pair or response pair. Same-Wire, non-streaming JSON may produce a structural diff; objects are unordered and arrays compare by index. Cross-Wire pairs are side-by-side evidence with protocol labels and a Transform-tab pointer, never a semantic mapping. Streaming responses do not claim a JSON pair diff. The two JSON inputs share a 16 MiB cap and retain at most 2,000 diff entries.
- **Search** scans the selected readable stage or all readable stages in canonical order for one exact or ASCII-insensitive UTF-8 literal. It does not provide regex, locale folding, fuzzy search, or cross-Request search. Results retain byte ranges, 1-based line numbers, bounded snippets, and at most 200 hits.
- **Events** is available only for readable `UPSTREAM_RESPONSE` and `DOWNSTREAM_RESPONSE` evidence when `actual_response_mode=STREAMING`. It incrementally mirrors the gateway's raw SSE record grammar and can filter direction, dispatch state, event, id, and data. Each direction has its own 1-based record order. Results describe a stream event sequence/check only: there is no per-event timestamp, latency, upstream/downstream pairing, or inferred provider terminal meaning. At most 1,000 matching records are retained.

Opaque, binary, source-encoded, absent, failed, missing, or corrupt stages remain explicit and cannot silently fall back to main-thread analysis. They may still be eligible for the raw download described below when the Manager content contract permits it.

### Worker and resource boundary

Analysis requires a same-origin module Worker, Fetch `ReadableStream`, `AbortController`, fatal `TextDecoder`, and transferable `ArrayBuffer`. The Manager access token stays in main-thread memory and is never sent to the Worker. If a required browser capability is absent, analysis is disabled while metadata and raw download remain available.

Every action starts one authoritative 120-second monotonic budget at the user's click, including Manager auth recovery, Fetch, browser HTTP decoding, and Worker processing. The main thread transfers sequential exclusive chunks of at most 64 KiB; the Worker has its own realm-local remaining deadline. A single action accepts at most 512 MiB of application bytes across all inputs and never retains the raw Body after parsing. Only one action may run in a drawer. New actions and lifecycle exits abort the reader, terminate the Worker, clear timers/controllers, discard stale generations, and release retained bytes/nodes/results.

Additional fixed analyzer limits include 100,000 JSON nodes at depth 128, 4 KiB search and SSE filter inputs, SSE line/record/current-buffer caps of 4/8/16 MiB, and 256/512-code-point event/data previews. A controlled cap returns exact bounded evidence and a stop reason; invalid UTF-8, parser/resource failure, or post-header content failure does not return approximate results. The frontend refreshes metadata after a post-header failure because no structured numeric error can be trusted once a response Body has started.

### Copy, download, and export

- Copy accepts only an already bounded UTF-8 string no larger than 2 MiB, with the byte gate repeated immediately before the Clipboard call. Preview copies label truncation and original counts. Copy failure is visible and does not count as success.
- Raw download is one selected Artifact streamed through the authenticated Manager content route into a direct browser Blob. It has no R4.9 120-second or 512 MiB analysis cap and does not use `Content-Length` as decoded progress. Filenames are fixed ASCII `cyder-{request_id}-{artifact-kind}.{json|txt|bin}` values. Object URLs and temporary anchors are revoked/removed on success and failure.
- Derived export requires a sensitive-data confirmation and contains exactly one bounded completed result in schema version 1, with its action parameters, capture/read/analysis evidence, limits, ranges, truncation and stop reason. It never embeds raw Artifact bodies and uses a fixed mode filename. Cancelling the confirmation creates neither a Blob nor a download.

Local and S3 are intentionally indistinguishable to the workbench: the same application bytes produce the same stage eligibility, analyzer result, copied text, schema-v1 export, and raw Blob bytes. The backend appears only as metadata evidence. All outputs remain sensitive because even bounded paths, values, snippets, SSE data, and derived differences can contain prompts, tool arguments, secrets, or Provider error details.

## Operator response and non-goals

- `FAILED / NOT_CREATED`: inspect the typed failure code and low-cardinality runtime status/logs. The proxy request is not retried or backfilled.
- `PARTIAL / PRESENT`: the saved prefix is final and readable; use its typed reason.
- `MISSING` or `CORRUPT`: restore only the exact managed object bytes from a trusted backup. Do not edit gzip objects in place.
- `DEGRADED`: fix permissions, policy, capacity, network, TLS, service health, or unknown namespace contents. Historical reads remain allowed when safe; new capture stays closed until recovery succeeds.

The Artifact service has no multi-member gzip, index, Range API, presigned URL, cross-backend copy, dual write, automatic fallback, cleanup command, retention/deletion product, response sanitizer, server-side diff/search/export, bundle, replay, or native MinIO runtime path. R4.9 browser analysis does not change that storage/API boundary.

The R10.2 business-schema cutover uses a new Artifact root or S3 prefix so the
new reconciler cannot classify old metadata or objects as current orphans. The
full stop, rebuild, verification, and rollback sequence is in the
[R10.2 operator cutover](r10.2-operator-cutover.md).

The surrounding Manager, outbound, deployment, and R9.7 acceptance boundaries
are summarized in [Security hardening and acceptance](security-hardening.md).
