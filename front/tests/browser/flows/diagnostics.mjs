import assert from "node:assert/strict";

export async function diagnostics({ app, page, actors, provider, model, report }) {
  const admin = actors[0], manager = actors[1];
  await page.viewport(1440, 1000);
  for (const [method, access] of [["GET", manager.access], ["PUT", admin.access]]) {
    const response = await fetch(new URL("/api/admin/model-diagnostics/settings", app.base), {
      method, headers: { Authorization: `Bearer ${access}`, Origin: app.base },
    });
    assert.equal(response.status, 404);
  }
  await page.login(manager.name, manager.password);
  const before = page.requests.length;
  await page.navigate(`/app/admin/provider/edit/${provider.id}`);
  await page.wait("!!document.querySelector('#provider-name')", "manager diagnostic Source");
  await page.click("[role=tab][data-provider-edit-tab=models]");
  const quick = `[data-model-id="${model.id}"] [data-diagnostic-status]`;
  await page.wait(`!!document.querySelector(${JSON.stringify(quick)})`, "current model diagnostic control");
  await page.click(quick);
  await page.wait(`document.querySelector(${JSON.stringify(quick)})?.getAttribute('data-diagnostic-status') === 'success'`, "formal diagnostic executes through real gateway");
  const requests = page.requests.slice(before);
  assert.equal(requests.filter(({ method, url }) => method === "POST" && new URL(url).pathname === `/api/admin/provider/${provider.id}/diagnostics/execute`).length, 1);
  assert.equal(requests.some(({ url }) => /\/api\/admin\/user(?:[/?]|$)|\/api\/admin\/.*key.*options/.test(url)), false, "manager runs without general User/Key reads");
  await page.viewport(390, 844);
  assert.equal(await page.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true);
  await page.screenshot("manager-diagnostic-mobile");
  await page.navigate("/app/account"); await page.logout();
  report.checks.push("retired settings GET and PUT return 404; manager formal quick diagnostic executes once with no User or Key options requests");
}
