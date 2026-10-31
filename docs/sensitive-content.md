# Sensitive content protection and reversible replacement

Each User can block or replace known credential formats and exact text before
Cyder sends a supported conversation to a Provider. Cyder restores complete
replacement markers in supported response fields using only mappings created
by that request. All API Keys beneath the User share the saved policy.

Open **Sensitive content** at `/app/account/sensitive-content`. The administrator
uses this same personal page for their own User. Defaults have all seven presets
disabled and no exact entries. There is no separate master switch: enabling at
least one rule activates protection. Changes take effect only after **Save**.

## Configure and preview

The page has presets, exact entries, and one Provider exclusion list. Each rule
chooses `BLOCK` or `REPLACE`; the editor initially selects `REPLACE`. Provider
exclusion applies to the actual stable Provider ID for every model. Renaming a
Provider keeps its exclusion; a new Provider with the same name has a new ID
and is included. Saved exclusions that are now invisible or deleted remain
removable without granting access to that Provider.

The choices use the same visible model directory as ordinary calls, including
a Provider visible through an allowed Logical target. Rebinding that Logical
from Provider A to B does not transfer A's exclusion to B. A retained A ID can
still be removed after it becomes invisible. Current renames, bindings or
wallet policy changes do not rewrite a historical protection summary or its
frozen wallet explanation. See [Model management](model-management.md).

Exact entries use case-sensitive literal substrings in decoded text. Cyder
does not trim, normalize Unicode, fold case, tokenize, or join separate fields.
There can be at most **100 entries, including disabled entries**. Original and
final target are each nonempty and at most **256 UTF-8 bytes**. Duplicate original
text is rejected even when one entry is disabled. A pure ASCII alphanumeric
original or custom target shorter than eight characters is rejected. Other
low-complexity text produces a warning and remains saveable: fewer than eight
Unicode scalars, all whitespace, at most two distinct characters, all letters,
or all digits. Validation also applies to disabled rules.

Use **Preview** with synthetic text and the current whole draft. It runs the
backend matching and restoration core without saving the policy, connecting to
a Provider, or creating a RequestRecord, usage, cost, or Artifact. A Provider ID
only simulates the exclusion decision; no ID means an included Provider.
Results distinguish `DISABLED`, `PROVIDER_EXCLUDED`, `UNMATCHED`, `REPLACED`, and
`BLOCKED`. Blocking is a successful preview result with no result text. Preview
can demonstrate matching, counts, and restoration ambiguity; it cannot predict
whether a real model will preserve a marker. New preview entry IDs are temporary
until the entry is saved.

Save submits the entire draft with `expected_revision`. A successful save
returns the committed revision; new requests obtaining a snapshot see it,
while already-frozen requests finish with their old policy. Existing entry IDs
remain stable. New entries receive server UUIDs; a deleted ID cannot be reused
to recreate an entry. A 409 conflict or uncertain write response causes a
read-back before another manual save. The browser does not automatically replay
the write; if read-back fails, saving pauses until the policy is reloaded.

Plaintext drafts and preview results remain only in the active page's memory.
Leaving the page, signing out, changing accounts, or invalidating the session
clears that state and ignores late responses. Closing the editor or preview
clears its temporary text. They are not persisted to Pinia storage,
localStorage, sessionStorage, or URLs. This lifecycle behavior is not a promise
of physical erasure from browser memory.

## Replacement choices and disclosure

`HASH` is available for presets and exact entries. It produces:

```text
prefix + lowercase_hex(SHA-256(original_UTF8_bytes))[0:N] + suffix
```

`N` is **8, 16, 24, 32, or 64**, default **16**. This is ordinary unsalted
SHA-256. It does not incorporate User, Key, request ID, time, or hit order.
The same original and settings produce the same marker across requests and
Keys, and across Users who choose the same settings. Predictable originals
can be guessed by hashing candidates; the digest is not encryption. The system
key that encrypts stored policies is unrelated to marker generation.

Exact entries default to `TEXT_HIDDEN_BY_CYDER_` and `_END`. Preset prefixes are
listed below and use the same suffix. When **both affixes are empty**, Cyder uses
the complete default pair. When either is nonempty, it uses **both submitted
values literally**, including an empty other side and any whitespace. Each
custom affix is at most 128 UTF-8 bytes, and the resulting marker must still fit
256 bytes. There is no separate pure-digest mode. Saved HASH entries include
their derived target; the server recomputes and validates it when reading.

