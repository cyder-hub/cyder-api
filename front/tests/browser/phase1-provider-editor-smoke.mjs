#!/usr/bin/env node
import assert from "node:assert/strict";
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { productionConsole, database, wait } from "./helpers/productionConsole.mjs";

const env = await productionConsole();
const { api, ok } = env;
const report = { task: 29, passed: false, production_router: true, checks: [] };
const responses = [];
let tab;
try {
  const password = "Phase1 Provider browser password 123";
  const access = ok(await api("POST", "/api/auth/bootstrap", { password }), "bootstrap").access_token;
  const create = async (name, key) => ok(await api("POST", "/api/admin/provider", { name, provider_key: key, channel_type: "OPENAI", channel_config: { channel_type: "OPENAI", config: { base_url_override: "http://127.0.0.1:9/v1", use_proxy: false, generation_api_policy: { default_api: "chat_completions", disabled_apis: [] } } } }, access), "create Provider");
  const provider = await create("Phase1 Provider", "phase1-provider");
  await create("Unique Provider", "phase1-other");
  const credential = ok(await api("POST", `/api/admin/provider/${provider.id}/credentials`, { api_key: "synthetic-phase1-browser-provider-key", description: "Initial description" }, access), "create credential");
  const versionCount = () => database(env.dbPath, "import sqlite3,sys,json;c=sqlite3.connect(sys.argv[1]);print(json.dumps(c.execute('SELECT COUNT(*) FROM provider_version WHERE provider_id=?',(int(sys.argv[2]),)).fetchone()[0]))", [String(provider.id)]);
  const initialVersions = versionCount();
  tab = await env.tab(); await tab.viewport(1440, 1000); await tab.login("admin", password);
  tab.ws.addEventListener("message", event => {
    const value = JSON.parse(event.data);
    if (value.method === "Network.responseReceived") responses.push({ path: new URL(value.params.response.url).pathname, status: value.params.response.status });
  });
  await tab.navigate(`/app/admin/provider/edit/${provider.id}`);
  await tab.wait("Boolean(document.querySelector('#provider-name'))", "Provider form");
  assert.equal(await tab.eval("Boolean(document.querySelector('[id^=provider_balance_query]'))"), false);
  await tab.fill("#provider-name", "Renamed Provider");
  await tab.click("button", "Update Provider Base Info");
  await wait(async () => ok(await api("GET", `/api/admin/provider/${provider.id}`, undefined, access), "Provider readback").name === "Renamed Provider", "rename-only save");
  assert.equal(versionCount(), initialVersions);
  report.checks.push("actual rename-only updates Root without a new config version");
  await tab.fill("#provider-name", "Unique Provider");
  await tab.click("button", "Update Provider Base Info");
  await wait(async () => responses.some(item => item.path === `/api/admin/provider/${provider.id}` && item.status === 400), "duplicate Provider name rejection");
  await tab.wait("document.body.innerText.includes('Provider name already exists')", "duplicate Provider name message");
  assert.equal(ok(await api("GET", `/api/admin/provider/${provider.id}`, undefined, access), "duplicate name readback").name, "Renamed Provider");
  await tab.fill("#provider-name", "Renamed Provider");
  report.checks.push("Provider name uniqueness remains distinct from same-name consumer Keys");

  await tab.click("[role=tab]", "Credentials");
  const row = `tr[data-provider-credential-id='${credential.id}']`;
  await tab.click(`${row} button`, "Edit");
  await tab.wait("Boolean(document.querySelector('[role=dialog] input'))", "credential metadata dialog");
  const serverCredential = ok(await api("PUT", `/api/admin/provider/${provider.id}/credentials/${credential.id}`, { expected_revision: credential.revision, description: "Concurrent description", is_enabled: true }, access), "concurrent credential metadata");
  await tab.fill("[role=dialog] input", "Stale draft");
  await tab.click("[role=dialog] button", "Save Changes");
  await tab.wait(`document.querySelector(${JSON.stringify(row)})?.textContent.includes('Concurrent description')`, "CAS recovery reads current credential");
  const current = ok(await api("GET", `/api/admin/provider/${provider.id}/credentials`, undefined, access), "credential list").find(item => item.id === credential.id);
  assert.equal(current.description, "Concurrent description"); assert.equal(current.revision, serverCredential.revision);
  await tab.wait("!document.querySelector('[role=dialog]')", "metadata conflict closes old editor");
  await tab.click(`${row} button`, "Edit");
  await tab.fill("[role=dialog] input", "Explicit retry"); await tab.click("[role=dialog] button", "Save Changes");
  await wait(async () => ok(await api("GET", `/api/admin/provider/${provider.id}/credentials`, undefined, access), "credential retry").find(item => item.id === credential.id)?.description === "Explicit retry", "fresh credential CAS save");
  assert.equal(await tab.eval(`document.body.innerText.includes(${JSON.stringify(credential.key_mask)})`), true);
  report.checks.push("actual credential CAS rejects stale edit, refreshes metadata and allows explicit retry with readonly mask");
  await tab.screenshot("phase1-provider-desktop");
  await tab.viewport(390, 844);
  assert.equal(await tab.eval("document.documentElement.scrollWidth <= innerWidth"), true);
  await tab.screenshot("phase1-provider-mobile");
  assert.equal(tab.requests.some(item => item.url.includes("balance-query/options")), false);
  assert.deepEqual(tab.errors, []);
  report.checks.push("old balance form/options absent; desktop and mobile layout retained");
  report.passed = true;
} catch (error) {
  if (tab) { report.failure_url = await tab.eval("location.pathname").catch(() => null); await tab.screenshot("phase1-task29-failure").catch(() => {}); }
  throw error;
} finally {
  report.mutation_responses = responses.filter(item => item.path.startsWith("/api/admin/provider/") && item.status >= 400);
  writeFileSync(join(env.artifactDir, "phase1-task29-report.json"), JSON.stringify(report, null, 2));
  await env.close(); console.log(JSON.stringify({ ...report, artifacts: env.artifactDir }));
}
