import type { TemplateInput } from "./connectionExamples";

// Each destination gets its own encoding. No user data enters a shell token,
// source expression or model-resource path without an explicit string boundary.
const sourceString = (value: string) => JSON.stringify(value).replace(/\u2028/g, "\\u2028").replace(/\u2029/g, "\\u2029");
const sourceJson = (value: unknown) => JSON.stringify(value).replace(/\u2028/g, "\\u2028").replace(/\u2029/g, "\\u2029");
const shellString = (value: string) => "'" + value.replaceAll("'", "'\"'\"'") + "'";
const indent = (value: string, spaces = 4) => value.split("\n").map((line) => line ? " ".repeat(spaces) + line : "").join("\n");
const prompt = (input: TemplateInput) => String(input.payload.prompt);

export function curlTemplate(input: TemplateInput): string {
  const args = ["curl --silent --show-error --fail-with-body" + (input.stream ? " --no-buffer" : ""),
    "--request POST " + shellString(input.url)];
  if (input.cell.protocol === "ANTHROPIC") {
    args.push('--header "x-api-key: $CYDER_API_KEY"', "--header 'anthropic-version: 2023-06-01'");
  } else if (input.cell.protocol === "GEMINI") {
    args.push('--header "x-goog-api-key: $CYDER_API_KEY"');
  } else {
    args.push('--header "Authorization: Bearer $CYDER_API_KEY"');
  }
  if (input.cell.operation === "IMAGE_EDIT") {
    args.push("--form-string " + shellString("model=" + input.name),
      "--form-string " + shellString("prompt=" + prompt(input)), "--form-string 'n=1'",
      "--form 'image=@./input.png;type=image/png'");
    if (input.stream) args.push("--form-string 'stream=true'");
  } else {
    args.push("--header 'Content-Type: application/json'", "--data-raw " + shellString(JSON.stringify(input.payload)));
  }
  // curl consumes frames incrementally; the gateway closes the response after
  // its protocol terminal signal. Transport and HTTP failures exit nonzero.
  return "#!/bin/sh\n" + (input.stream ? "# SSE: consume frames as they arrive; the terminal event is followed by EOF.\n" : "") + args.join(" \\\n  ") + "\n";
}

function pythonStream(input: TemplateInput): string {
  let consume: string;
  switch (input.cell.protocol) {
    case "ANTHROPIC":
      consume = `if event.type == "content_block_delta":
    print(getattr(event.delta, "text", ""), end="", flush=True)
if event.type == "message_stop":
    finished = True
    break`;
      break;
    case "RESPONSES":
      consume = `if event.type == "response.output_text.delta":
    print(event.delta, end="", flush=True)
if event.type in ("response.failed", "response.incomplete"):
    raise RuntimeError(event.type)
if event.type == "response.completed":
    finished = True
    break`;
      break;
    default:
      if (input.cell.operation === "CONVERSATION") {
        consume = `for choice in event.choices:
    print(choice.delta.content or "", end="", flush=True)
if any(choice.finish_reason is not None for choice in event.choices):
    finished = True  # Drain trailing usage until SDK consumes [DONE] or EOF.`;
      } else {
        const terminal = input.cell.operation === "IMAGE_EDIT" ? "image_edit.completed" : "image_generation.completed";
        consume = `print(event.model_dump_json(), flush=True)
if event.type == ${sourceString(terminal)}:
    finished = True
    break`;
      }
  }
  return `finished = False
try:
    for event in stream:
${indent(consume, 8)}
finally:
    stream.close()
if not finished:
    raise RuntimeError("Stream ended before its terminal signal")
print()`;
}