`CUSTOM` is available only for exact entries. Supply the complete target;
there are no hash or affix fields. A target may already appear in the input or
be produced independently by the model. When this request created that mapping,
all occurrences of the complete target restore to the original: Cyder cannot
distinguish their origins. A target containing the original produces a warning
because that portion was not hidden. Replacement and restoration each run once,
without recursively rescanning generated text.

Cyder is the trusted plaintext boundary. It decrypts saved entries and retains
originals needed for the current request. The Provider receives the protected
supported fields, but excluded fields can still contain sensitive information.
Replacement can change a model's understanding, output, and token usage. This
feature does not judge malicious tool intent or detect arbitrary rewording,
encoding, translation, semantic secrets, or exfiltration through other carriers.

## Fixed preset catalog

Catalog version **1** adapts known-format recognition from a fixed Gitleaks MIT
baseline. Cyder does not use entropy checks, credential validity checks, external
scanners, or user-supplied regexes. Patterns change only through a software
release. Exact regexes, examples, attribution, and the license are in
[presets.rs](../crates/domain/src/sensitive_content/presets.rs) and
[GITLEAKS-LICENSE](../crates/domain/src/sensitive_content/GITLEAKS-LICENSE).

In this table, ASCII credential characters mean `[A-Za-z0-9_-]`; ASCII word
characters mean `[A-Za-z0-9_]`. These are bounded formats, not a promise to
recognize every token issued by a service.

| Rule ID | Recognized format | Default prefix |
| --- | --- | --- |
| `private_key` | Complete blocks with matching BEGIN/END labels: RSA, EC, DSA, PRIVATE KEY, ENCRYPTED PRIVATE KEY, OPENSSH PRIVATE KEY, PGP PRIVATE KEY BLOCK | `PRIVATE_KEY_HIDDEN_BY_CYDER_` |
| `openai_api_key` | Traditional `sk-` + 20 alphanumeric characters + `T3BlbkFJ` + 20 alphanumeric characters; `sk-proj-`, `sk-svcacct-`, or `sk-admin-` with 58 or 74 credential characters on each side of `T3BlbkFJ` | `OPENAI_API_KEY_HIDDEN_BY_CYDER_` |
| `anthropic_api_key` | `sk-ant-api03-` + 93 credential characters + `AA` | `ANTHROPIC_API_KEY_HIDDEN_BY_CYDER_` |
| `google_api_key` | `AIza` + 35 credential characters | `GOOGLE_API_KEY_HIDDEN_BY_CYDER_` |
| `github_token` | `ghp_` + 36 alphanumeric characters; `github_pat_` + 82 ASCII word characters | `GITHUB_TOKEN_HIDDEN_BY_CYDER_` |
| `gitlab_token` | `glpat-` + 20 credential characters | `GITLAB_TOKEN_HIDDEN_BY_CYDER_` |
| `aws_access_key_id` | Prefix `A3T` plus one uppercase/alphanumeric character, `AKIA`, `ASIA`, `ABIA`, or `ACCA`, followed by 16 characters from `[A-Z2-7]`; ASCII word boundaries | `AWS_ACCESS_KEY_ID_HIDDEN_BY_CYDER_` |

OpenAI, Anthropic, and Google formats require the source pattern's terminator:
backtick, quote, whitespace, semicolon, literal `\n`/`\r`, or end of text.
The delimiter is not replaced. AWS recognizes access IDs, not independent
Secret Access Keys. GitHub coverage is limited to the two listed formats.
Private-key originals may exceed 256 bytes; their generated targets cannot.

## Covered fields

Protection applies only to Conversation operations across OpenAI Chat,
Responses, Anthropic, and Gemini, including same-protocol paths and streaming.
Embedding, rerank, countTokens, and independent image generation/edit do not
load or scan a policy. Existing stateless Responses restrictions remain.
The whitelist applies to the final materialized upstream request and projected
downstream response. Existing protocol conversion still owns representation
changes and diagnostics for nonportable signatures; protection does not change
those transform contracts.

| Wire family | Request protection | Response restoration |
| --- | --- | --- |
| OpenAI Chat | Message content strings/text parts, plaintext `reasoning_content`/refusal; function arguments' JSON string values; tool/function results; tool descriptions | Choice message/delta content, plaintext reasoning/refusal, function arguments; separate choice/tool identities |
| Responses | `instructions`, input string/message text parts, function arguments, function-call output text or structured string values, plaintext reasoning summaries, function descriptions | Output text/refusal, reasoning summaries, function arguments, deltas, done events, item and completed snapshots |
| Anthropic | System text/blocks, message text, `tool_use.input` string values, tool-result text/blocks, tool descriptions | Content text, `tool_use.input`, text/input-JSON deltas; separate content blocks |
| Gemini | System instruction and part text, unsigned function-call arguments/function responses, executable code/code execution output, function descriptions | Corresponding candidate/part text, unsigned function values and code text; separate candidate/part identities |

