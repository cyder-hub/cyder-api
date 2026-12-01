import assert from "node:assert/strict";
import { delay } from "../helpers/cdp.mjs";

export async function statistics({ app, page, actors, messages: m, report }) {
  await page.viewport(1440, 1000); await page.login(actors[0].name, actors[0].password);
  const business = item => /\/api\/(?:admin|me)(?:\/|$)/.test(new URL(item.url).pathname) && !item.url.includes("/performance-events");
  for (const [path, selector] of [["/app/account", "[data-self-home]"], ["/app/account/statistics", "[data-self-statistics-totals]"], ["/app/admin/dashboard", "[data-home-resource=providers] span"], ["/app/admin/usage-statistics", "[data-usage-summary-value=requests]"]]) {
    await page.navigate(path);
    await page.wait(`!!document.querySelector(${JSON.stringify(selector)}) && !document.querySelector('[data-slot=skeleton]')`, "native statistics initial facts");
    await delay(300);
    const before = page.requests.filter(business).length;
    await page.send("Emulation.setVirtualTimePolicy", { policy: "pause" });
    const complete = page.eval("new Promise(resolve => setTimeout(resolve, 65000))");
    await page.send("Emulation.setVirtualTimePolicy", { policy: "pauseIfNetworkFetchesPending", budget: 65010 });
    await complete;
    await page.send("Emulation.setVirtualTimePolicy", { policy: "advance" });
    assert.equal(page.requests.filter(business).length, before, `${path} does not poll retained business data`);
    await page.eval("window.dispatchEvent(new Event('focus')); document.dispatchEvent(new Event('visibilitychange'))");
    await delay(300);
    assert.equal(page.requests.filter(business).length, before, `${path} same-identity focus verifies without business refresh`);
  }
  const analysisBefore = page.requests.filter(item => new URL(item.url).pathname === "/api/admin/statistics/analysis").length;
  assert.equal(analysisBefore, 0, "quality histograms remain lazy before expansion");
  await page.click("[data-usage-performance-value=duration] button");
  await page.wait("!!document.querySelector('[data-usage-analysis]') && !document.querySelector('[data-usage-analysis] [data-slot=skeleton]')", "native histogram analysis");
  assert.equal(page.requests.filter(item => new URL(item.url).pathname === "/api/admin/statistics/analysis").length, 1);
  assert.ok(await page.eval("document.querySelector('[data-usage-analysis]').textContent.includes('P95') && document.querySelector('[data-usage-analysis]').textContent.includes('P99')"));
  await page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape" });
  await page.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Escape", code: "Escape" });
  await page.wait("!document.querySelector('[data-state=open] [data-usage-analysis]')", "histogram popover dismissed");
  await page.select("[data-statistics-time-select]", m.adminStatistics.presets.LAST_SEVEN_DAYS);
  await page.wait("!!document.querySelector('[data-usage-summary-value=requests]')", "new management time preset facts");
  await page.click("[data-usage-filters] button", m.adminStatistics.views.COMPONENT);
  await page.wait("!document.querySelector('[data-usage-summary-value=success]') && !!document.querySelector('[data-usage-summary-value=requests]')", "component and whole-request views differ");
  await page.viewport(390, 844);
  assert.equal(await page.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true);
  await page.screenshot("statistics-component-mobile");
  await page.navigate("/app/account"); await page.logout();
  report.checks.push("four current statistics pages make no timed/focus business rereads; native lazy P95/P99 analysis; seven-day time change and distinct Component view on mobile");
}
