# Request and Response Payload Artifacts

Cyder R4.7 stores complete application-Body evidence and readable atomic stream prefixes in one managed Local Artifact root. Artifact schema v3 has four canonical stages:

1. `DOWNSTREAM_REQUEST`: exact application bytes collected after downstream API-key authentication and before protocol parsing.
2. `UPSTREAM_REQUEST`: final serialized bytes passed to the selected upstream transport after Transform, Request Patch, and validation.
3. `UPSTREAM_RESPONSE`: for finite responses, complete upstream application bytes after Content-Encoding decoding and integrity/limit validation; for actual SSE, the exact accepted raw SSE records and normal-EOF tail received from the selected upstream.
4. `DOWNSTREAM_RESPONSE`: for finite responses, final application bytes materialized by the gateway; for actual SSE, the exact serialized events produced after Transform and hard-limit admission and before guarded delivery.

Generation, Embedding, Rerank, and CountTokens attempt the stages they reach. A legal zero-length finite Body is COMPLETE. A stage that never forms has no placeholder row. Models List creates no Artifact because it is a local authenticated GET operation, but its actual response mode and downstream status are still recorded.

Response capture follows the actual response shape, not the request `stream` intent. A finite success or finite error uses the R4.6 complete-body path. Actual SSE atomically registers both response handles with `actual_response_mode=STREAMING` and the HTTP status before the worker is released. Normal protocol completion forms `COMPLETE`; interruption can preserve a finalized `PARTIAL` prefix with one typed reason; storage failure forms `FAILED`. `DownstreamResponse` proves only what the gateway produced, not what a client fully received or consumed. Transform may split or merge events, so the two response Artifacts are not an event-by-event mapping and are not a network capture.

For Provider non-2xx responses, `UpstreamResponse` can retain the complete decoded Body for Manager evidence while the caller continues to receive only the existing bounded Provider disclosure. A no-wait shared plaintext reservation prevents that evidence path from bypassing the Artifact memory budget. Admission failure degrades the relevant manifest without changing the Provider status, downstream envelope, or disclosure boundary.

Artifact failure is evidence degradation, not an execution dependency. Admission, capacity, read/decode, compression, file, timeout, reconciliation, or database failure never changes the already-selected proxy response. Cyder does not retry, backfill, or sample an Artifact business write.

## Security boundary

Captured bodies can contain prompts, tool arguments, Base64 or data-URL media, application secrets, generated content, and complete Provider error details. R4.7 deliberately preserves the application bytes without field deletion, reserialization, or sanitization.

- Protect the data directory, filesystem backups, and Manager session as sensitive data.
- Artifact gzip is compression, not encryption or sanitization.
- Complete Body bytes exist only in managed Local object files. They are not stored in RequestRecord, DiagnosticEvent, receipt, metrics, ordinary logs, localStorage, sessionStorage, or Pinia.
- The relational database stores only closed typed metadata, including sizes and integrity hashes.
- Authentication headers, cookies, query parameters, original URLs, downstream API keys, Provider credentials, and upstream response headers are structurally outside all four capture points.
- Ordinary logs may retain status, size, actual mode, and low-cardinality failure classes. They must not contain Body bytes, request/response Body hashes, Artifact hashes, or object locators.
- Ordinary Manager Session access can read COMPLETE bodies and PARTIAL prefixes. R4.7 adds no RBAC, step-up, presigned URL, static-file route, or arbitrary object-key/path access.

## Startup configuration

`request_artifact` is startup-only and YAML-only. Put it in the resolved base `config.yaml` and restart the server. No `CYDER_REQUEST_ARTIFACT_*` environment variables are supported.

```yaml
max_body_size: 104857600
request_artifact:
  local_root: null
  queue_capacity: 256
  worker_concurrency: 2
  max_buffered_plaintext_bytes: 536870912
  completion_timeout_seconds: 120
  shutdown_drain_timeout_seconds: 120
  orphan_grace_seconds: 3600
  reconcile_interval_seconds: 300
  reconcile_batch_size: 128
  min_free_bytes: 1073741824
  min_free_percent: 5
proxy_request:
  non_stream_response:
    raw_body_limit_bytes: 33554432
    decoded_body_limit_bytes: 67108864
  sse_response:
    line_limit_bytes: 4194304
    event_limit_bytes: 8388608
    buffer_limit_bytes: 16777216
    frame_count_limit: 1000000
    upstream_body_limit_bytes: 67108864
    downstream_body_limit_bytes: 67108864
```

`local_root: null` resolves once at startup to `<resolved data_dir>/artifacts`. An explicit value must be an absolute path. The Local adapter accepts only a safely managed root with its exact marker, directory layout, permissions, and same-filesystem staging/finalize contract. It fails closed for symlinks, substituted entries, dangerous paths, wrong types, unsafe permissions, or an unowned non-empty directory. Unknown content inside an otherwise owned root is preserved and marks runtime state degraded.