Tool and structured-output schemas protect only recognized `title` and
`description` annotations. Schema structure and constraints, including property
names, `enum`, `const`, `default`, `examples`, `required`, and references, remain
unchanged. Protocol roles, model/tool names, call IDs, JSON object keys,
numbers, booleans, null, sampling controls, metadata, headers, URLs used as
protocol references, and unknown extension carriers are excluded. A business
JSON string value named `name` is covered; a protocol function name is not.
A URL inside ordinary covered text remains ordinary text.

Media, attachments, Base64, file references, encrypted content, signatures, and
their bound entire blocks/parts remain opaque. Anthropic thinking and redacted
thinking are excluded. Gemini thought parts and parts with `thoughtSignature`
are excluded as a whole, including function-call arguments. A signature that
arrives later requires bounded holding until the part's identity is known;
ambiguous identity fails processing rather than modifying signed content.
Cyder performs no OCR, transcription, remote file fetching, or recursive
decoding of arbitrary strings.

Protocol-encoded tool JSON is decoded normally and only string values are
processed. Native tool JSON preserves keys and non-string values; encoded JSON
also preserves their number lexemes. Tool-result text that is a complete JSON
object or array uses string-value handling; other results are ordinary text.
Invalid declared arguments are rejected while protection is enabled. For
explicit JSON output mode, Cyder restores string values and encodes inserted
text correctly; it does not rewrite keys or promise to maintain schema
`enum`/`const` semantics. Invalid model-produced JSON fails response processing.

Streaming uses stable semantic identities, not adjacent event order. Ordinary
text holds only a possible marker prefix, with correct UTF-8 boundaries.
Tool/declared-JSON strings preserve lexical state across events. Finishing a
block flushes its incomplete tail before its completion event. Responses done
and completed snapshots project from original content and do not double-count
logical restorations. Normal EOF follows the same finalization rules.

## Match and failure behavior

Cyder collects candidates across all supported fields before writing a result.
Any `BLOCK` hit takes precedence and rejects the whole request. For replacement,
containment keeps the larger interval; an identical interval favors an exact
entry, then the fixed preset order above. Crossing intervals with neither
containing the other fail as a rule conflict. Different originals used by this
request producing the same target fail as a replacement collision. Cyder does not invent random
markers or extend digests to fix a collision.

Only actually selected replacements create the current mapping. Configured
entries not used in this request are not restored. Restoration uses the
leftmost complete match, preferring the longest target at the same start.
Unknown, rewritten, translated, or truncated markers pass through unchanged.
Transport fragmentation is supported and does not itself count as truncation.
Maps and response states release on completion, disconnect, cancellation,
timeout, and shutdown; no historical or cross-request map lookup exists.

| Proxy reason | Result before response visibility |
| --- | --- |
| `SENSITIVE_CONTENT_BLOCKED` | 400, no dispatch |
| `SENSITIVE_CONTENT_RULE_CONFLICT` | 400, no dispatch |
| `SENSITIVE_CONTENT_REPLACEMENT_COLLISION` | 400, no dispatch |
| `SENSITIVE_CONTENT_LIMIT_EXCEEDED` | 400 for a fixed processing budget; a response restoration limit can occur after dispatch |
| `SENSITIVE_CONTENT_POLICY_UNAVAILABLE` | 503; a bad or unavailable policy is never treated as disabled |
| `SENSITIVE_CONTENT_BUSY` | 503 when immediate CPU capacity is unavailable |
| `SENSITIVE_CONTENT_PROCESSING_FAILED` | 500 for a local processing invariant/failure |

Invalid upstream JSON/structure uses the existing safe 502 response error;
invalid request arguments retain the existing 400 invalid-request contract.
The ordinary ingress body limit still returns 413. Once streaming is visible,
failures use that protocol's existing guarded error/terminal path; already sent
bytes cannot be recalled. Errors and ordinary logs do not include policy text,
targets, matched fragments, or arbitrary validation payloads.

## Fixed resource limits

These are implementation constants, with no YAML, environment, or UI controls.
Bytes are UTF-8 bytes; KiB and MiB use powers of 1024. Lower existing operator
transport limits still apply.

