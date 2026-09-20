# R10.6 / R10.8 direct contract baseline

Checked 2026-09-20. Every payload in this directory is synthetic: no real
SiliconFlow account, CLIProxyAPI deployment, credential, model entitlement, or
network response was used. The fixtures freeze externally visible shapes for
adapter tests; they do not prove that an upstream account can run a particular
model.

## Primary sources

CLIProxyAPI is pinned only as evidence, never as a runtime version gate. Tag
`v7.2.146` resolves to commit
`d31b15916d15b550bbf388fd6da4a47d4d864109`.

| Source | Retrieved SHA-256 / observation |
| --- | --- |
| [`internal/api/server_routes.go`](https://github.com/router-for-me/CLIProxyAPI/blob/v7.2.146/internal/api/server_routes.go) | `55f70ef3088e1f8ab25e902d1c5e415156dde24801332ed9c5f3422d99ff41df`; `/v1/chat/completions`, `/v1/responses`, `/v1/messages`, `/v1/images/generations`, `/v1/images/edits`, and `/v1beta` Gemini routes are registered behind common auth |
| [`internal/access/config_access/provider.go`](https://github.com/router-for-me/CLIProxyAPI/blob/v7.2.146/internal/access/config_access/provider.go) | `6eedc3a049e9357f0dbcd3c8e5772828b7960783e889f7552a7fb16fde3fc933`; Bearer is the primary credential carrier; alternate accepted headers are not emitted by Cyder |
| [`sdk/api/handlers/openai/openai_images_handlers.go`](https://github.com/router-for-me/CLIProxyAPI/blob/v7.2.146/sdk/api/handlers/openai/openai_images_handlers.go) | `b55a0652fdeb60aa00b5eaad7ccb0804f8c9dfd6e2028bc0740a63c30be8fb27`; JSON/multipart edit carriers, partial/final SSE events, `image_generation_call`, and `response.tool_usage.image_gen` |

SiliconFlow pages were sampled on 2026-09-20:

- [Chat Completions](https://docs.siliconflow.cn/docs/api/chat-completions-post)
- [Messages](https://api-docs.siliconflow.cn/docs/api/messages-post)
- [Embeddings](https://api-docs.siliconflow.cn/docs/api/embeddings-post)
- [Rerank](https://docs.siliconflow.cn/docs/api/rerank-post)
- [Image generation](https://api-docs.siliconflow.cn/docs/api/images-generations-post)
- [Release notes](https://api-docs.siliconflow.cn/docs/release-notes/overview)

The public API root is `https://api.siliconflow.cn/v1`. Chat and Messages are
separate producer contracts. Embeddings and Rerank are text-only in Cyder even
where newer platform documentation advertises multimodal examples. Images use
the synchronous `/images/generations` response with `images[].url`; Cyder does
not download that URL. The release-note removal of `batch_size` is frozen as a
pre-dispatch rejection, not a date-dependent branch.

## Fixture inventory

| File | Synthetic contract fact |
| --- | --- |
| `cliproxyapi-chat-extension.json` | Native Chat unknown non-control extensions remain opaque while known usage is observed independently |
| `cliproxyapi-responses-image-tool.json` | Responses hosted image output and `tool_usage.image_gen` are distinct from main response token usage |
| `cliproxyapi-images-response.json` | Independent images final output accepts URL, data URL, and base64 carriers without fetching or converting them |
| `cliproxyapi-images-stream.sse` | Preview is non-final; only a valid completed event yields final images and final usage |
| `cliproxyapi-images-multipart.http` | Bounded multipart edit fields, repeated image parts, mask file, and opaque text extension |
| `siliconflow-chat-response.json` | Cache aliases agree with standard cached detail; reasoning is a detail of output, not an extra total |
| `siliconflow-chat-stream.sse` | Content/reasoning stream plus terminal usage-only chunk and `[DONE]` |
| `siliconflow-messages-response.json` | Native input/output/cache fields are captured without importing Chat alias rules |
| `siliconflow-embeddings-response.json` | Indexed vector output and explicit input usage |
| `siliconflow-rerank-response.json` | `meta.tokens.input_tokens` is usable; `billed_units` stays platform metadata |
| `siliconflow-images-response.json` | `images[].url` supplies actual result count; missing provider creation time is intentional |
| `usage-conflicts.json` | Missing, null, negative, fractional, overflow, alias conflict, component-over-total, and literal duplicate-key cases |
| `known-field-errors.json` | Known structural/type errors must not be hidden by extension preservation |

Content projection and usage observation are separate. A legal assistant body
does not prove trustworthy usage; malformed usage does not turn otherwise legal
content into invented zero usage. Likewise, a final image carrier proves an
actual result count but not image-token quantity, price, provider creation time,
or successful downstream delivery.

The action table in [`parameter-actions.md`](parameter-actions.md) is the
normative implementation input. Runtime support, persistence, and billing are
proved only by the later task-specific executable tests.
