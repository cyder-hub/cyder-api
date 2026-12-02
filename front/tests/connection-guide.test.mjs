import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createConnectionGuideState, connectionCellKey } from "../src/pages/account-model/connectionGuideState.ts";
import { connectionCells } from "./fixtures/connectionExamples.ts";
const names = [{ kind: "direct", name: "provider/org/model" }, { kind: "direct", name: "provider/org/model-fast" }, { kind: "logical", name: "alias" }];
function pending() { let resolve, reject; const promise = new Promise((yes, no) => { resolve = yes; reject = no; }); return { promise, resolve, reject }; }
function data(name = names[0].name, cells = connectionCells()) {
  return { name, base_name: name, suffix: null, identity: name.includes("/") ? "PHYSICAL" : "LOGICAL",
    versions: { provider: "10", physical_model: "30", logical_model: null, group_access: "4" }, as_of_ms: 100, cells };
}
function harness() {
  let generation = 1, blocked = false, accessStateId = "4"; const requests = [], copies = []; let copyWork = null;
  const controller = createConnectionGuideState({ generation: () => generation, blocked: () => blocked, origin: () => "https://gateway.example",
    accessStateId: () => accessStateId,
    fetch: (name, signal) => { const work = pending(); requests.push({ name, signal, work }); return work.promise; },
    copy: (text) => { copies.push(text); return copyWork ? copyWork.promise : Promise.resolve(true); } });
  return { controller, requests, copies, generation: () => ++generation, accessStateId: (value) => { accessStateId = value; }, blocked: (value) => { blocked = value; }, delayedCopy: () => { copyWork = pending(); return copyWork; } };
}
async function ready(h, name = names[0].name, cells = connectionCells()) { const work = h.controller.open(names, name); h.requests.at(-1).work.resolve(data(name, cells)); await work; }

test("clicked direct, suffix and logical names query exactly that name without row scene inference", async () => {
  const h = harness();
  for (const name of names.map((n) => n.name)) {
    await ready(h, name); assert.equal(h.requests.at(-1).name, name); assert.equal(h.controller.state.name, name);
    assert.ok(h.controller.example().code.includes(name));
  }
});

test("default selects Conversation even when a utility is first, otherwise the first available operation", async () => {
  const h = harness(), cells = connectionCells();
  await ready(h, names[0].name, [cells[4], cells[2], cells[0]]);
  assert.equal(h.controller.state.cellKey, "ANTHROPIC:CONVERSATION"); assert.equal(h.controller.state.stream, false); assert.equal(h.controller.state.language, "curl");
  await ready(h, names[0].name, [cells[5], cells[4]]); assert.equal(h.controller.state.cellKey, "OPENAI:RERANK");
});

test("cell, shape, mode and language update complete code locally without extra requests", async () => {
  const h = harness(); await ready(h);
  h.controller.selectLanguage("python"); assert.match(h.controller.example().code, /from openai import OpenAI/);
  h.controller.selectCell("RESPONSES:CONVERSATION"); assert.match(h.controller.example().code, /responses.create/);
  h.controller.selectStream(true); assert.match(h.controller.example().code, /for event in stream/);
  h.controller.selectCell("GEMINI:CONVERSATION"); assert.equal(h.controller.state.stream, false);
  h.controller.selectShape("GEMINI_IMAGE"); assert.match(h.controller.example().code, /"TEXT","IMAGE"/);
  h.controller.selectLanguage("typescript"); assert.match(h.controller.example().code, /GoogleGenAI/);
  assert.equal(h.requests.length, 1);
});

test("utility and shape-specific streaming remain unavailable", async () => {
  const h = harness(), cells = connectionCells(); cells[3].shapes[1].stream = false;
  await ready(h, names[0].name, cells); h.controller.selectCell("OPENAI:EMBEDDING"); h.controller.selectStream(true); assert.equal(h.controller.state.stream, false);
  h.controller.selectCell("GEMINI:CONVERSATION"); h.controller.selectStream(true); assert.equal(h.controller.state.stream, true);
  h.controller.selectShape("GEMINI_IMAGE"); assert.equal(h.controller.state.stream, false); h.controller.selectStream(true); assert.equal(h.controller.state.stream, false);
});

test("changing names aborts old reads, clears code and choices, and ignores late responses", async () => {
  const h = harness(); const first = h.controller.open(names, names[0].name);
  const second = h.controller.selectName("alias"); assert.equal(h.requests[0].signal.aborted, true); assert.equal(h.controller.example(), null);
  h.requests[1].work.resolve(data("alias")); await second; assert.equal(h.controller.state.name, "alias");
  h.requests[0].work.resolve(data(names[0].name)); await first; assert.equal(h.controller.state.connection.name, "alias");
});

