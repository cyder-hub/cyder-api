# Request Payload Artifacts

Cyder R4.5 stores complete request Body evidence in a managed Local Artifact root. It captures only two stages:

- `DOWNSTREAM_REQUEST`: application Body bytes after HTTP framing and before JSON parsing, once downstream API-key authentication succeeds
- `UPSTREAM_REQUEST`: the final materialized Body bytes shared with the actual upstream transport

Generation, Embedding, Rerank, and CountTokens operations attempt capture when they consume a Body. Models List is a local directory operation, reads no Body, and has no request Artifact. A stage that never forms has no placeholder row. A legal empty Body is still a complete zero-byte Artifact.

Artifact failure is evidence degradation, not an execution dependency. Admission, capacity, compression, file, timeout, reconciliation, or database failure never changes the existing proxy status or response body. Cyder does not retry, backfill, or sample an Artifact business write.

## Security boundary

Request bodies may contain prompts, tool arguments, Base64 or data-URL media, and application secrets. R4.5 deliberately preserves the complete bytes without field deletion, reserialization, or sanitization.

- Protect the data directory and filesystem backups as sensitive data.
- Artifact gzip is compression, not encryption.
- Complete Body bytes exist only in managed Local object files. They are not stored in RequestRecord, DiagnosticEvent, receipt, metrics, ordinary logs, localStorage, sessionStorage, or Pinia.
- The relational database stores only closed typed metadata, including sizes and integrity hashes.
- Authentication headers, cookies, query parameters, original URLs, downstream API keys, and Provider credentials are structurally outside both capture points.
- Ordinary Manager Session access can read the complete Body. R4.5 adds no RBAC, step-up, presigned URL, static-file route, or arbitrary object-key/path access.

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
```

`local_root: null` resolves once at startup to `<resolved data_dir>/artifacts`. An explicit value must be an absolute path. The Local adapter accepts only a safely managed root with its exact marker, directory layout, permissions, and same-filesystem staging/finalize contract. It fails closed for symlinks, substituted entries, dangerous paths, wrong types, unsafe permissions, or an unowned non-empty directory. Unknown content inside an otherwise owned root is preserved and marks runtime state degraded.

Validation bounds are:

| Setting | Contract |
| --- | --- |
| `max_body_size` | 1 MiB–512 MiB |
| `queue_capacity` | 1–65,536 |
| `worker_concurrency` | 1–32 |
| `max_buffered_plaintext_bytes` | At least `max_body_size` |
| completion and drain timeouts | 1–3,600 seconds |
| `orphan_grace_seconds` | 60–604,800 seconds |
| `reconcile_interval_seconds` | 60–3,600 seconds |
| `reconcile_batch_size` | 1–4,096 examined entries or rows per pass |
| `min_free_bytes` | Positive integer |
| `min_free_percent` | 1–50 |

Disk admission preserves the stricter result of `min_free_bytes` and `min_free_percent`. Item, plaintext-byte, and disk reservations are immediate and non-waiting. When capacity is unavailable, new capture receives a typed failure while the proxy request continues normally.

## Storage and lifecycle

A successful capture writes one deterministic standard gzip level 6 object. Cyder records SHA-256 for both the original application bytes and the physical gzip object. Staging uses create-new files and same-filesystem no-replace atomic finalize; an identical existing final object is idempotent, while different bytes at the same deterministic key are an object conflict.

The initial capture outcome is immutable:

- `COMPLETE`: the finalized object and all required metadata were produced
- `FAILED`: no complete object is claimed; `failure_code` explains the bounded failure class

The current object state is maintained separately:

- `PRESENT`: the object is available or has been exactly recovered
- `NOT_CREATED`: capture failed before a complete object existed
- `MISSING`: an expected object is absent
- `CORRUPT`: size, gzip CRC/decoded size, content hash, or object hash verification failed

The reconciler runs once at startup and then on the configured interval. It deletes an old staging orphan after the strict grace boundary. It deletes an old finalized orphan only after the database authoritatively confirms that no complete row owns it. Database uncertainty, unknown files, and symlinks are preserved. R4.5 does not delete valid owned Artifacts for retention or disk pressure.

## Manager API

The living API contract is [manager-request-record.openapi.yaml](openapi/manager-request-record.openapi.yaml).

- `GET /ai/manager/api/request-records/{request_id}/artifacts` returns zero to two typed entries, ordered DownstreamRequest then UpstreamRequest. It never returns object keys, paths, database IDs, or Body bytes.
- `GET /ai/manager/api/request-records/{request_id}/artifacts/{artifact_kind}/content` accepts only `downstream-request` or `upstream-request`.

Content reads reject query parameters and Range. Without an acceptable gzip preference, the API streams verified identity bytes. An explicit acceptable `gzip` or applicable wildcard can select the stored gzip representation; that transfer encoding is unrelated to the original request `Content-Encoding`. Originally encoded or opaque content is served as `application/octet-stream`.

Successful responses use `no-store`, `nosniff`, `Accept-Ranges: none`, `Vary: Accept-Encoding`, exact length, and an ASCII attachment filename derived only from the canonical Request ID and typed kind. Structured errors always use `{code:number,msg:string}` and never expose a file path, object key, database error, or raw I/O error.

The reader withholds the final chunk, up to 64 KiB, until all integrity checks pass. Corruption discovered before streaming returns 1306/409. If corruption is first discovered only at the end of an already-started 200 response, the withheld tail is discarded and that stream terminates incomplete; lifecycle state becomes `CORRUPT`, and later reads return 1306/409 before successful headers.

## Record Payload tab

The Record drawer opens Payload after Transform. Metadata is fetched only when the tab is selected; content is fetched only after an explicit View or Download action.

- Downstream and upstream panels have independent loading, error, retry, and cancellation state.
- Closing the drawer, changing Request ID, or unmounting cancels active metadata/content requests and clears local preview state.
- Identity JSON or text up to and including 2 MiB can be viewed. Valid JSON is pretty-printed and explicitly labelled as UI formatting; the stored bytes are unchanged.
- Invalid JSON with valid UTF-8 is shown as plain text. Non-UTF-8, binary, encoded, or larger content is not rendered inline.
- Full downloads use the authenticated Manager request path and a short-lived browser Blob URL. The bytes are not persisted in application state.

If an object becomes missing or corrupt between metadata and content access, the panel shows the typed error and refreshes metadata. Models List shows Payload as not applicable and performs no Artifact metadata request.

## Operational response

- `FAILED / NOT_CREATED`: inspect the typed failure code and low-cardinality Artifact runtime logs; fix capacity, permissions, or storage availability. The original proxy request is not retried or backfilled.
- `MISSING`: restore the exact managed object if a trusted backup exists. A successful verified read can return the lifecycle to `PRESENT`.
- `CORRUPT`: replace the object only with the exact original managed bytes from a trusted backup. Do not edit gzip files in place.
- degraded or low-disk admission: restore free space or correct the managed root, then restart if startup configuration changed. Valid existing objects are never automatically evicted.

R4.5 has no response Artifact, PARTIAL state, S3 backend, retention/deletion product, bundle/export, replay, or cross-request Payload search. Those require later explicit domain contracts and migrations.
