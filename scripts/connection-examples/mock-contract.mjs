import assert from "node:assert/strict";

export const KEY = "synthetic-connection-example-key";
export const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/uWQAAAAASUVORK5CYII=", "base64");
export const TEXT = "controlled completion";
const pathFor = { "OPENAI:CONVERSATION": "/chat/completions", "RESPONSES:CONVERSATION": "/responses", "ANTHROPIC:CONVERSATION": "/messages", "OPENAI:EMBEDDING": "/embeddings", "OPENAI:RERANK": "/rerank", "OPENAI:IMAGE_GENERATION": "/images/generations", "OPENAI:IMAGE_EDIT": "/images/edits" };
const prompt = "Say hello in one short sentence.";

function multipart(body, type) {
  const boundary = /boundary=(?:"([^"]+)"|([^;]+))/i.exec(type); assert.ok(boundary);
  const marker = Buffer.from("--" + (boundary[1] ?? boundary[2])); const result = new Map();
  let position = body.indexOf(marker);
  while (position !== -1) {
    position += marker.length;
    if (body.subarray(position, position+2).equals(Buffer.from("--"))) break;
    assert.equal(body.subarray(position, position+2).toString(), "\r\n"); position += 2;
    const endHeaders = body.indexOf(Buffer.from("\r\n\r\n"), position); assert.ok(endHeaders !== -1);
    const headers = body.subarray(position, endHeaders).toString("utf8"), next = body.indexOf(marker, endHeaders+4); assert.ok(next !== -1);
    const name = /\bname="([^"]+)"/.exec(headers)?.[1]; assert.ok(name); assert.equal(result.has(name), false);
    result.set(name, { headers, value: body.subarray(endHeaders+4, next-2) }); position = next;
  }
  return result;
}

export function validateRequest(request, body, job) {
  const { cell, name, mode } = job.input;
  assert.equal(request.method, "POST");
  const url = new URL(request.url, "http://127.0.0.1");
  let path;
  if (cell.protocol === "GEMINI") {
    const operation = cell.operation === "COUNT_TOKENS" ? "countTokens" : mode.stream ? "streamGenerateContent" : "generateContent";
    const prefix = cell.root_path + (job.language === "curl" ? "" : "/v1beta") + "/models/";
    assert.ok(url.pathname.startsWith(prefix), "Gemini root and single SDK version");
    assert.ok(url.pathname.endsWith(":"+operation));
    assert.equal(decodeURIComponent(url.pathname.slice(prefix.length, -(operation.length+1))), name, "full model resource survives SDK encoding");
    path = url.pathname;
    assert.equal(request.headers["x-goog-api-key"], KEY);
    assert.equal(url.searchParams.has("key"), false);
    assert.equal(url.searchParams.get("alt"), mode.stream ? "sse" : null);
  } else {
    path = cell.root_path + (cell.protocol === "ANTHROPIC" && job.language !== "curl" ? "/v1" : "") + pathFor[`${cell.protocol}:${cell.operation}`];
    assert.equal(url.pathname, path, "fixed root/resource and no duplicate version");
    assert.equal(url.search, "");
    if (cell.protocol === "ANTHROPIC") { assert.equal(request.headers["x-api-key"], KEY); assert.equal(request.headers["anthropic-version"], "2023-06-01"); }
    else assert.equal(request.headers.authorization, "Bearer "+KEY);
  }
  let input;
  if (cell.operation === "IMAGE_EDIT") {
    const fields = multipart(body, request.headers["content-type"]);
    assert.equal(fields.get("model")?.value.toString("utf8"), name); assert.equal(fields.get("prompt")?.value.toString("utf8"), "Add a thin black border.");
    assert.equal(fields.get("n")?.value.toString(), "1"); assert.equal(fields.get("stream")?.value.toString() ?? "false", String(mode.stream));
    const image = fields.get("image"); assert.ok(image); assert.deepEqual(image.value, PNG); assert.match(image.headers, /filename="input.png"/); assert.match(image.headers, /Content-Type: image\/png/i);
    assert.equal(fields.size, mode.stream ? 5 : 4); input = { model: name };
  } else {
    assert.match(request.headers["content-type"], /^application\/json/); input = JSON.parse(body.toString("utf8"));
    if (cell.protocol !== "GEMINI") assert.equal(input.model, name);
    if (cell.protocol === "GEMINI") {
      const native = mode.shape === "GEMINI_IMAGE";
      assert.deepEqual(input.contents, [{ role: "user", parts: [{ text: native ? "Draw a small black square on a white background." : prompt }] }]);
      if (cell.operation === "CONVERSATION") assert.deepEqual(input.generationConfig?.responseModalities, native ? ["TEXT","IMAGE"] : ["TEXT"]);
    } else if (cell.operation === "EMBEDDING") { assert.deepEqual(input.input, ["A short text to embed."]); assert.ok(input.encoding_format === undefined || ["float","base64"].includes(input.encoding_format)); job.encodingFormat = input.encoding_format ?? "float"; }
    else if (cell.operation === "RERANK") { assert.equal(input.query, "Which animal can fly?"); assert.deepEqual(input.documents, ["Birds can fly.","Fish live in water."]); assert.equal(input.top_n, 2); }
    else if (cell.operation === "IMAGE_GENERATION") { assert.equal(input.prompt, "Draw a small black square on a white background."); assert.equal(input.n, 1); }
    else if (cell.protocol === "RESPONSES") assert.equal(input.input, prompt);
    else { assert.deepEqual(input.messages, [{ role: "user", content: prompt }]); if (cell.protocol === "ANTHROPIC") assert.equal(input.max_tokens, 256); }
    if (cell.protocol !== "GEMINI") assert.equal(input.stream ?? false, mode.stream);
  }
  return { method: request.method, path, content_type: request.headers["content-type"].split(";")[0], model: name, stream: mode.stream, shape: mode.shape, protocol: cell.protocol, operation: cell.operation };
}