test("closing clears all names, capability data, mode, language and pending work", async () => {
  const h = harness(); await ready(h); h.controller.selectStream(true); h.controller.selectLanguage("typescript");
  const work = h.controller.load(); h.controller.close(); assert.equal(h.requests.at(-1).signal.aborted, true);
  h.requests.at(-1).work.resolve(data()); await work;
  assert.equal(h.controller.state.open, false); assert.deepEqual(h.controller.state.names, []); assert.equal(h.controller.state.name, ""); assert.equal(h.controller.state.connection, null); assert.equal(h.controller.state.language, "curl"); assert.equal(h.controller.state.stream, false); assert.equal(h.controller.example(), null);
});

test("scope generation fences both late reads and attempts to reuse ready code or old names", async () => {
  const h = harness(); await ready(h); h.generation(); assert.equal(h.controller.example(), null);
  await h.controller.selectName("alias"); await h.controller.load(); assert.equal(h.requests.length, 1);
  h.controller.close(); const work = h.controller.open(names, "alias"); h.generation(); h.requests.at(-1).work.resolve(data("alias")); await work; assert.equal(h.controller.state.connection, null);
});

test("verification blocks opening, code, copy and selection changes", async () => {
  const h = harness(); h.blocked(true); await h.controller.open(names, "alias"); assert.equal(h.requests.length, 0);
  h.blocked(false); await ready(h); h.blocked(true); assert.equal(h.controller.example(), null);
  assert.equal(await h.controller.copy("code"), "stale"); h.controller.selectLanguage("python"); assert.equal(h.controller.state.language, "curl"); assert.equal(h.copies.length, 0);
});

test("permission, model, Provider and logical version changes clear old capabilities until an explicit retry", async () => {
  for (const key of ["group_access", "physical_model", "provider", "logical_model"]) {
    const h = harness(); await ready(h); h.controller.selectLanguage("python"); h.controller.selectStream(true);
    const work = h.controller.load(), changed = data(); changed.versions[key] = "99";
    h.requests.at(-1).work.resolve(changed); await work;
    assert.equal(h.controller.state.error, "changed"); assert.equal(h.controller.state.connection, null); assert.equal(h.controller.state.language, "curl"); assert.equal(h.controller.state.stream, false); assert.equal(h.controller.example(), null);
    if (key === "group_access") h.accessStateId("99");
    const retry = h.controller.load(); h.requests.at(-1).work.resolve(changed); await retry; assert.ok(h.controller.example());
  }
});

test("a removed operation or changed shape capability clears executable text", async () => {
  const h = harness(); await ready(h); const work = h.controller.load(); const changed = data(); changed.cells = changed.cells.filter((c) => c.protocol !== "RESPONSES");
  h.requests.at(-1).work.resolve(changed); await work; assert.equal(h.controller.state.error, "changed"); assert.equal(h.controller.example(), null);
});

test("explicit refresh updates admission time and retains language, cell and mode", async () => {
  const h = harness(); await ready(h); h.controller.selectCell("RESPONSES:CONVERSATION"); h.controller.selectLanguage("python"); h.controller.selectStream(true);
  const work = h.controller.load(), current = data(); current.as_of_ms = 200; assert.equal(h.controller.example(), null); h.requests.at(-1).work.resolve(current); await work;
  assert.equal(h.controller.state.connection.as_of_ms, 200); assert.equal(h.controller.state.language, "python"); assert.equal(h.controller.state.stream, true); assert.equal(h.controller.state.cellKey, "RESPONSES:CONVERSATION");
});

test("opening and manually refreshing a connection reject duplicate in-flight reads",async()=>{
  const h=harness(),opened=h.controller.open(names,names[0].name);
  await h.controller.open(names,names[0].name);await h.controller.load();assert.equal(h.requests.length,1);
  h.requests[0].work.resolve(data());await opened;
  const refresh=h.controller.load();await h.controller.load();assert.equal(h.requests.length,2);assert.equal(h.controller.state.loading,true);
  h.requests[1].work.resolve(data());await refresh;assert.equal(h.controller.state.loading,false);
});

test("missing, empty and wrong-name results expose no example or private error", async () => {
  for (const value of [data("wrong"), data(names[0].name, [])]) {
    const h = harness(), work = h.controller.open(names, names[0].name); h.requests.at(-1).work.resolve(value); await work; assert.equal(h.controller.example(), null); assert.ok(h.controller.state.error);
  }
  const h = harness(), work = h.controller.open(names, "alias"); h.requests.at(-1).work.reject({ response: { status: 404, data: { code: 1424, msg: "SECRET_UPSTREAM_EXCEPTION" } } }); await work;
  assert.equal(h.controller.state.error, "unavailable"); assert.ok(!JSON.stringify(h.controller.state).includes("SECRET"));
});

test("network failure has retry while unknown choices cannot issue a lookup", async () => {
  const h = harness(); await h.controller.open(names, "other-user-name"); assert.equal(h.requests.length, 0);
  const work = h.controller.open(names, "alias"); h.requests[0].work.reject(new Error("SECRET_PROVIDER_URL")); await work; assert.equal(h.controller.state.error, "failed");
  const retry = h.controller.load(); h.requests[1].work.resolve(data("alias")); await retry; assert.ok(h.controller.example());
  await h.controller.selectName("unknown"); h.controller.selectCell("UNKNOWN:CELL"); h.controller.selectLanguage("javascript"); assert.equal(h.requests.length, 2);
});