Validation bounds are:

| Setting | Contract |
| --- | --- |
| `max_body_size` | 1 MiB–512 MiB |
| `proxy_request.non_stream_response.decoded_body_limit_bytes` | 1 MiB–512 MiB |
| `proxy_request.sse_response.upstream_body_limit_bytes` | 1 MiB–512 MiB and at least `event_limit_bytes` |
| `proxy_request.sse_response.downstream_body_limit_bytes` | 1 MiB–512 MiB |
| `queue_capacity` | 1–65,536 |
| `worker_concurrency` | 1–32 |
| `max_buffered_plaintext_bytes` | At least `max(max_body_size, proxy_request.non_stream_response.decoded_body_limit_bytes)` |
| completion and drain timeouts | 1–3,600 seconds |
| `orphan_grace_seconds` | 60–604,800 seconds |
| `reconcile_interval_seconds` | 60–3,600 seconds |
| `reconcile_batch_size` | 1–4,096 examined entries or rows per pass |
| `min_free_bytes` | Positive integer |
| `min_free_percent` | 1–50 |

Disk admission preserves the stricter result of `min_free_bytes` and `min_free_percent`. Item, plaintext-byte, and disk reservations are immediate and non-waiting. Finite response capture can reserve up to the decoded hard limit before reading an unknown-length or gzip Body, then shrink and transfer that reservation into the same Writer. Streaming response batches use the same queue, plaintext budget and blocking workers, plus incrementally grown disk leases; an idle stream owns staging state but does not pin a worker. R4.7 does not add a response-specific queue, budget, worker pool, or priority.

## Storage and lifecycle

A successful finite or streaming capture writes one deterministic standard gzip level 6 object. Incremental writes move one encoder and hash state across short ordered jobs and finalize exactly one ordinary single-member `.body.gz`; there is no member split, index, segment file, sidecar, or Range contract. Cyder records SHA-256 for both the application bytes or retained prefix and the physical gzip object. Staging uses create-new files and same-filesystem no-replace atomic finalize; an identical existing final object is idempotent, while different bytes at the same deterministic key are an object conflict. Response Artifact `content_encoding` is always `IDENTITY` because the captured bytes are application content after transport decoding.

The initial capture outcome is immutable:

- `COMPLETE`: the finalized object and all required metadata were produced.
- `PARTIAL`: one finalized, readable atomic prefix was produced; `partial_reason` is exactly one of `EXECUTION_INTERRUPTED`, `CLIENT_CANCELLED`, `TIMEOUT`, `BODY_LIMIT_EXCEEDED`, `CAPTURE_CAPACITY_EXHAUSTED`, `CAPTURE_STORAGE_INTERRUPTED`, or `SHUTDOWN_INTERRUPTED`.
- `FAILED`: no readable finalized object is claimed; `failure_code` explains the bounded failure class.

The current object state is maintained separately:

- `PRESENT`: the object is available or has been exactly recovered.
- `NOT_CREATED`: capture failed before a complete object existed.
- `MISSING`: an expected object is absent.
- `CORRUPT`: size, gzip CRC/decoded size, content hash, or object hash verification failed.

Only COMPLETE/PARTIAL may be `PRESENT`, `MISSING`, or `CORRUPT`; FAILED is `NOT_CREATED`. COMPLETE has neither reason nor failure code, PARTIAL has exactly one reason and no failure code, and FAILED has exactly one failure code and no partial reason. `BODY_READ_FAILED`, `BODY_DECODE_FAILED`, `BODY_LIMIT_EXCEEDED`, and `BODY_BUILD_FAILED` distinguish finite response formation failures. A complete finite Body followed by admission or storage failure can retain its exact original size; read, decode, limit, or build failures do not claim a complete size. Streaming capture degradation retains only fully admitted upstream raw records or downstream serialized events; an abnormal unterminated upstream tail is discarded.

The reconciler runs once at startup and then on the configured interval. It deletes an old staging orphan after the strict grace boundary. It deletes an old finalized orphan only after the database authoritatively confirms that no readable row owns it. Database uncertainty, unknown files, and symlinks are preserved. R4.7 does not delete valid owned Artifacts for retention or disk pressure.

## Manager API

The living API contract is [manager-request-record.openapi.yaml](openapi/manager-request-record.openapi.yaml).

- `GET /ai/manager/api/request-records/{request_id}/artifacts` returns schema version 3, actual response mode/status, and zero to four typed entries in canonical stage order. It never returns object keys, paths, database IDs, or Body bytes.
- `GET /ai/manager/api/request-records/{request_id}/artifacts/{artifact_kind}/content` accepts `downstream-request`, `upstream-request`, `upstream-response`, or `downstream-response`.

Content reads classify the manifest before storage negotiation:

