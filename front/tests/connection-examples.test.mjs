import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import ts from "typescript";
import { generateConnectionExamples, CONNECTION_SDK_VERSIONS } from "../src/pages/account-model/connectionExamples.ts";
import { connectionCells, connectionCases } from "./fixtures/connectionExamples.ts";

const ordinary = (cell) => ({ cell, name: "provider/org/中文-v1", origin: "https://gateway.example", mode: { stream: false, shape: cell.shapes[0].kind } });
const sdkCode = (input) => generateConnectionExamples(input);
function strings(node, values = []) {
  if (ts.isStringLiteral(node)) values.push(node.text);
  ts.forEachChild(node, (child) => { strings(child, values); });
  return values;
}
function pythonPayload(code) {
  const line = code.split("\n").find((line) => line.startsWith("payload = json.loads("));
  return JSON.parse(JSON.parse(line.slice("payload = json.loads(".length, -1)));
}

test("all nine public cells and both Gemini shapes produce 51 complete examples", () => {
  const cases = connectionCases(); assert.equal(cases.length, 17);
  for (const input of cases) {
    const examples = sdkCode(input);
    assert.deepEqual(Object.keys(examples), ["curl", "python", "typescript"]);
    for (const [language, example] of Object.entries(examples)) {
      assert.ok(example.code.includes("CYDER_API_KEY")); assert.ok(example.run);
      assert.ok(!example.code.includes("/ai/responses/"));
      assert.deepEqual(example.inputFiles, input.cell.operation === "IMAGE_EDIT" ? ["input.png"] : []);
      if (language === "typescript") {
        const source = ts.createSourceFile("example.mts", example.code, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
        assert.deepEqual(source.parseDiagnostics, [], `${input.cell.protocol}/${input.cell.operation}`);
      }
    }
  }
});

test("all protocol examples read the same environment variable and curl permits shell expansion", () => {
  for (const input of connectionCases()) {
    const result = sdkCode(input);
    assert.match(result.curl.code, /--header "(?:Authorization: Bearer|x-api-key:|x-goog-api-key:) \$CYDER_API_KEY"/);
    assert.match(result.python.code, /import os/);
    assert.match(result.python.code, /os\.environ\["CYDER_API_KEY"\]/);
    assert.match(result.typescript.code, /process\.env\.CYDER_API_KEY/);
    assert.match(result.typescript.code, /if \(!apiKey\) throw new Error/);
    assert.doesNotMatch(result.curl.code + result.python.code + result.typescript.code, /YOUR_API_KEY/);
  }
});

test("ordinary SDK mappings use the fixed gateway roots and actual resources", () => {
  for (const cell of connectionCells()) {
    const result = sdkCode(ordinary(cell));
    const method = cell.protocol === "RESPONSES" ? "responses.create" : cell.protocol === "ANTHROPIC" ? "messages.create" : cell.operation === "EMBEDDING" ? "embeddings.create" : cell.operation === "IMAGE_GENERATION" ? "images.generate" : cell.operation === "IMAGE_EDIT" ? "images.edit" : cell.operation === "COUNT_TOKENS" ? "count_tokens" : cell.protocol === "GEMINI" ? "generate_content" : "chat.completions.create";
    if (cell.operation !== "RERANK") assert.ok(result.python.code.includes(method), cell.operation);
    assert.ok(result.curl.code.includes("https://gateway.example" + cell.root_path));
    assert.ok(result.python.code.includes("https://gateway.example" + cell.root_path));
    assert.ok(result.typescript.code.includes("https://gateway.example" + cell.root_path));
  }
});

test("rerank uses urllib and fetch without inventing an OpenAI SDK method", () => {
  const cell = connectionCells().find((cell) => cell.operation === "RERANK");
  const result = sdkCode(ordinary(cell));
  assert.match(result.python.code, /from urllib.request import Request, urlopen/);
  assert.match(result.typescript.code, /await fetch/); assert.doesNotMatch(result.typescript.code, /import OpenAI|client\.rerank/);
  assert.equal(result.python.install, ""); assert.doesNotMatch(result.typescript.install, /openai/);
  assert.deepEqual(pythonPayload(result.python.code).documents, ["Birds can fly.", "Fish live in water."]);
});

test("image edits use fixed local multipart input with MIME in all languages", () => {
  const result = sdkCode(ordinary(connectionCells().find((cell) => cell.operation === "IMAGE_EDIT")));
  assert.match(result.curl.code, /--form-string 'model=/); assert.match(result.curl.code, /image=@\.\/input\.png;type=image\/png/);
  assert.match(result.python.code, /with open\("input.png", "rb"\)/);
  assert.match(result.typescript.code, /toFile\(await readFile\("input.png"\), "input.png", \{ type: "image\/png" \}\)/);
  assert.doesNotMatch(result.curl.code, /--data-raw/);
});

test("each streaming SDK example consumes increments and closes on its terminal event", () => {
  for (const input of connectionCases().filter((input) => input.mode.stream)) {
    const result = sdkCode(input);
    assert.match(result.curl.code, /--no-buffer/); assert.match(result.curl.code, /terminal event.*EOF/);
    assert.match(result.python.code, /for .* in stream:/); assert.match(result.python.code, /terminal signal/); assert.match(result.python.code, /finally:/); assert.match(result.python.code, /stream.close\(\)/);
    assert.match(result.typescript.code, /for await/); assert.match(result.typescript.code, /terminal signal/);
    if (input.cell.protocol !== "GEMINI") assert.match(result.typescript.code, /stream.controller.abort\(\)/);
  }
});

test("control characters are rejected consistently with the connection query contract", () => {
  for (const control of ["\n", "\r", "\t", "\0", "\u007f", "\u0085", "\u009f"]) {
    for (const input of connectionCases("provider/a"+control+"b")) assert.throws(() => sdkCode(input), /Invalid public name/);
  }
});

test("unsupported streaming and shape-specific modes are rejected", () => {
  for (const cell of connectionCells().filter((cell) => !cell.stream)) assert.throws(() => sdkCode({ ...ordinary(cell), mode: { stream: true, shape: cell.shapes[0].kind } }), /Unavailable/);
  const cell = connectionCells().find((cell) => cell.protocol === "GEMINI" && cell.operation === "CONVERSATION");
  cell.shapes[1].stream = false;
  assert.throws(() => sdkCode({ ...ordinary(cell), mode: { stream: true, shape: "GEMINI_IMAGE" } }), /Unavailable/);
  assert.throws(() => sdkCode({ ...ordinary(cell), mode: { stream: false, shape: "LOCAL_IMAGE" } }), /Unavailable/);
});

test("Gemini ordinary text explicitly requests TEXT and native images require their cell shape", () => {
  const cell = connectionCells().find((cell) => cell.protocol === "GEMINI" && cell.operation === "CONVERSATION");
  const text = sdkCode(ordinary(cell)); assert.match(text.python.code, /response_modalities=\["TEXT"\]/);
  const image = sdkCode({ ...ordinary(cell), mode: { stream: false, shape: "GEMINI_IMAGE" } });
  assert.match(image.python.code, /response_modalities=\["TEXT","IMAGE"\]/); assert.match(image.typescript.code, /responseModalities: \["TEXT","IMAGE"\]/);
  assert.match(image.python.code, /base64.b64encode/); assert.match(image.typescript.code, /part.inlineData/);
  assert.doesNotMatch(image.python.code, /files.upload|from_uri/);
});

test("Gemini names are one encoded component with one SDK-owned resource prefix", () => {
  for (const name of ["models/org/中文", "tunedModels/alias", "p/../?&x#", "p/%2F/a", "quote'\"/emoji🦊"]) {
    const cell = connectionCells().find((cell) => cell.operation === "COUNT_TOKENS");
    const result = sdkCode({ ...ordinary(cell), name });
    const source = ts.createSourceFile("example.mts", result.typescript.code, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
    const resource = strings(source).find((value) => value.startsWith("models/"));
    assert.equal(decodeURIComponent(resource.slice(7)), name);
    assert.doesNotMatch(resource.slice(7), /[/?&#.]|\.\./);
    assert.match(result.python.code, /api_version="v1beta"/); assert.match(result.typescript.code, /apiVersion: "v1beta"/);
    assert.doesNotMatch(result.curl.code, /v1beta\/v1beta/);
    assert.doesNotMatch(result.curl.code, /"model":/);
  }
});

test("quotes, command substitution and Unicode remain data in source and JSON", () => {
  for (const name of ["p/o'\"rg", "p/`touch SHOULD_NOT_RUN`", "p/$(touch SHOULD_NOT_RUN)", "p/中文🦊\u2028\u2029", "p/%2F\\x"]) {
    for (const input of connectionCases(name)) {
      const result = sdkCode(input);
      const source = ts.createSourceFile("example.mts", result.typescript.code, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
      assert.deepEqual(source.parseDiagnostics, []);
      if (input.cell.protocol !== "GEMINI") {
        assert.ok(strings(source).includes(name), `${input.cell.operation}: ${name}`);
        assert.equal(pythonPayload(result.python.code).model, name);
      }
      assert.ok(!result.curl.code.includes("\u0000"));
    }
  }
});

test("unsafe origins and mutable route overrides cannot generate commands", () => {
  const input = ordinary(connectionCells()[0]);
  for (const origin of ["file:///tmp", "javascript:alert(1)", "https://u:p@gateway.example", "https://gateway.example/path", "https://gateway.example/?x=1", "https://gateway.example/#x"]) assert.throws(() => sdkCode({ ...input, origin }));
  for (const change of [{ root_path: "https://evil.example" }, { path: "/admin" }, { stream_path: "/bad" }, { sdk_api_version: "v1beta" }]) assert.throws(() => sdkCode({ ...input, cell: { ...input.cell, ...change } }), /Unsupported/);
  assert.throws(() => sdkCode({ ...input, name: "" })); assert.throws(() => sdkCode({ ...input, name: "x".repeat(2049) })); assert.throws(() => sdkCode({ ...input, name: "\ud800" }));
  assert.ok(sdkCode({ ...input, origin: "http://[::1]:1234" }).curl.code.includes("http://[::1]:1234/ai/openai"));
});

test("generation leaves frozen input untouched and returns independent artifacts", () => {
  const input = ordinary(connectionCells().find((cell) => cell.operation === "IMAGE_EDIT"));
  input.cell.shapes.forEach(Object.freeze); Object.freeze(input.cell.shapes); Object.freeze(input.cell); Object.freeze(input.mode); Object.freeze(input);
  const first = sdkCode(input); first.curl.inputFiles.push("changed");
  assert.deepEqual(first.python.inputFiles, ["input.png"]); assert.deepEqual(sdkCode(input).curl.inputFiles, ["input.png"]);
});

test("SDK pins match isolated lock manifests and stay outside frontend product dependencies", async () => {
  const manifest = JSON.parse(await readFile(new URL("../../scripts/connection-examples/package.json", import.meta.url), "utf8"));
  const requirements = await readFile(new URL("../../scripts/connection-examples/requirements.txt", import.meta.url), "utf8");
  for (const [name, version] of Object.entries(CONNECTION_SDK_VERSIONS.typescript)) assert.equal(manifest.devDependencies[name], version);
  for (const [name, version] of Object.entries(CONNECTION_SDK_VERSIONS.python)) assert.ok(requirements.includes(`${name}==${version}`));
  const front = JSON.parse(await readFile(new URL("../package.json", import.meta.url), "utf8"));
  for (const name of Object.keys(CONNECTION_SDK_VERSIONS.typescript)) assert.equal(front.dependencies[name], undefined);
});

test("install and run instructions contain real newlines and standalone entry files", () => {
  for (const input of connectionCases()) {
    const result = sdkCode(input);
    assert.match(result.typescript.install, /typescript@6.0.2 @types\/node@24.10.0/);
    assert.ok(result.typescript.run.includes("\nnode dist/example.mjs"));
    if (input.cell.operation !== "RERANK") assert.ok(result.typescript.install.includes("\nnpm install --save-dev"));
    assert.equal(result.python.run, "python3 example.py"); assert.equal(result.curl.run, "sh example.sh");
  }
});

test("Chat and Gemini streams drain trailing usage after finish before reporting completion", () => {
  for (const protocol of ["OPENAI", "GEMINI"]) {
    const input = connectionCases().find((input) => input.cell.protocol === protocol && input.cell.operation === "CONVERSATION" && input.mode.stream);
    const result = sdkCode(input);
    assert.match(result.python.code, /finished = True/); assert.match(result.typescript.code, /finished = true/);
    assert.doesNotMatch(result.python.code, /finish_reason[^\n]*:\n\s+break/);
    assert.doesNotMatch(result.typescript.code, /finishReason[^\n]*break|finish_reason[^\n]*break/);
    assert.match(result.python.code, /if not finished:/); assert.match(result.typescript.code, /if \(!finished\)/);
  }
});