function pythonGemini(input: TemplateInput): string {
  const contents = JSON.stringify(input.payload.contents);
  const generation = input.cell.operation === "CONVERSATION" ? `, config=types.GenerateContentConfig(response_modalities=${JSON.stringify(input.shape === "GEMINI_IMAGE" ? ["TEXT", "IMAGE"] : ["TEXT"])})` : "";
  const call = `client.models.${input.cell.operation === "COUNT_TOKENS" ? "count_tokens" : input.stream ? "generate_content_stream" : "generate_content"}(model=${sourceString(input.sdkModel)}, contents=contents${generation})`;
  const consume = `for candidate in reply.candidates or []:
    for part in candidate.content.parts if candidate.content else []:
        if part.text:
            print(part.text, end="", flush=True)
        if part.inline_data:
            print(json.dumps({"mime_type": part.inline_data.mime_type, "data": base64.b64encode(part.inline_data.data).decode("ascii")}), flush=True)`;
  let action: string;
  if (input.cell.operation === "COUNT_TOKENS") {
    action = `response = ${call}\nprint(response.model_dump_json(indent=2))`;
  } else if (input.stream) {
    action = `stream = ${call}
finished = False
try:
    for reply in stream:
${indent(consume, 8)}
        if any(candidate.finish_reason and candidate.finish_reason != "FINISH_REASON_UNSPECIFIED" for candidate in reply.candidates or []):
            finished = True  # Keep draining trailing usage frames to EOF.
finally:
    stream.close()
if not finished:
    raise RuntimeError("Stream ended before its terminal signal")
print()`;
  } else {
    action = `reply = ${call}\n${consume}\nprint()`;
  }
  return `import base64
import json
import os
from google import genai
from google.genai import types

# Encoded full name is one resource component; never replace it with an upstream model.
contents = json.loads(${sourceString(contents)})
with genai.Client(vertexai=False, api_key=os.environ["CYDER_API_KEY"], http_options=types.HttpOptions(
    base_url=${sourceString(input.root)}, api_version="v1beta", timeout=30000,
    retry_options=types.HttpRetryOptions(attempts=1),
)) as client:
${indent(action)}
`;
}

export function pythonTemplate(input: TemplateInput): string {
  if (input.cell.protocol === "GEMINI") return pythonGemini(input);
  if (input.cell.operation === "RERANK") {
    return `import json
import os
from urllib.request import Request, urlopen

payload = json.loads(${sourceString(JSON.stringify(input.payload))})
request = Request(${sourceString(input.url)}, data=json.dumps(payload).encode("utf-8"),
    headers={"Authorization": "Bearer " + os.environ["CYDER_API_KEY"], "Content-Type": "application/json"}, method="POST")
with urlopen(request, timeout=30) as response:
    print(response.read().decode("utf-8"))
`;
  }
  const anthropic = input.cell.protocol === "ANTHROPIC";
  const method = anthropic ? "messages.create" : input.cell.protocol === "RESPONSES" ? "responses.create" : input.cell.operation === "CONVERSATION" ? "chat.completions.create" : input.cell.operation === "EMBEDDING" ? "embeddings.create" : input.cell.operation === "IMAGE_EDIT" ? "images.edit" : "images.generate";
  const call = `client.${method}(**payload${input.cell.operation === "IMAGE_EDIT" ? ", image=image" : ""})`;
  let action = input.stream ? `stream = ${call}\n${pythonStream(input)}` : `response = ${call}\nprint(response.model_dump_json(indent=2))`;
  if (input.cell.operation === "IMAGE_EDIT") action = `with open("input.png", "rb") as image:\n${indent(action)}`;
  return `import json
import os
from ${anthropic ? "anthropic import Anthropic" : "openai import OpenAI"}

payload = json.loads(${sourceString(JSON.stringify(input.payload))})
with ${anthropic ? "Anthropic" : "OpenAI"}(api_key=os.environ["CYDER_API_KEY"], base_url=${sourceString(input.root)}, max_retries=0, timeout=30.0) as client:
${indent(action)}
`;
}

function typescriptStream(input: TemplateInput): string {
  let consume: string;
  if (input.cell.protocol === "ANTHROPIC") {
    consume = `if (event.type === "content_block_delta" && event.delta.type === "text_delta") process.stdout.write(event.delta.text);
if (event.type === "message_stop") { finished = true; break; }`;
  } else if (input.cell.protocol === "RESPONSES") {
    consume = `if (event.type === "response.output_text.delta") process.stdout.write(event.delta);
if (event.type === "response.failed" || event.type === "response.incomplete") throw new Error(event.type);
if (event.type === "response.completed") { finished = true; break; }`;
  } else if (input.cell.operation === "CONVERSATION") {
    consume = `for (const choice of event.choices) process.stdout.write(choice.delta.content ?? "");
if (event.choices.some((choice) => choice.finish_reason != null)) finished = true; // Drain trailing usage through [DONE]/EOF.`;
  } else {
    const terminal = input.cell.operation === "IMAGE_EDIT" ? "image_edit.completed" : "image_generation.completed";
    consume = `console.log(JSON.stringify(event));\nif (event.type === ${sourceString(terminal)}) { finished = true; break; }`;
  }
  return `let finished = false;
try {
  for await (const event of stream) {
${indent(consume)}
  }
} finally {
  stream.controller.abort();
}
if (!finished) throw new Error("Stream ended before its terminal signal");
process.stdout.write("\\n");`;
}

