# Management operation result records

Management records describe one completed selected action, separately from request/financial evidence and the business transaction. The append-only `operation_audit` has eight columns: `id`, `occurred_at`, `actor_user_id`, `operation_kind`, `result`, `target_kind`, nullable `target_id`, and `detail_json`.

## Results and captured facts

After the actual business result, the application captures the verified actor, target, result time and typed content, then attempts one independent insert. Construction/storage failure emits a safe warning and leaves the real response intact. Authorization, reauthentication, financial atomicity, idempotency and cache publication remain owned by the business service. Audit adds no admission, transaction attachment, Secret/Artifact release barrier, retry queue or worker.

Selected actions cover Provider/credential, physical/Logical Model, Request Patch, prices/calendars/adjustments/FX, management User/security/Group/Key/wallet/plan and selected settings. The only recorded reads are authorized Provider-credential and management User-Key secret release: success means the server released the Secret, without proving client receipt. Personal self-service, generation, diagnostics/discovery/preview, Artifact reads, automatic debit/replenishment, ordinary reads and entrance auth/permission/parse rejection create no management record.

Results are `SUCCESS`, `PARTIAL`, `FAILED`, `UNKNOWN`. Unchanged ordinary mutations create no record. A batch records every item's `APPLIED`, `NOOP`, `FAILED` or `UNKNOWN` under `outcome.kind`. All NOOP is success with no modifications; known completions mixed with failures are partial; all failures are failed; any unknown makes the whole result unknown while retaining independently known items. A confirmed commit followed by publication/result-read failure retains its applied facts and typed post-commit failure. UNKNOWN has no reserved `known_changes` field.

`detail_json` wraps the closed typed `content` without a format-version discriminator. It saves selected actual before/after fields, set differences, lifecycle/Secret actions, exact business version IDs and financial references. It never copies passwords, credentials, TOTP/recovery material, request/response bodies, arbitrary headers/URLs, free-form errors, monetary amounts or private financial notes. A positive `PLAN_GRANT` has a required actual transaction ID; a zero-delta manual adjustment may have no transaction. Financial replay creates no duplicate audit result.

## Read permissions and associations

Admin and manager use read-only `GET /api/admin/operation-records`, `/options` and `/{id}`. Current fixed business permissions filter before count, pagination, options or detail loading. Ordinary Users cannot enter. Missing and forbidden detail IDs both produce 404. Only immutable actor User ID is saved; the actor's later role or enabled state does not invalidate the record. An optional actor name is explicitly a current minimal label.

Filters include half-open result time, actor, operation, result, target category and encoded target. A target matches the root or an explicit batch item's category/ID, never a version ID, owner ID or financial number. The default path does not search JSON. Explicit target filtering evaluates JSON only for permission/scalar-filtered `MODEL_IMPORT` and `MODEL_BATCH_UPDATE` candidates; paged result/batch summary projections retain their bounded JSON contract. This does not permit financial-history JSON scans.

The list returns bounded headers/summaries rather than full content or unrelated configuration. Default page size is 50, maximum 100. The opaque cursor orders `(occurred_at DESC,id DESC)`; total/options use the same authorized set before the cursor. Actor/target options each cap at 100 with explicit truncation. Every response owns one database snapshot; PostgreSQL uses read-only repeatable read.

Details validate operation, target, result and typed content. Associations resolve exact saved versions and expected roots/scenes, never substitute the current version, and keep unavailable type/ID when a target is gone. Manager membership records may use the minimal User selector label without a User-detail link. Admin can read the old diagnostic-setting audit target label and saved references. The retired settings target has no navigation link. Financial references require the matching receipt/cycle/fact, User and applicable transaction source.

Links use fixed current routes and reader permissions. Provider links use `/app/admin/provider/{id}`; credential/Patch associations locate `#credentials`/`#request-patch`. Saved JSON provides no arbitrary URL. Current labels are distinguished from historical facts. Account switch cancels and clears filters, choices, lists and details; late responses cannot refill another identity. Active filters remain identifiable even when current options are empty.

See [OpenAPI](openapi/manager-operation-audit.openapi.yaml) and [fixed permissions](user-foundation.md).

## Ownership and verification

Pure result contracts live in `crates/domain/src/operation_audit/records`, independent writes/snapshot reads in `crates/database/src/operation_audit`, and actual capture in `server/src/service/operation_audit` plus the selected business owners. Current database contracts and `management_http` cover transactional independence, permissions, exact associations and pagination; the native browser suite covers desktop/mobile results, fault/retry and account switching. Use the [current verification targets](backend-architecture.md#verification). Ignored or zero-selected cases do not pass. Million-scale datasets are `SKIPPED_NOT_REQUIRED`.
