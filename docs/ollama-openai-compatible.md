# Self-hosted Ollama through the OpenAI-Compatible Channel

Self-hosted Ollama deployments that expose an OpenAI-compatible API use Cyder's
ordinary `OPENAI_COMPATIBLE` Channel with a Provider Credential. For the hosted
service at `ollama.com`, see the [Ollama Cloud guide](ollama-cloud.md).

## Supported boundary

Cyder supports four downstream protocol families and four upstream wire
families: OpenAI, Responses, Anthropic, and Gemini. For this recipe the
code-owned OpenAI-Compatible Channel exposes fixed Chat Completions,
Embeddings, and compatible Rerank APIs. Ollama's native `/api/chat`,
`/api/embed`, `/api/generate`, `/api/tags`, NDJSON framing, and native error
semantics remain outside the gateway contract.

The relevant Ollama references are [OpenAI compatibility](https://docs.ollama.com/api/openai-compatibility),
[streaming](https://docs.ollama.com/api/streaming), [errors](https://docs.ollama.com/api/errors),
and [embeddings](https://docs.ollama.com/api/embed).

## Configure the Provider

1. Create a Provider with Channel type `OPENAI_COMPATIBLE`.
2. Set the Channel `base_url` to the exact OpenAI-compatible API root, normally
   `http://<ollama-host>:11434/v1`. Include any reverse-proxy prefix in this
   root. Cyder owns the operation paths; there is no path-override field or
   per-API enable switch.
3. Set `use_proxy` explicitly for this Channel configuration.
4. Add a non-empty ordinary Provider Credential. For a local Ollama deployment,
   `ollama-local` is a suitable placeholder. Cyder sends it as a Bearer value;
   the Ollama server may ignore it, but Cyder does not accept an empty
   credential or special no-auth credential type.
5. Create Models under the Provider. Use the public name callers send to Cyder,
   set `upstream_model_name` to the exact Ollama model/tag (for example
   `llama3.2` or `nomic-embed-text`), and choose `CONVERSATION` or `EMBEDDING` as
   appropriate. Do not configure Rerank unless the deployment really exposes a
   compatible rerank endpoint.
6. Add Request Patch variants only when needed. Variants are scoped to a
   request contract and optional Model; they cannot change the code-owned API
   path, authentication, or wire family.

The code-owned endpoints resolve from the API root, so the normal targets are
`http://host:11434/v1/chat/completions` and
`http://host:11434/v1/embeddings`. Do not use a complete operation URL as
`base_url`, and do not rely on Cyder to add `/v1`.

## Manual gateway smoke

This is an operator check, not an automated release gate. It must traverse a
Cyder downstream route. Set `CYDER_URL` to the server origin and
`CYDER_API_KEY` to an issued downstream API key. The gateway root is fixed at
`/ai`:

```bash
curl -sS "$CYDER_URL/ai/openai/v1/chat/completions" \
  -H "Authorization: Bearer $CYDER_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"model":"<chat-logical-model>","messages":[{"role":"user","content":"reply with smoke-ok"}],"stream":false}'
```

Check the streaming path with the same payload and `"stream":true`:

```bash
curl -N "$CYDER_URL/ai/openai/v1/chat/completions" \
  -H "Authorization: Bearer $CYDER_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"model":"<chat-logical-model>","messages":[{"role":"user","content":"reply with smoke-ok"}],"stream":true}'
```

For an embedding Model:

```bash
curl -sS "$CYDER_URL/ai/openai/v1/embeddings" \
  -H "Authorization: Bearer $CYDER_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"model":"<embedding-logical-model>","input":"smoke embedding"}'
```

In Manager Records, confirm the frozen Channel type is
`OPENAI_COMPATIBLE`, the selected API identity is correct, the upstream wire is
OpenAI, the configured upstream model name is present, and the Provider
Credential value is absent from logs and diagnostics.

## Troubleshooting

- A target missing `/v1` means the Channel `base_url` points at the server
  origin instead of the OpenAI-compatible API root.
- A doubled reverse-proxy prefix means the prefix is already present in the
  configured root or proxy routing; there is no operation-path override to
  compensate for it.
- An Embeddings rejection usually means the Model kind or upstream deployment
  does not support the code-owned Embeddings API.
- A credential failure means every Provider Credential is missing, empty,
  disabled, or unavailable. Add or enable a valid credential and rerun Provider
  Check.
- `/ai/ollama/*` and native `/api/*` paths are not Cyder routes. Use one of the
  four public downstream protocol families.