const chat = (name, choices, usage) => ({ id: "chatcmpl-controlled", object: "chat.completion.chunk", created: 1, model: name, choices, ...(usage ? { usage } : {}) });
const usage = { prompt_tokens: 2, completion_tokens: 1, total_tokens: 3 };
const responseObject = (name) => ({ id: "resp-controlled", object: "response", created_at: 1, status: "completed", model: name, output: [{ id: "msg-controlled", type: "message", status: "completed", role: "assistant", content: [{ type: "output_text", text: TEXT, annotations: [] }] }], usage: { input_tokens: 2, output_tokens: 1, total_tokens: 3 } });
const messageObject = (name) => ({ id: "msg-controlled", type: "message", role: "assistant", model: name, content: [{ type: "text", text: TEXT }], stop_reason: "end_turn", stop_sequence: null, usage: { input_tokens: 2, output_tokens: 1 } });
const gemini = (native, finished = true) => ({ candidates: [{ index: 0, ...(finished ? { finishReason: "STOP" } : {}), content: { role: "model", parts: [{ text: TEXT }, ...(native ? [{ inlineData: { mimeType: "image/png", data: PNG.toString("base64") } }] : [])] } }], usageMetadata: { promptTokenCount: 2, candidatesTokenCount: 1, totalTokenCount: 3 } });