| Resource | Limit |
| --- | --- |
| Exact entries, including disabled | 100 per User; no separate aggregate entry-text quota |
| Exact original / final target | 256 bytes each; long preset originals allowed |
| Custom prefix / suffix | 128 bytes each; final target still 256 bytes |
| Candidate hits across a request | 65,536, including repeated, overlapping, and later-covered candidates |
| Distinct current mappings | 4,096; combined original + target bytes at most 8 MiB, deduplicated |
| Business JSON depth | 64 |
| Each tool's argument input/restored output | 1 MiB |
| Simultaneously active stream units | 1,024; completed units release capacity |
| Ordinary stream tail | At most 255 marker-prefix bytes per unit, plus at most 3 bytes of incomplete UTF-8 |
| Other protection stream buffering | Existing SSE buffer limit, including held signature/JSON events |
| Cached current Users | 256 |
| Compiled snapshot budget | 64 MiB, including retired snapshots still held by requests |
| Simultaneous blocking CPU jobs | 4 per AppState; immediate acquire, no waiting job queue |
| Preview input / each output text | 64 KiB / 1 MiB |
| Policy PUT / preview POST HTTP body | 1 MiB / 2 MiB; other personal/auth limits unchanged |
| Summary rule details / canonical payload | 107 / 64 KiB; included in Writer reservation |

Protection checks candidates, mappings, buffers, and expansion before allocation.
The final protected request includes outer JSON encoding in `max_body_size`;
restored non-stream output includes outer JSON encoding in the decoded response
limit. Streaming rechecks serialized line, event, frame count, and cumulative
downstream bytes, including escape expansion and terminal/EOF output.
Current default HTTP limits are 100 MiB request, 32/64 MiB raw/decoded finite
response, 4/8/16 MiB SSE line/event/buffer, and 64 MiB cumulative in each stream
direction. See [HTTP configuration](../server/src/config/http.rs).

Cache accounting includes owned plaintext capacity, automata, and controlled
indexes/containers; it is not process RSS. Idle LRU snapshots can be evicted.
Retired snapshots return their reservation only when the last reference drops.
Capacity held by in-flight requests causes an explicit unavailable result rather
than unbounded growth. Presets are compiled once; a warm cached disabled policy
does not compile/decrypt or run a matcher per request. Cancellation and draining
remain within the existing request-cleanup ownership and fixed 10-task supervisor.

## Storage, evidence, and charging

Historical migration 20 added the encrypted policy and request-summary tables;
21/22 later added roles/TOTP and rebuilt historical projections. Current startup
runs the31-step chain. Historical28/29 preserve encrypted policies but clear
their approved old request graph, including summary rows. Step30 preserves
Source29 summaries and policies; diagnostic-context retirement does not remove
the sensitive-content summary table. New summaries are hit-only;
normal restart does not clear them. Recovery requires the matching complete
DB/configuration/Secret/Artifact set, not a destructive downgrade. See the
[current procedure](database-refactor-phase3-upgrade.md).

Policy format 1 uses the existing XChaCha20-Poly1305 Secret envelope, with AAD
binding the User ID, logical revision, and payload format. The existing system
encryption-key rotation validates and re-encrypts every saved policy, including
disabled ones, in startup preparation. Revision and derived markers remain
stable. An undecryptable saved policy stops startup preparation. Missing policy
is a read-only revision-0 empty default; first save creates revision 1.
Snapshots exist only in AppState memory, without Redis plaintext or a refresh
worker. Commit/publication uncertainty invalidates the cached copy and requires
database rebuild. There are no new runtime config fields or Secret environment
variables. See [Deployment](deployment.md) for existing key rotation.

Artifact content remains actual application bytes at each reached stage:

| Stage | Content when protection runs |
| --- | --- |
| `DOWNSTREAM_REQUEST` | Original caller body |
| `UPSTREAM_REQUEST` | Final protected body actually sent, after Patch and shape validation |
| `UPSTREAM_RESPONSE` | Original upstream response before restoration |
| `DOWNSTREAM_RESPONSE` | Actual restored body, guarded error, or delivered stream prefix |

A pre-dispatch rejection has no fabricated upstream Artifact. Policy encryption
does **not** encrypt Artifact content: Local/S3 gzip remains compression.
Originals can be retained in downstream request/response Artifacts. Ordinary
Users receive the safe summary, without new Artifact-body access. Existing
administrator access and storage protections remain necessary; see
[Request payload Artifacts](request-payload-artifacts.md).

