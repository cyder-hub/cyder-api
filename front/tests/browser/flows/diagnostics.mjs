import assert from "node:assert/strict";
import { wait } from "../helpers/cdp.mjs";

export async function diagnostics({ app, page, actors, messages: m, provider, model, consumerKey, report }) {
  const admin = actors[0], manager = actors[1];
  await page.viewport(1440, 1000);
  await page.login(admin.name, admin.password);
  await page.navigate("/app/admin/settings#model-diagnostics");
  await page.wait("!!document.querySelector('#diagnostic-consumer-key')", "admin diagnostic consumer selector");
  await page.click("#diagnostic-consumer-key");
  await page.wait("[...document.querySelectorAll('[role=option]')].some(node => node.textContent.includes('Alice joint Key'))", "admin own/other consumer Key options");
  const option = await page.eval("[...document.querySelectorAll('[role=option]')].find(node => node.textContent.includes('Alice joint Key')).textContent.trim()");
  await page.click("[role=option]", option);
  await page.click("#model-diagnostics button", m.common.save);
  await wait(async () => app.ok(await app.api("GET", "/api/admin/model-diagnostics/settings", undefined, admin.access), "saved consumer setting").default_api_key_id === consumerKey.id, "selected consumer Key persisted");
  await page.navigate("/app/account"); await page.logout();
  await page.login(manager.name, manager.password);
  const before = page.requests.length;
  await page.navigate(`/app/admin/provider/edit/${provider.id}`);
  await page.wait("!!document.querySelector('#provider-name')", "manager diagnostic Source");
  await page.click("[role=tab]", m.providerEditPage.tabs.models);
  const quick = `[data-model-id="${model.id}"] [data-diagnostic-status]`;
  await page.wait(`!!document.querySelector(${JSON.stringify(quick)})`, "current model diagnostic control");
  await page.click(quick);
  await page.wait(`document.querySelector(${JSON.stringify(quick)})?.getAttribute('data-diagnostic-status') === 'success'`, "formal diagnostic executes through real gateway");
  const requests = page.requests.slice(before);
  assert.equal(requests.filter(({ method, url }) => method === "POST" && new URL(url).pathname === `/api/admin/provider/${provider.id}/diagnostics/execute`).length, 1);
  assert.equal(requests.some(({ url }) => /\/api\/admin\/user(?:[/?]|$)|\/api\/admin\/.*key.*options/.test(url)), false, "manager runs selected consumer without general User/Key reads");
  const owned = app.ok(await app.api("GET", "/api/me/request-records", undefined, actors[2].access), "selected consumer evidence");
  assert.ok(owned.items.length >= 7);
  await page.viewport(390, 844);
  assert.equal(await page.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true);
  await page.screenshot("manager-diagnostic-mobile");
  await page.navigate("/app/account"); await page.logout();
  report.checks.push("admin selects real consumer Key; manager formal quick diagnostic runs once through gateway and persists consumer-owned evidence without User/Key option reads");
}