test("copies exact complete code, installation and run text using the current language", async () => {
  const h = harness(); await ready(h); h.controller.selectLanguage("typescript"); const expected = h.controller.example();
  for (const field of ["code", "install", "run"]) { assert.equal(await h.controller.copy(field), "copied"); assert.equal(h.copies.at(-1), expected[field]); }
  assert.ok(h.copies[0].includes("process.env.CYDER_API_KEY")); assert.match(h.copies[1], /openai@7.27.0/);
});

test("copy completion after language, name or account change cannot publish old feedback", async () => {
  for (const change of [h => h.controller.selectLanguage("python"), h => h.controller.close(), h => h.generation()]) {
    const h = harness(); await ready(h); const copy = h.delayedCopy(), work = h.controller.copy("code"); change(h); copy.resolve(true); assert.equal(await work, "stale");
  }
});

test("hidden pause cancels in-flight reads and resumes with a current lookup", async () => {
  const h = harness(); await ready(h); const work = h.controller.load(); h.controller.pause(); assert.equal(h.requests.at(-1).signal.aborted, true); assert.equal(h.controller.example(), null);
  h.requests.at(-1).work.resolve(data()); await work; assert.equal(h.controller.state.connection, null);
  const resume = h.controller.load(); h.requests.at(-1).work.resolve(data()); await resume; assert.ok(h.controller.example());
});

test("unsupported route contracts and empty shapes have a safe unavailable state", async () => {
  for (const change of [c => { c.path = "/admin"; }, c => { c.shapes = []; }]) {
    const h = harness(), cells = connectionCells(); change(cells[0]); await ready(h, names[0].name, cells);
    assert.equal(h.controller.state.error, "unavailable"); assert.equal(h.controller.example(), null);
  }
});

test("card/table share aligned copy controls and one connection entry, with horizontal selections and code only", async () => {
  const page = await readFile(new URL("../src/pages/account-model/SelfModelPage.vue", import.meta.url), "utf8");
  const guide = await readFile(new URL("../src/pages/account-model/SelfConnectionGuide.vue", import.meta.url), "utf8");
  assert.equal((page.match(/data-open-connection/g) ?? []).length, 2); assert.match(page, /openGuide\(row\)/);
  assert.equal((page.match(/<SelfModelNames/g) ?? []).length, 2);
  assert.match(guide, /<DialogTitle>/); assert.match(guide, /<RadioGroup /); assert.match(guide, /orientation="horizontal"/);
  assert.doesNotMatch(guide, /<Select|<Tabs|data-connection-install|data-connection-run|selfConnection\.asOf/);
  assert.match(guide, /overflow-y-auto/); assert.match(guide, /data-connection-copy/); assert.match(guide, /onAccountScopeChange\(close\)/);
  assert.doesNotMatch(guide, /v-html|eval\(|new Function|fetch\(/); assert.match(guide, /origin: \(\) => window.location.origin/);
  assert.doesNotMatch(guide, /setInterval|setTimeout|visibilitychange/);
  assert.doesNotMatch(guide, /data-connection-refresh|common\.refresh/);
});


test("guide rejects access state mismatch and cannot restore late code after access changes", async () => {
  const h = harness();
  const opening = h.controller.open(names, names[0].name);
  h.accessStateId("opaque-process-two");
  h.requests.at(-1).work.resolve(data()); await opening;
  assert.equal(h.controller.state.error, "changed");
  assert.equal(h.controller.state.connection, null);
  assert.equal(h.controller.example(), null);
  const retry = h.controller.load();
  const next = data(); next.versions.group_access = "opaque-process-two";
  h.requests.at(-1).work.resolve(next); await retry;
  assert.ok(h.controller.example());
  h.accessStateId("opaque-process-three");
  assert.equal(h.controller.example(), null);
  assert.equal(await h.controller.copy("code"), "stale");
  assert.deepEqual(h.copies, []);
});

test("clipboard completion is stale if access changes while writing", async () => {
  const h = harness(); await ready(h);
  const clipboard = h.delayedCopy(); const copying = h.controller.copy("code");
  h.accessStateId("new-access"); clipboard.resolve(true);
  assert.equal(await copying, "stale");
});

 test("only business versions and cells change the guide fingerprint", async () => {
  const h = harness(); await ready(h);
  const selection = h.controller.state.cellKey;
  const refresh = h.controller.load();
  h.requests.at(-1).work.resolve({ ...data(), as_of_ms: 200 }); await refresh;
  assert.ok(h.controller.example()); assert.equal(h.controller.state.cellKey, selection);
  const changed = h.controller.load();
  h.requests.at(-1).work.resolve({ ...data(), versions: { ...data().versions, provider: "11" } }); await changed;
  assert.equal(h.controller.state.error, "changed"); assert.equal(h.controller.example(), null);
});