Usage and upstream outcome are observed before restoration. Rating and wallet
settlement use those actual facts, never token counts reconstructed from
restored text. Pre-dispatch blocking creates no upstream charge. If the upstream
succeeded but local restoration then fails, applicable upstream-success pricing
can still charge once; failure does not erase the real upstream fact or add a
second debit. Replacement can change upstream tokenization and therefore cost
relative to an unprotected request.

Both personal and administrator details expose the same immutable
`SensitiveContentSummaryV1` only when real hit candidates exist and an applicable
frozen policy was captured. Counts come from actual matching/replacement/restoration;
positive hits survive later cancellation, restoration failure or upstream failure.
Disabled/excluded/non-applicable requests and evaluated zero-hit requests persist
no summary. Null cannot prove whether protection was enabled, checked or executed.
The retained closed JSON enum does not imply every status is newly written.

A saved summary contains frozen User/Provider, policy/catalog revision, safe rule
IDs/actions and actual counts, never originals, target/marker text, affixes, restore
maps or arbitrary text. Removing a current rule does not change its historical ID.
Writer rejects zero-hit or fabricated summaries. Its digest and presence commit
atomically with the native V24 graph; the independent adjunct digest and
idempotency comparison bind its presence. Diagnostic context persistence is removed; retained request JSON and Artifact formats
are unchanged. Diagnostics use the selected consumer User's policy.

## API and verification

The browser-session-bound API is `GET`/`PUT /api/me/sensitive-content` and
`POST /api/me/sensitive-content/preview`. It rejects owner selectors and query
parameters and returns `Cache-Control: no-store`. Use the existing browser
boundary headers on writes, including `X-Cyder-Auth: 1`; API Keys cannot replace
a browser session. Full shapes and errors are in
[self account OpenAPI](openapi/self-account.openapi.yaml), with the shared
summary exposed by [Manager request records](openapi/manager-request-record.openapi.yaml).

Production-router verification uses synthetic text, real loopback upstreams,
SQLite, Local four-stage Artifacts, and persisted evidence. It includes all
**32** downstream × upstream × stream/non-stream cells, additional native tool,
declared-JSON and late-signature cases, wallet charging, and Manager diagnostics.
Dedicated PostgreSQL verification covers schema upgrade, CAS, rotation access,
and atomic request/financial/diagnostic/summary rollback and idempotency. Real
Chrome verifies configuration, preview, save uncertainty, mobile/i18n, historical
details, and account isolation.

Recorded development measurements are
[domain scan/restore](benchmarks/sensitive-content-domain-20261001.json) and
[protocol/stream projection](benchmarks/sensitive-content-transform-20261001.json).
They contain 17 + 42 cases, nine samples per case, hardware/compiler/profile,
p50/p95, allocation counts, cumulative requested bytes, peak request heap, and
retained heap after release. The host is a shared Ryzen 7950X development machine,
not dedicated benchmark hardware. These are component costs, not gateway SLOs.
Domain 100 MiB is text; transform 100 MiB includes the JSON wrapper but excludes
ingress parsing, transport, and policy compilation. Disabled-path throughput is
nominal because the input is skipped. Allocator-requested peak is not RSS.
All samples release request-owned measured heap; production-policy caching is
outside that per-request baseline.

Reproduce from the repository root using native commands:

```sh
cargo test --locked -p cyder-domain sensitive_content
cargo test --locked -p cyder-database --test sensitive_content_repository --test sensitive_content_migration
cargo test --locked -p cyder-api sensitive_content
cargo test --locked -p cyder-api --test sensitive_content_proxy
cargo test --locked -p cyder-transform sensitive_content
cargo bench --locked -p cyder-domain --bench sensitive_content
cargo bench --locked -p cyder-transform --bench sensitive_content
cargo test --locked --workspace
cargo run --locked -p cyder-transform --bin transform_quality_gate -- --quick
npm --prefix front test
npm --prefix front run i18n:check
npm --prefix front run security:check
npm --prefix front run build
cargo build --locked -p cyder-api
node front/tests/browser/sensitive-content-smoke.mjs
```

The dedicated PostgreSQL target additionally requires the existing
`CYDER_TEST_POSTGRES_URL` pointing to the local dedicated test database named
`cyder_sensitive_content_test`, then
`cargo test --locked -p cyder-database --test sensitive_content_postgres -- --ignored`.
An ignored external-environment test is not a successful verification. These
checks do not establish real-model marker retention, attack recall, unsupported
carrier protection, S3 behavior, or Artifact encryption.
