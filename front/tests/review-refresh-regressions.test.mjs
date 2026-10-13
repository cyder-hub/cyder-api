import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { parse, compileScript } from "@vue/compiler-sfc";
import ts from "typescript";
import * as vue from "vue";
import * as recordState from "../src/pages/account-record/recordState.ts";
import { createInitialRead } from "../src/services/initialRead.ts";

// Execute the real component setup with controlled HTTP/lifecycle inputs.
async function setup(path, dependencies, document = {}) {
  const source = await readFile(new URL(`../src/${path}`, import.meta.url), "utf8");
  const { descriptor, errors } = parse(source, { filename: path });
  assert.deepEqual(errors, []);
  const script = compileScript(descriptor, { id: "refresh-regression" });
  const code = ts.transpileModule(script.content, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 },
  }).outputText;
  const mounted = [], unmounted = [];
  const modules = {
    vue: { ...vue, onMounted: callback => mounted.push(callback), onBeforeUnmount: callback => unmounted.push(callback), onUnmounted: callback => unmounted.push(callback), watch: () => () => {} },
    "@/i18n": { useAppI18n: () => ({ t: key => key, locale: vue.ref("en") }) },
    "@/services/initialRead": { createInitialRead },
    "@/services/performance": { beginPageMeasurement: () => null },
    ...dependencies,
  };
  const exports = {};
  const context = createContext({ exports, require: name => modules[name] ?? {}, AbortController, document });
  runInContext(code, context, { filename: path });
  return { view: exports.default.setup({}, { expose() {} }), mounted, unmounted, template: descriptor.template };
}
const settled = () => new Promise(resolve => setImmediate(resolve));

function refreshAction(component) {
  function find(node) {
    if (node.tag === "Button" && node.children?.some(child => child.content?.content?.includes("common.refresh"))) return node;
    for (const child of node.children ?? []) { const result = find(child); if (result) return result; }
  }
  const button = find(component.template.ast);
  assert.ok(button, "refresh button remains reachable");
  const click = button.props.find(prop => prop.name === "on" && prop.arg?.content === "click");
  return component.view[click.exp.content];
}

async function records() {
  const requests = [];
  let rows = Array.from({ length: 100 }, (_, index) => 100 - index);
  const component = await setup("pages/account-record/SelfRecordPage.vue", {
    "vue-router": { useRoute: () => ({ query: {} }), useRouter: () => ({ replace() {} }) },
    "./recordState": recordState,
    "@/services/selfErrors": { selfQueryReason: () => "UNAVAILABLE" },
    "@/services/accountScope": { accountVerificationState: () => ({ pending: false }), onAccountScopeChange: () => () => {}, onAccountVerificationChange: () => () => {} },
    "@/services/selfRecords": {
      async listSelfRecords(filters, cursor, signal) {
        requests.push({ filters: { ...filters }, cursor, signal });
        const selected = rows.filter(id => cursor === null || id < Number(cursor));
        const items = selected.slice(0, 20).map(id => ({ id }));
        return { items, total: rows.length, next_cursor: selected.length > 20 ? String(items.at(-1).id) : null };
      },
      async listSelfRecordOptions() { return { items: [], total: 0 }; },
    },
  });
  for (const mount of component.mounted) mount();
  await settled();
  return { ...component, requests, insert: id => rows.unshift(id) };
}

test("record refresh rebuilds the cursor series and never serves pages from the previous snapshot", async () => {
  const component = await records(), { view } = component;
  view.go(2); await settled();
  assert.equal(view.result.value.items[0].id, 80);
  view.go(3); await settled();
  view.go(1); await settled();
  component.insert(101);
  await refreshAction(component)(); await settled();
  assert.equal(view.page.value, 1);
  assert.equal(view.result.value.items[0].id, 101);
  view.go(2); await settled();
  assert.equal(view.result.value.items[0].id, 81);
  assert.equal(view.result.value.items.at(-1).id, 62);
  view.go(3); await settled();
  assert.equal(view.result.value.items[0].id, 61);
  assert.deepEqual(component.requests.map(request => request.cursor), [null, "81", "61", null, "82", "62"]);
});

test("record refresh from a later page starts at page one and retains filters", async () => {
  const component = await records(), { view } = component;
  view.changeFilters({ status: "ERROR", model_id: "7" }); await settled();
  view.go(2); await settled();
  component.insert(101);
  const refresh = refreshAction(component);
  refresh(); refresh(); await settled();
  assert.equal(view.page.value, 1);
  assert.equal(view.result.value.items[0].id, 101);
  assert.deepEqual(component.requests.at(-1).filters, { status: "ERROR", model_id: "7" });
  assert.equal(component.requests.filter(request => request.cursor === null).length, 3);
});

test("FX mounted while hidden remains idle and can be explicitly refreshed when visible", async t => {
  t.mock.timers.enable({ apis: ["setTimeout", "setInterval"] });
  const document = { visibilityState: "hidden" };
  let reads = 0, finish;
  const component = await setup("pages/dashboard/components/DashboardFxRates.vue", {
    "@/services/accountScope": { onAccountScopeChange: () => () => {} },
    "@/services/fxRates": { getCurrentFxRates: () => { reads++; return new Promise(resolve => { finish = resolve; }); } },
  }, document);
  for (const mount of component.mounted) mount();
  assert.equal(reads, 0);
  assert.equal(component.view.loading.value, false, "refresh must remain enabled when no request started");
  document.visibilityState = "visible";
  t.mock.timers.tick(65000);
  assert.equal(reads, 0, "visibility and elapsed time do not poll business data");
  const refresh = refreshAction(component);
  const first = refresh(); await refresh();
  assert.equal(reads, 1);
  assert.equal(component.view.loading.value, true);
  finish({ health: "DISABLED" }); await first;
  assert.equal(component.view.loading.value, false);
  assert.equal(component.view.rates.value.health, "DISABLED");
});