1. COMPLETE or PARTIAL continues to gzip negotiation and the verified stored-object reader.
2. FAILED returns `1304/409`.
3. A missing response manifest for actual STREAMING, or a missing DownstreamResponse for a formed non-ModelsList actual NON_STREAMING response, returns `1311/503` and a payload-free degraded event.
4. Other stages that did not form return `1303/404`.
5. `1309/503` is reserved for storage unavailability after a readable manifest is found.

Content reads reject query parameters and Range. The stored gzip is the only HTTP representation: an absent `Accept-Encoding`, explicit `gzip;q>0`, or an applicable wildcard is accepted; explicit gzip rejection, identity-only, or another coding without an applicable wildcard returns `1307/406`. `Content-Encoding: gzip` is an HTTP content-coding and never replays captured source encoding. Browsers and ordinary gzip-aware clients expose the decoded application bytes. Opaque content is served as `application/octet-stream`.

Successful responses use `no-store`, `nosniff`, exact stored-object `Content-Length`, `Content-Encoding: gzip`, and an ASCII attachment filename derived only from the canonical Request ID and typed kind. They do not emit `Vary` or `Accept-Ranges`. Browser APIs may retain the wire Content-Length header while exposing decoded bytes; consumers must use database `original_size_bytes` for application-size decisions. Structured errors always use `{code:number,msg:string}` and never expose a file path, object key, database error, or raw I/O error.

The public stored-object reader withholds the final chunk, up to 64 KiB, until stored size and object SHA-256 pass. Corruption discovered before streaming returns 1306/409. If corruption is first discovered only at the end of an already-started 200 response, the withheld tail is discarded and that stream terminates incomplete; lifecycle state becomes `CORRUPT`, and later reads return 1306/409 before successful headers. Internal identity verification remains available for integrity and tests; it is not a second Manager representation.

## Record Payload tab

The Record drawer opens Payload after Transform. Metadata is fetched only when the tab is selected; content is fetched only after an explicit View or Download action. Models List shows a distinct not-applicable state and performs no Artifact request.

- The UI fixes the four canonical stages into request and response comparison groups on desktop and mobile.
- Actual response mode and final downstream HTTP status are visible without loading content.
- A pair shows content-hash equal/different only when both initial captures are COMPLETE and both metadata hashes exist. Comparison never fetches Body bytes; PARTIAL prefixes are intentionally not compared.
- An existing COMPLETE/PARTIAL/FAILED manifest always wins over an inferred empty state. A missing response stage that contradicts actual STREAMING or formed finite response facts is Evidence inconsistency; other absent stages are ordinary not-formed states.
- All four panels have independent loading, error, retry, explicit cancel, and content-generation guards.
- Closing the drawer, changing Request ID, or unmounting cancels active metadata/content requests and clears local preview state.
- COMPLETE/PARTIAL Identity JSON or text whose metadata `original_size_bytes` is up to and including 2 MiB can be viewed. Valid JSON is pretty-printed and explicitly labelled as UI formatting; the stored bytes are unchanged. PARTIAL is always labelled as a saved prefix with its typed reason.
- Invalid JSON with valid UTF-8 is shown as plain text. Non-UTF-8, binary, encoded, or larger content is not rendered inline.
- Full downloads use the authenticated Manager request path and a short-lived browser Blob URL. Browser HTTP decoding supplies original application bytes; the UI performs no gzip decompression and ignores wire `Content-Length` for preview eligibility. Bytes are not persisted in application state.

If an object becomes missing or corrupt between metadata and content access, the panel shows the typed error and refreshes metadata. One stage's action or failure does not cancel, overwrite, or retain another stage's content.

## Operational response

- `FAILED / NOT_CREATED`: inspect the typed failure code and low-cardinality Artifact runtime logs; fix capacity, permissions, response limits, or storage availability. The original proxy request is not retried or backfilled.
- `PARTIAL / PRESENT`: the saved prefix is valid and readable. Use its typed reason to distinguish execution interruption, cancellation, timeout, body limit, capture capacity/storage degradation, or shutdown; absence of later bytes is final and is not backfilled.
- `MISSING`: restore the exact managed object if a trusted backup exists. A successful verified read can return the lifecycle to `PRESENT`.
- `CORRUPT`: replace the object only with the exact original managed bytes from a trusted backup. Do not edit gzip files in place.
- `ARTIFACT_EVIDENCE_INCONSISTENT`: investigate gateway diagnostics and persistence health. Actual STREAMING requires both response manifests; a formed finite DownstreamResponse requires one COMPLETE or FAILED manifest.
- degraded or low-disk admission: restore free space or correct the managed root, then restart if startup configuration changed. Valid existing objects are never automatically evicted.

R4.7 has no multi-member gzip, member/segment index, Range or segmented-read API, server-side stream event timeline/filter, S3 backend, retention/deletion product, response sanitizer or capture policy, structured diff/search/export, bundle, or replay. A future R4.9 event analysis must parse the existing standard gzip Artifact on demand and freeze its own resource and UI contract; it must not reinterpret R4.7 as having persisted an index.