export function replyFrames(job) {
  const { cell, name, mode } = job.input, native = mode.shape === "GEMINI_IMAGE";
  if (!mode.stream) {
    let value;
    if (cell.protocol === "GEMINI") value = cell.operation === "COUNT_TOKENS" ? { totalTokens: 7 } : gemini(native);
    else if (cell.operation === "EMBEDDING") {
      const binary = Buffer.alloc(8); binary.writeFloatLE(0.25,0); binary.writeFloatLE(-0.5,4);
      value = { object: "list", model: name, data: [{ object: "embedding", index: 0, embedding: job.encodingFormat === "base64" ? binary.toString("base64") : [0.25,-0.5] }], usage: { prompt_tokens: 2, total_tokens: 2 } };
    }
    else if (cell.operation === "RERANK") value = { model: name, results: [{ index: 0, relevance_score: 0.9 },{ index: 1, relevance_score: 0.1 }], usage: { total_tokens: 2 } };
    else if (cell.operation.startsWith("IMAGE_")) value = { created: 1, data: [{ b64_json: PNG.toString("base64") }] };
    else if (cell.protocol === "ANTHROPIC") value = messageObject(name);
    else if (cell.protocol === "RESPONSES") value = responseObject(name);
    else value = { id: "chatcmpl-controlled", object: "chat.completion", created: 1, model: name, choices: [{ index: 0, message: { role: "assistant", content: TEXT }, finish_reason: "stop" }], usage };
    return { type: "application/json", frames: [JSON.stringify(value)], expected: cell.operation === "EMBEDDING" ? "0.25" : cell.operation === "RERANK" ? "0.9" : cell.operation === "COUNT_TOKENS" ? "7" : cell.operation.startsWith("IMAGE_") ? PNG.toString("base64") : TEXT };
  }
  const frame = (event, value) => (event ? `event: ${event}\n` : "") + `data: ${JSON.stringify(value)}\n\n`;
  let frames;
  if (cell.protocol === "GEMINI") frames = [frame(null, gemini(native, !job.truncated)), ...(job.truncated ? [] : [frame(null, { usageMetadata: { promptTokenCount: 2, candidatesTokenCount: 1, totalTokenCount: 3 } })])];
  else if (cell.protocol === "ANTHROPIC") frames = [frame("message_start", { type: "message_start", message: { ...messageObject(name), content: [], stop_reason: null } }), frame("content_block_start", { type: "content_block_start", index: 0, content_block: { type: "text", text: "" } }), frame("content_block_delta", { type: "content_block_delta", index: 0, delta: { type: "text_delta", text: TEXT } }), ...(job.truncated ? [] : [frame("content_block_stop", { type: "content_block_stop", index: 0 }), frame("message_delta", { type: "message_delta", delta: { stop_reason: "end_turn", stop_sequence: null }, usage: { output_tokens: 1 } }), frame("message_stop", { type: "message_stop" })])];
  else if (cell.protocol === "RESPONSES") frames = [frame("response.output_text.delta", { type: "response.output_text.delta", sequence_number: 1, output_index: 0, content_index: 0, item_id: "msg-controlled", delta: TEXT }), ...(job.truncated ? [] : [frame("response.completed", { type: "response.completed", sequence_number: 2, response: responseObject(name) })])];
  else if (cell.operation.startsWith("IMAGE_")) {
    const prefix = cell.operation === "IMAGE_EDIT" ? "image_edit" : "image_generation";
    frames = [frame(prefix+".partial_image", { type: prefix+".partial_image", b64_json: PNG.toString("base64"), partial_image_index: 0, created_at: 1, output_format: "png", size: "1024x1024", quality: "low" }), ...(job.truncated ? [] : [frame(prefix+".completed", { type: prefix+".completed", b64_json: PNG.toString("base64"), created_at: 1, output_format: "png", size: "1024x1024", quality: "low", background: "opaque", usage: { input_tokens: 0, output_tokens: 1, total_tokens: 1 } })])];
  } else frames = [frame(null, chat(name, [{ index: 0, delta: { role: "assistant", content: TEXT }, finish_reason: null }])), ...(job.truncated ? [] : [frame(null, chat(name, [{ index: 0, delta: {}, finish_reason: "stop" }])), frame(null, chat(name, [], usage)), "data: [DONE]\n\n"])];
  return { type: "text/event-stream", frames, expected: cell.operation.startsWith("IMAGE_") || native ? PNG.toString("base64") : TEXT };
}
