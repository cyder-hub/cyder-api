# Direct request and observation matrix

`S` means the wire pairing has a representable candidate if its actual controls
are supported. `R` means the request must be refused before dispatch if no other
candidate can preserve it. The local planner still prefers legal same wire,
then the configured default, then remaining legal candidates. This table does
not promise every model entitlement or every parameter combination.

| Downstream → upstream | xAI Responses | xAI Chat | New API Chat | New API Responses | New API Messages | New API Gemini |
| --- | --- | --- | --- | --- | --- | --- |
| OpenAI Chat | S | S | S | S | S | S |
| Responses | S | R for total-output budget, hosted image tool or unmapped controls | R for total-output budget, hosted image tool or unmapped controls | S | R for unmapped controls | R for unmapped controls |
| Anthropic Messages | S when controls map | S when controls map | S when controls map | S when controls map | S | S when controls map |
| Gemini GenerateContent | S when controls map | S when controls map | S when controls map | S when controls map | S when controls map | S |

The `S` cells require request-specific assessment. A plain text request is a
candidate; an unmappable strict schema, tool or bounded output control turns the
cell into `R`. Known wrong types and conflicts reject regardless of wire. Legal
unknown native fields survive same-wire forwarding; unknown cross-wire controls
reject. Function arguments and JSON Schema properties are opaque business data.

| Operation / carrier | xAI | New API |
| --- | --- | --- |
| Independent image generation | JSON request, synchronous JSON result; `n` 1–10; reject `stream:true` | JSON request, JSON or native Images SSE; `n` 1–128 |
| Independent image edit | JSON `image` for one or `images` for 2–5 ordered URL objects, including local Data URLs; no mask | JSON or multipart, mask and up to 32 reference images within existing resource cap; JSON or native Images SSE |
| Responses image tool | Local default binding and ACL required; outbound `type`/`action` only, explicit `model` rejected | Existing default or explicit same-Provider binding, frozen outbound model rewrite |
| Native conversation image | No extra claim beyond Responses tool | Gemini ordinary/SSE image output; Chat ordinary response image output only; Messages output and Chat streaming output rejected |
| Text Embedding / Rerank | Outside scope | Text-only, no CountTokens; missing token count remains unknown |

Both channels reject server-hosted search, code, MCP and remote file tools;
stateful/deferred/background controls and file IDs; and unsupported remote task
submission/polling. A top-level control, a tool declaration or a protocol-defined
reference is checked; values nested in function arguments or user JSON Schema
are not interpreted as gateway controls. Source request and post-Patch request
both pass these gates. Accepted requests dispatch at most once; pre-dispatch
rejection dispatches zero times.

Usage is read from the selected API's raw response, not transformed downstream
JSON. Reported money (`cost`, `cost_in_usd_ticks`, `cost_in_nano_usd`, quota or
balance) is neither a Usage meter nor an input to internal Rate Cards, CostFacts
or Credit. An actual final image count is observed from valid final results;
request `n`, previews, and progress are not production. Unknown pixels, quality,
tokens or containment remain unknown.
