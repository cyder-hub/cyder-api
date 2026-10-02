// Execute the production-generated text against one controlled loopback server.
// No provider credentials, paid endpoint, handwritten substitute or front SDK.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { spawn, spawnSync } from "node:child_process";
import { access, mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import { join, resolve, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { generateConnectionExamples, CONNECTION_SDK_VERSIONS } from "../front/src/pages/account-model/connectionExamples.ts";
import { connectionCases } from "../front/tests/fixtures/connectionExamples.ts";
import { KEY, PNG, replyFrames, validateRequest } from "./connection-examples/mockContract.mjs";

const repository = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const environment = join(repository, "scripts/connection-examples");
const python = join(environment, ".venv/bin/python"), compiler = join(environment, "node_modules/.bin/tsc");
await Promise.all([access(python), access(compiler)]);
const installedPython = spawnSync(python, ["-c", "import importlib.metadata,json;print(json.dumps({p:importlib.metadata.version(p) for p in ['openai','anthropic','google-genai']}))"], { encoding: "utf8" });
assert.equal(installedPython.status, 0); assert.deepEqual(JSON.parse(installedPython.stdout), CONNECTION_SDK_VERSIONS.python);
for (const [sdk, version] of Object.entries(CONNECTION_SDK_VERSIONS.typescript)) assert.equal(JSON.parse(await readFile(join(environment, "node_modules", sdk, "package.json"), "utf8")).version, version);
await mkdir(join(environment, "generated"), { recursive: true });
const output = await mkdtemp(join(environment, "generated/execution-"));
const childEnv = { ...process.env, NO_PROXY: "127.0.0.1,localhost", no_proxy: "127.0.0.1,localhost" };
for (const key of ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy"]) delete childEnv[key];
const results = [], captures = [], failures = []; let current = null;
const sleep = (ms) => new Promise((yes) => setTimeout(yes, ms));
const server = createServer(async (request, response) => {
  const job = current;
  try {
    assert.ok(job, "only the currently owned example may call this listener"); job.calls++;
    let body = Buffer.alloc(0); for await (const chunk of request) { body = Buffer.concat([body, chunk]); assert.ok(body.length <= 1024*1024); }
    const capture = validateRequest(request, body, job); capture.case = job.ordinal; capture.language = job.language; captures.push(capture);
    if (job.httpFailure) { response.writeHead(429, { "Content-Type": "application/json", "Retry-After": "1" }); response.end(JSON.stringify({ error: { message: "controlled HTTP failure", type: "rate_limit_error" } })); return; }
    const reply = replyFrames(job); job.expected = reply.expected; job.framesWritten = 0; job.frameCount = reply.frames.length;
    response.writeHead(200, { "Content-Type": reply.type });
    let sentContent = false;
    for (let n = 0; n < reply.frames.length; n++) {
      if (n && sentContent && !job.truncated) {
        // Hold the terminal frame until the spawned client exposes its first
        // increment. A cold SDK may initialize types after receiving headers.
        const until = Date.now()+5_000;
        while (!job.firstOutputAt && Date.now() < until) await sleep(10);
        assert.ok(job.firstOutputAt, "client must consume a frame before EOF");
      }
      if (n) await sleep(75);
      if (n === reply.frames.length-1) job.finalFrameAt = process.hrtime.bigint();
      if (!response.destroyed) { response.write(reply.frames[n]); job.framesWritten++; }
      if (reply.frames[n].includes(reply.expected)) sentContent = true;
    }
    response.end();
  } catch (error) {
    failures.push({ case: job?.ordinal, language: job?.language, error: String(error) });
    if (!response.headersSent) response.writeHead(500, { "Content-Type": "application/json" });
    response.end(JSON.stringify({ error: { message: "controlled contract assertion failed" } }));
  }
});
await new Promise((yes) => server.listen(0, "127.0.0.1", yes));
const origin = `http://127.0.0.1:${server.address().port}`;
const names = process.argv.includes("--quick") ? ["provider/org/model"] : ["provider/org/model", "provider/org/model-fast", "logical-public", "models/中文 'quoted\" next\u2028\u2029", "provider/../$(touch SHOULD_NOT_RUN)`cmd`\\%?&#"];
let rejectedControlInputs = 0;
for (const control of ["\n", "\r", "\t", "\0", "\u007f", "\u0085", "\u009f"]) {
  for (const input of connectionCases("provider/a"+control+"b", origin)) { assert.throws(() => generateConnectionExamples(input), /Invalid public name/); rejectedControlInputs++; }
}
const jobs = []; let ordinal = 0;
for (const name of names) {
  for (const input of connectionCases(name, origin)) {
    const examples = generateConnectionExamples(input);
    const directory = join(output, `case-${ordinal}`); await mkdir(directory); await writeFile(join(directory, "input.png"), PNG);
    for (const [language, example] of Object.entries(examples)) {
      // The exact product text is preserved separately for review. The sole
      // source substitution is the explicitly allowed synthetic Key value.
      await writeFile(join(directory, "generated-"+example.filename), example.code);
      await writeFile(join(directory, example.filename), example.code.replaceAll("YOUR_API_KEY", KEY));
      await writeFile(join(directory, language+"-instructions.json"), JSON.stringify({ install: example.install, run: example.run, filename: example.filename, inputFiles: example.inputFiles }, null, 2));
      jobs.push({ ordinal, input, language, directory, example, calls: 0 });
    }
    ordinal++;
  }
}
function command(program, args, options = {}) {
  const value = spawnSync(program, args, { cwd: environment, env: childEnv, encoding: "utf8", timeout: 120_000, maxBuffer: 8*1024*1024, ...options });
  assert.equal(value.status, 0, `${program}: ${value.error ?? ""}\n${value.stdout}\n${value.stderr}`); return value.stdout.trim();
}
const ts = jobs.filter((job) => job.language === "typescript").map((job) => join(job.directory, job.example.filename));
command(compiler, ["--target","es2022","--module","nodenext","--moduleResolution","nodenext","--strict","--skipLibCheck","--types","node","--outDir",join(output,"compiled"), ...ts]);
const versions = { node: process.version, python: command(python,["--version"]), curl: command("curl",["--version"]).split("\n")[0], typescript: command(compiler,["--version"]), sdk: CONNECTION_SDK_VERSIONS };

async function run(job) {
  const args = job.language === "typescript" ? [join(output, "compiled", `case-${job.ordinal}`, "example.mjs")] : [job.example.filename];
  const program = job.language === "typescript" ? process.execPath : job.language === "python" ? python : "sh";
  let stdout = "", stderr = ""; job.calls = 0; current = job; const start = process.hrtime.bigint();
  const result = await new Promise((yes, no) => {
    const child = spawn(program, args, { cwd: job.directory, env: childEnv, stdio: ["ignore","pipe","pipe"] });
    const timer = setTimeout(() => { child.kill("SIGKILL"); no(new Error(`example timeout ${job.ordinal}/${job.language}`)); }, 40_000);
    child.stdout.on("data", (value) => { if (!job.firstOutputAt) job.firstOutputAt = process.hrtime.bigint(); stdout += value.toString(); });
    child.stderr.on("data", (value) => { stderr += value.toString(); });
    child.on("error", (error) => { clearTimeout(timer); no(error); });
    child.on("close", (code, signal) => { clearTimeout(timer); yes({ code, signal }); });
  });
  current = null;
  await writeFile(join(job.directory, job.language+(job.truncated ? "-truncated" : job.httpFailure ? "-http-failure" : "")+"-stdout.log"), stdout);
  await writeFile(join(job.directory, job.language+(job.truncated ? "-truncated" : job.httpFailure ? "-http-failure" : "")+"-stderr.log"), stderr);
  assert.equal(job.calls, 1, "exactly one request, without SDK retry");
  assert.equal(failures.length, 0, JSON.stringify(failures));
  if (job.truncated || job.httpFailure) {
    assert.notEqual(result.code, 0, "controlled failed/truncated request must exit nonzero");
    if (job.truncated) assert.match(stderr, /Stream ended before its terminal signal/);
  } else {
    assert.equal(result.code, 0, `generated ${job.ordinal}/${job.language}: ${stderr}`);
    assert.ok(stdout.includes(job.expected), `full result consumption ${job.ordinal}/${job.language}`);
    if (job.input.mode.stream) {
      assert.ok(job.firstOutputAt < job.finalFrameAt, "incremental consumption starts before the final frame");
      assert.equal(job.framesWritten, job.frameCount, "client keeps its transport open through trailing usage/terminal frames");
    }
    if (!job.input.mode.stream && job.input.cell.operation === "COUNT_TOKENS") { const value = JSON.parse(stdout); assert.equal(value.totalTokens ?? value.total_tokens, 7); }
    if (!job.input.mode.stream && job.input.cell.operation === "EMBEDDING") assert.deepEqual(JSON.parse(stdout).data[0].embedding, [0.25,-0.5]);
  }
  await assert.rejects(access(join(job.directory, "SHOULD_NOT_RUN")), "model text must not execute shell commands");
  results.push({ case: job.ordinal, language: job.language, protocol: job.input.cell.protocol, operation: job.input.cell.operation, shape: job.input.mode.shape, stream: job.input.mode.stream, truncated: !!job.truncated, http_failure: !!job.httpFailure, exit: result.code, requests: job.calls, elapsed_ms: Number(process.hrtime.bigint()-start)/1_000_000 });
}

try {
  for (const job of jobs) { await run(job); if (results.length % 15 === 0) console.log(JSON.stringify({ executed: results.length, positive_total: jobs.length })); }
  for (const job of jobs.filter((job) => job.ordinal < 17 && job.language !== "curl" && job.input.mode.stream)) await run({ ...job, calls: 0, firstOutputAt: null, finalFrameAt: null, truncated: true });
  for (const job of jobs.filter((job) => [0,2,4].includes(job.ordinal))) await run({ ...job, calls: 0, firstOutputAt: null, finalFrameAt: null, httpFailure: true });
  const report = { passed: true, versions, origin: "controlled loopback only", names: names.length, selections: ordinal, positive_examples: jobs.length, rejected_control_inputs: rejectedControlInputs, truncated_sdk_examples: results.filter((value) => value.truncated).length, failed_http_examples: results.filter((value) => value.http_failure).length, requests: captures.length, results, captures, artifacts: output };
  await writeFile(join(output,"results.json"), JSON.stringify(report,null,2)+"\n");
  console.log(JSON.stringify({ ...report, results: undefined, captures: undefined },null,2));
} catch (error) {
  await writeFile(join(output,"failure.json"), JSON.stringify({ passed: false, versions, error: String(error), failures, results, captures },null,2)+"\n");
  console.error(`Artifacts: ${output}`); throw error;
} finally { await new Promise((yes) => { server.close(yes); server.closeAllConnections(); }); }
