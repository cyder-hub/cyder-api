import assert from "node:assert/strict";
import { wait } from "../helpers/cdp.mjs";

export async function tableScrolling({ app, page, actors, provider, model, card, proxy, report }) {
  const manager = actors[1];
  const recordsBefore = app.ok(await app.api("GET", "/api/me/request-records", undefined, actors[2].access), "owned records before table requests").total;
  for (let index = 0; index < 24; index++) {
    app.ok(await app.api("POST", "/api/admin/model", { provider_id: provider.id, public_name: `browser-table-${index}`, upstream_model_name: `browser-table-${index}`, capabilities: ["CONVERSATION"], is_enabled: true, direct_access_enabled: true, billing_profiles: [] }, manager.access), "native table physical Model");
    app.ok(await app.api("POST", "/api/admin/logical_model", { public_name: `browser-logical-${index}`, target_model_id: model.id, is_enabled: true, capability_policy: { mode: "FOLLOW_TARGET" } }, manager.access), "native table Logical Model");
    app.ok(await app.api("POST", "/api/admin/rate-card", { name: `Browser table card ${index}`, scene: card.scene, currency_code: card.currency_code, effective_from: Date.now() + 60_000, pricing: card.versions[0].pricing }, manager.access), "native table Rate Card");
    const response = await proxy("browser table request");
    assert.equal(response.status, 200); await response.json();
  }
  await wait(async () => app.ok(await app.api("GET", "/api/me/request-records", undefined, actors[2].access), "real browser table records").total === recordsBefore + 24, "table evidence persisted");
  await page.login(manager.name, manager.password);
  const samples = [];
  for (const path of ["model", "logical-model", "rate-card", "record"]) {
    await page.viewport(1440, 900);
    await page.navigate(`/app/admin/${path}`);
    await page.wait("document.querySelectorAll('[data-scroll-owner=table] tbody tr').length >= 20", `${path} actual full table rows`);
    const metrics = await page.eval(`(() => {
      const table = document.querySelector('[data-scroll-owner=table]'), header = table.querySelector('[data-sticky=true]');
      table.scrollTop = table.scrollHeight; table.scrollLeft = table.scrollWidth;
      return { path: ${JSON.stringify(path)}, rows: table.querySelectorAll('tbody tr').length, overflowY: getComputedStyle(table).overflowY, sticky: getComputedStyle(header).position, scrollTop: table.scrollTop, pageScrolls: document.querySelector("[data-page-scroll-root]").scrollHeight > document.querySelector("[data-page-scroll-root]").clientHeight + 1, fits: document.documentElement.scrollWidth <= innerWidth + 1 };
    })()`);
    assert.equal(metrics.overflowY, "auto");
    assert.equal(metrics.sticky, "sticky");
    assert.ok(metrics.scrollTop > 0, `${path} owns scrolling: ${JSON.stringify(metrics)}`);
    assert.equal(metrics.pageScrolls, false, `${path} has no second vertical page owner`);
    assert.equal(metrics.fits, true);
    await page.viewport(390, 844);
    await page.navigate(`/app/admin/${path}`);
    const expected = path === "model" ? "browser-table-" : path === "logical-model" ? "browser-logical-" : path === "rate-card" ? "Browser table card" : "joint-provider";
    await page.wait(`document.body.innerText.includes(${JSON.stringify(expected)})`, `${path} mobile primary content reachable`);
    assert.equal(await page.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true);
    await page.screenshot(`table-${path}-mobile`);
    samples.push(metrics);
  }
  await page.navigate("/app/account"); await page.logout();
  report.table_scrolling = samples;
  report.checks.push("24 real native Models/Logical Models/Rate Cards/requests; four actual tables own scroll with sticky headers; mobile content reachable without document overflow");
}