function typescriptGemini(input: TemplateInput): string {
  const count = input.cell.operation === "COUNT_TOKENS";
  const config = count ? "" : `, config: { responseModalities: ${JSON.stringify(input.shape === "GEMINI_IMAGE" ? ["TEXT", "IMAGE"] : ["TEXT"])} }`;
  const params = `{ model: ${sourceString(input.sdkModel)}, contents: ${JSON.stringify(input.payload.contents)}${config} }`;
  const write = `function writeReply(reply: GenerateContentResponse): void {
  for (const candidate of reply.candidates ?? []) {
    for (const part of candidate.content?.parts ?? []) {
      if (part.text) process.stdout.write(part.text);
      if (part.inlineData) console.log(JSON.stringify(part.inlineData));
    }
  }
}`;
  let action: string;
  if (count) {
    action = `const response = await client.models.countTokens(${params});\nconsole.log(JSON.stringify(response, null, 2));`;
  } else if (input.stream) {
    action = `${write}
const stream = await client.models.generateContentStream(${params});
let finished = false;
try {
  for await (const reply of stream) {
    writeReply(reply);
    if (reply.candidates?.some((candidate) => candidate.finishReason && candidate.finishReason !== "FINISH_REASON_UNSPECIFIED")) finished = true;
  }
} finally {
  await stream.return(undefined);
}
if (!finished) throw new Error("Stream ended before its terminal signal");
process.stdout.write("\\n");`;
  } else {
    action = `${write}\nwriteReply(await client.models.generateContent(${params}));\nprocess.stdout.write("\\n");`;
  }
  return `import { GoogleGenAI${count ? "" : ", type GenerateContentResponse"} } from "@google/genai";

const apiKey = process.env.CYDER_API_KEY;
if (!apiKey) throw new Error("Set CYDER_API_KEY");
const client = new GoogleGenAI({ vertexai: false, apiKey, httpOptions: {
  baseUrl: ${sourceString(input.root)}, apiVersion: "v1beta", timeout: 30000, retryOptions: { attempts: 1 },
} });
${action}
`;
}

export function typescriptTemplate(input: TemplateInput): string {
  if (input.cell.protocol === "GEMINI") return typescriptGemini(input);
  if (input.cell.operation === "RERANK") {
    return `const apiKey = process.env.CYDER_API_KEY;
if (!apiKey) throw new Error("Set CYDER_API_KEY");
const response = await fetch(${sourceString(input.url)}, {
  method: "POST", headers: { "Authorization": "Bearer " + apiKey, "Content-Type": "application/json" },
  body: JSON.stringify(${sourceJson(input.payload)}),
});
if (!response.ok) throw new Error("HTTP " + response.status + ": " + await response.text());
console.log(await response.text());
export {};
`;
  }
  const anthropic = input.cell.protocol === "ANTHROPIC";
  const edit = input.cell.operation === "IMAGE_EDIT";
  const method = anthropic ? "messages.create" : input.cell.protocol === "RESPONSES" ? "responses.create" : input.cell.operation === "CONVERSATION" ? "chat.completions.create" : input.cell.operation === "EMBEDDING" ? "embeddings.create" : edit ? "images.edit" : "images.generate";
  const body = sourceJson(input.payload);
  const params = edit ? `{ ...${body}, image: await toFile(await readFile("input.png"), "input.png", { type: "image/png" }) }` : body;
  return `import ${anthropic ? 'Anthropic from "@anthropic-ai/sdk"' : edit ? 'OpenAI, { toFile } from "openai"' : 'OpenAI from "openai"'};
${edit ? 'import { readFile } from "node:fs/promises";\n' : ''}
const apiKey = process.env.CYDER_API_KEY;
if (!apiKey) throw new Error("Set CYDER_API_KEY");
const client = new ${anthropic ? "Anthropic" : "OpenAI"}({ apiKey, baseURL: ${sourceString(input.root)}, maxRetries: 0, timeout: 30000 });
const ${input.stream ? "stream" : "response"} = await client.${method}(${params});
${input.stream ? typescriptStream(input) : 'console.log(JSON.stringify(response, null, 2));'}
`;
}
