# Personal connection examples

Every enabled admin, manager and user can open **Connect** beside a complete
call name in `/app/account/models`. The dialog reads
`GET /api/me/models/connection?name=...` for that exact physical, suffix or Logical
name. It uses the current session, immutable Catalog and trusted Group lease;
missing, disabled and unauthorized names share a safe 404. No Key, Secret or
upstream probe is involved. The API is documented in the
[self account contract](openapi/self-account.openapi.yaml).

The returned cells describe static configuration/access at the returned time.
Each shape declares ordinary and streaming support independently. The example
does not prove a Key is valid, a wallet is sufficient, admission will succeed,
or an upstream is reachable. Actual body planning and execution recheck those
conditions. A Logical grant does not independently authorize physical direct calls,
other names or hosted-image tools. See [model access](user-console.md#model-access).

## Public roots and modes

All roots use the browser's current HTTP(S) origin. cURL uses unversioned
paths. OpenAI SDKs append their operation directly to `/ai/openai`; Anthropic
SDKs append `/v1` once to `/ai/anthropic`; Gemini uses `v1beta` exactly once. Responses shares the OpenAI root. The aggregate
`/ai/responses` remains available, but there is no `/ai/responses/*` root.

| Protocol / operation | Example endpoint | Modes |
| --- | --- | --- |
| OpenAI Chat | `/ai/openai/chat/completions` | Ordinary / streaming |
| Responses | `/ai/openai/responses` | Ordinary / streaming |
| Anthropic Messages | `/ai/anthropic/messages` | Ordinary / streaming |
| Gemini Conversation | `/ai/gemini/models/{encoded-name}:generateContent`, `:streamGenerateContent` | Ordinary / streaming |
| OpenAI Embedding / Rerank | `/ai/openai/embeddings`, `/ai/openai/rerank` | Ordinary |
| OpenAI Images generation / edit | `/ai/openai/images/generations`, `/ai/openai/images/edits` | Declared ordinary / streaming |
| Gemini CountTokens | `/ai/gemini/models/{encoded-name}:countTokens` | Ordinary |

Availability comes from the selected cell, rather than a Provider brand.
Independent Images-to-Gemini bridging is synchronous. Native Gemini image
output uses its separate Conversation shape and requires explicit configured
image-output capability. It is not a hosted-tool grant. The generated
[protocol matrix](protocol-compatibility.md) owns the full public route contract.

## Generated text and credentials

The pure frontend generator emits cURL, Python and TypeScript code plus exact
installation/run instructions. It accepts a cell, full name, origin and mode,
and always writes `YOUR_API_KEY`. Replace that placeholder locally with an
issued Key. Copying or changing languages makes no inference request. Use a
POSIX shell for cURL, save Python as `example.py`, or save TypeScript as
`example.mts` and use the displayed NodeNext compilation command. Image edit
requires a local PNG named `input.png`.

JSON, shell and source strings are encoded separately. Gemini encodes the
entire public name as one resource component before adding `models/`; slashes,
dots, percent signs, quotes, command-like text and Unicode remain data. C0/C1
control characters, including CR/LF, TAB and NUL, are rejected by both the API
and generator. They are never normalized into a different model identity.

The dialog clears drafts on close, account/role verification, directory
changes and observed access revision changes. Visible dialogs recheck every
60 seconds; hidden tabs pause reads and hide code. A changed target/access/cell
requires an explicit re-read. Generation fences reject late reads and clipboard
feedback. Text already accepted by the browser clipboard cannot be revoked.

## Locked SDKs and acceptance scope

| Protocol | Python pin | TypeScript pin |
| --- | --- | --- |
| OpenAI including Responses/Embedding/Images | `openai==3.23.0` | `openai@7.27.0` |
| Anthropic | `anthropic==1.11.0` | `@anthropic-ai/sdk@0.131.0` |
| Gemini | `google-genai==2.27.0` | `@google/genai@2.25.0` |
| Rerank | Standard-library `urllib` | Node `fetch` |

TypeScript uses `typescript@6.0.2` and `@types/node@24.10.0`. These are isolated
verification dependencies, outside the frontend product package. Official
references and the documentation/registry check date are recorded in the
[console guide](user-console.md). These pins describe tested versions, not a
claim about the latest releases.

From the repository root, prepare and run the separate gates:

```sh
node scripts/connection-examples/setup.mjs
node scripts/connection-examples/check-syntax.mjs
node scripts/connection-examples/check.mjs
```

The syntax gate parses shell/Python and compiles TypeScript against actual SDK
types: 17 selections × five legal names × three languages, 255 examples and
zero generated requests. The execution gate imports the production generator,
saves its original text, and executes it against a loopback mock with a
synthetic Key and PNG. It checks exact URL/header/body/multipart identity,
decoded embedding output, incremental stream output before termination and
retention through trailing usage. The matrix executes 255 positive examples,
14 SDK streams missing their terminal signal and nine HTTP 429 cases;
278 actual requests, each exactly once. Another 119 control-character inputs
are rejected before generation/request.

SDK streams detect missing terminal signals and close their response; cURL
prints unbuffered frames and checks HTTP/transport failure and EOF. The cURL
gate does not claim semantic truncated-stream detection. Generated clients
disable automatic SDK retries. A user manually making another inference may
incur another charge.

The gates retain original/executed source, installation/run instructions,
stdout/stderr, captured requests and results beneath the ignored
`.tmp/connection-examples/generated` directory during a run. The retained
[verification summary](../docs/reports/connection-examples.json) records the
latest completed syntax and execution results and whether raw artifacts remain.
Generated files and the isolated `.venv`/`node_modules` directories may be
removed after verification; reinstall the dependencies above before another run.
Verification used
cURL 7.88.1, Python 3.15.2 and Node 26.13.1 on Linux. This establishes the tested
SDK/mock wire contract; real Provider behavior, credentials, paid-service
reachability, deployment and platform-specific shells remain outside that proof.
