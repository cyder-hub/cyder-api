import assert from "node:assert/strict";
import { wait } from "../helpers/cdp.mjs";

export async function management({ app, page, actors, messages: m, provider, model, report, ollamaDirectory }) {
  const admin = actors[0], manager = actors[1];
  manager.access = app.ok(await app.api("POST", "/api/auth/login/password", { username: manager.name, password: manager.password }), "current manager login").access_token;
  for (const actor of [admin, manager]) {
    await page.login(actor.name, actor.password);
    for (const [width, height] of report.viewports) {
      await page.viewport(width, height);
      for (const [path, selector] of [
        ["provider", "main table tbody tr"],
        ["dashboard", "[data-home-resource=providers]"],
        ["usage-statistics", "[data-usage-summary-value=requests]"],
        ["operation-records", "[data-audit-id]"],
        ["rate-card", "[data-rate-card-apply]"],
        [`provider/edit/${provider.id}`, "#provider-name"],
        [`model/edit/${model.id}`, "#upstream_model_name"],
      ]) {
        await page.navigate(`/app/admin/${path}`);
        await page.wait(`!!document.querySelector(${JSON.stringify(selector)})`, `${actor.role}/${path}/${width} actual management read`);
        assert.equal(await page.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true, `${actor.role}/${path}/${width} layout`);
      }
    }
    if (actor.role === "manager") {
      const before = page.requests.length;
      await page.navigate("/app/admin/user/1");
      await page.wait("location.pathname === '/app/forbidden'", "manager account management denied before dispatch");
      await page.navigate("/app/admin/user");
      await page.wait("location.pathname === '/app/admin/user' && document.body.textContent.includes('User groups')", "manager unified route lands on user groups");
      assert.equal(page.requests.slice(before).some(({ url }) => /^\/api\/admin\/user(?:[/?]|$)/.test(new URL(url).pathname)), false);
      for (const [method, path, body] of [["GET", "/api/admin/user/"], ["GET", "/api/admin/user/defaults"], ["GET", "/api/admin/performance-logs/status"], ["PUT", "/api/admin/model-diagnostics/settings", { consumer_key_id: null, expected_revision: 0 }]]) {
        assert.equal((await app.api(method, path, body, manager.access)).status, 403, `closed manager permission ${path}`);
      }
    }
    await page.navigate("/app/account"); await page.logout();
  }
  report.checks.push("admin/manager native management reads at both widths; manager account and diagnostic selection permissions denied before dispatch");

  await page.viewport(1440, 1000);
  await page.login(manager.name, manager.password);
  await page.navigate("/app/admin/provider/new");
  await page.wait("!!document.querySelector('#bootstrap-credential')", "real Provider bootstrap");
  await page.click("#channel-type");
  await page.wait("document.querySelectorAll('[role=option]').length === 19", "all current Source options");
  await page.click("[role=option]", m.providerEditPage.channel.types.OPENCODE_GO);
  await page.wait("!!document.querySelector('#channel-fixed-session')", "OpenCode Go native options");
  await page.fill("#channel-fixed-session", "browser-session");
  await page.select("#channel-type", m.providerEditPage.channel.types.COMMAND_CODE);
  assert.equal(await page.eval("!!document.querySelector('#channel-fixed-session')"), false);
  await page.select("#channel-type", "Ollama Cloud");
  await page.fill("#channel-base-url", ollamaDirectory.root);
  await page.fill("#provider-name", "Browser CRUD Source");
  await page.fill("#provider-key", "browser-crud");
  await page.fill("#bootstrap-credential", "synthetic-browser-credential");
  const createdBefore = page.requests.length;
  await page.click("button", m.providerEditPage.buttonSaveOnly);
  await page.wait("location.pathname.startsWith('/app/admin/provider/edit/')", "Provider creation retains saved identity");
  const id = Number(await page.eval("location.pathname.split('/').at(-1)"));
  assert.ok(Number.isSafeInteger(id) && id > 0);
  assert.equal(page.requests.slice(createdBefore).filter(({ method, url }) => method === "POST" && new URL(url).pathname === "/api/admin/provider/bootstrap").length, 1);
  assert.equal(await page.eval("!!document.querySelector('#bootstrap-credential')"), false);
  await page.fill("#provider-name", "Browser CRUD Source Updated");
  await page.click("button", m.providerEditPage.buttonUpdateBaseInfo);
  await wait(async () => app.ok(await app.api("GET", `/api/admin/provider/${id}`, undefined, manager.access), "updated Provider read").name === "Browser CRUD Source Updated", "real Provider update persisted");
  await page.click("[role=tab][data-provider-edit-tab=models]");
  await page.click("button", m.modelDiscovery.open);
  const discovery = "[data-model-discovery]";
  await page.wait(`!!document.querySelector('${discovery}')`, "Ollama Cloud public directory dialog");
  assert.equal(await page.eval(`!!document.querySelector('${discovery} #discovery-credential')`), false);
  await page.click(`${discovery} button`, m.modelDiscovery.read);
  const ids = ollamaDirectory.fixture.ids;
  await page.wait(`${JSON.stringify(ids)}.every(id => document.querySelector('${discovery}')?.textContent.includes(id))`, "all Ollama Cloud directory IDs");
  assert.equal(ollamaDirectory.fixture.reads, 1);
  assert.equal(await page.eval(`document.querySelectorAll('${discovery} [role=checkbox][aria-checked=true]:not(#discovery-unmatched)').length`), 0);
  await page.click(`${discovery} button`, m.modelDiscovery.selectPage);
  await page.click(`${discovery} button`, m.modelDiscovery.addSelected.replace("{count}", String(ids.length)));
  await page.wait("!!document.querySelector('[data-model-import-results]')", "Ollama Cloud import results");
  await page.click(`${discovery} button`, m.common.close);
  await page.click("button", m.providerEditPage.buttonAddModel);
  await page.wait("!!document.querySelector('#upstream_model_name')", "real physical Model editor");
  await page.fill("#upstream_model_name", "browser-crud-model");
  const modelBefore = page.requests.length;
  await page.click("[role=dialog] button", m.common.save);
  await page.wait("!document.querySelector('[role=dialog] #upstream_model_name')", "physical Model created");
  assert.equal(page.requests.slice(modelBefore).filter(({ method, url }) => method === "POST" && new URL(url).pathname === "/api/admin/model").length, 1);
  const native = app.ok(await app.api("GET", `/api/admin/provider/${id}/detail`, undefined, manager.access), "created Source detail");
  assert.equal(native.provider.channel_type, "OLLAMA_CLOUD");
  assert.equal(native.provider.channel_config.config.base_url_override, ollamaDirectory.root);
  assert.ok(native.models.some(value => value.public_name === "browser-crud-model"));
  for (const upstreamId of ids) {
    assert.ok(native.models.some(value => value.upstream_model_name === upstreamId && value.public_name === upstreamId));
  }
  await page.click("[role=tab]", m.providerEditPage.tabs.patch);
  const label = m.requestPatchVariant.contracts.CHAT_COMPLETIONS;
  await page.wait(`!![...document.querySelectorAll('article')].find(node => [...node.querySelectorAll('header [data-slot=badge]')].some(item => item.textContent.trim() === ${JSON.stringify(label)}))`, "native Patch contract groups");
  await page.eval(`document.querySelectorAll('article').forEach(node => { if ([...node.querySelectorAll('header [data-slot=badge]')].some(item => item.textContent.trim() === ${JSON.stringify(label)})) node.setAttribute('data-browser-contract','chat'); })`);
  await page.click("[data-browser-contract=chat] header button");
  await page.wait("!!document.querySelector('[data-slot=drawer-content] input')", "native Patch Variant editor");
  await page.eval("[...document.querySelectorAll('[role=dialog]')].at(-1).setAttribute('data-browser-variant','')");
  await page.fill("[data-browser-variant] input", "browser-patch");
  await page.click("[data-browser-variant] button", m.requestPatchVariant.actions.addRule);
  await page.wait("document.querySelectorAll('[role=dialog]').length === 2", "native Patch Rule editor");
  await page.eval("[...document.querySelectorAll('[role=dialog]')].at(-1).setAttribute('data-browser-rule','')");
  await page.fill("[data-browser-rule] input", "x-browser-proof");
  await page.fill("[data-browser-rule] textarea", '"proof"');
  await page.click("[data-browser-rule] button", m.common.save);
  await page.wait("!document.querySelector('[data-browser-rule]')", "local rule draft accepted");
  const patchBefore = page.requests.length;
  await page.click("[data-browser-variant] button", m.common.save);
  await page.wait("!document.querySelector('[data-browser-variant]')", "direct Patch save completed");
  const patchPath = `/api/admin/provider/${id}/request-patches`;
  assert.equal(page.requests.slice(patchBefore).filter(({ method, url }) => method === "POST" && new URL(url).pathname === patchPath).length, 1);
  const patches = app.ok(await app.api("GET", patchPath, undefined, manager.access), "saved Patch list");
  assert.equal(patches.variants.length, 1);
  assert.equal(patches.variants[0].variant.current_suffix, "browser-patch");
  assert.equal(patches.variants[0].rules.length, 1);
  await page.click("[data-browser-contract=chat] button", m.requestPatchVariant.actions.deleteConfiguration);
  await page.wait("!!document.querySelector('[role=alertdialog]')", "ordinary Patch delete confirmation");
  await page.click("[role=alertdialog] button", m.common.delete);
  await wait(async () => app.ok(await app.api("GET", patchPath, undefined, manager.access), "deleted Patch list").variants.length === 0, "native Patch configuration deleted");
  app.ok(await app.api("DELETE", `/api/admin/provider/${id}`, undefined, manager.access), "delete browser Source");
  assert.equal((await app.api("GET", `/api/admin/provider/${id}`, undefined, manager.access)).status, 404);
  await page.navigate("/app/admin/operation-records");
  await page.wait("!!document.querySelector('[data-audit-id]')", "actual result records");
  await page.click("[data-audit-id] button");
  await page.wait("!!document.querySelector('[data-audit-detail] [data-audit-result]')", "native audit detail");
  assert.equal(await page.eval("document.querySelector('[data-audit-detail]').textContent.includes('synthetic-browser-credential')"), false);
  await page.screenshot("management-audit-desktop");
  await page.navigate("/app/account"); await page.logout();
  report.checks.push("19 Sources; real manager Ollama Cloud bootstrap/update, anonymous directory with all IDs, explicit import, physical Model creation, direct Patch create/delete, Source deletion and saved safe audit detail");
}
