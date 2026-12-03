import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { gunzipSync } from "node:zlib";
import { wait } from "../helpers/cdp.mjs";

export async function performance({ app, page, actors, messages: m, report }) {
  const text = m.performanceLogs, admin = actors[0];
  await page.viewport(1440, 1000);
  await page.login(admin.name, admin.password);
  await page.navigate("/app/admin/settings#performance-logs");
  await page.wait(`document.querySelector('[data-performance-logs]')?.textContent.includes(${JSON.stringify(text.collector.RUNNING)})`, "supervised persistent collector status");
  const before = page.requests.filter(item => item.url.includes("/performance-logs/status")).length;
  await page.click("[data-performance-logs] button", m.common.refresh);
  await page.wait(`!![...document.querySelectorAll('[data-performance-logs] button')].find(node => node.textContent.trim() === ${JSON.stringify(m.common.refresh)} && !node.disabled)`, "explicit status refresh completes");
  assert.equal(page.requests.filter(item => item.url.includes("/performance-logs/status")).length, before + 1);
  await page.select("#performance-log-range", text.presets.CUSTOM);
  await page.wait("!!document.querySelector('#performance-log-from')", "custom UTC range");
  await page.fill("#performance-log-from", "2026-10-12T12:00");
  await page.fill("#performance-log-to", "2026-10-12T11:00");
  await page.click("[data-performance-logs] button", text.download);
  await page.wait(`document.querySelector('[data-performance-logs]')?.textContent.includes(${JSON.stringify(text.errors.INVALID_RANGE)})`, "invalid range rejected locally");
  await page.select("#performance-log-range", text.presets.WEEK);
  await page.send("Browser.setDownloadBehavior", { behavior: "allow", downloadPath: app.artifactDir });
  await page.click("[data-performance-logs] button", text.download);
  await page.wait(`document.querySelector('[data-performance-logs]')?.textContent.includes(${JSON.stringify(text.saved)})`, "real performance download saved");
  let download;
  await wait(() => { download = readdirSync(app.artifactDir).find(name => /^cyder-performance-\d+-\d+\.jsonl\.gz$/.test(name)); return !!download; }, "gzip performance export downloaded");
  const lines = gunzipSync(readFileSync(join(app.artifactDir, download))).toString("utf8").trim().split("\n").map(line => JSON.parse(line));
  assert.equal(lines.at(-1).kind, "EXPORT_COMPLETE");
  for (const [width, height] of report.viewports) {
    await page.viewport(width, height); await page.navigate("/app/admin/settings#performance-logs");
    await page.wait("!!document.querySelector('[data-performance-logs]')", "responsive performance controls");
    await page.select("#performance-log-range", text.presets.CUSTOM);
    await page.wait("!document.querySelector('[role=option]')", "range selection closed");
    assert.equal(await page.eval("document.documentElement.scrollWidth <= innerWidth + 1"), true);
  }
  await page.navigate("/app/account"); await page.logout();
  await page.login(actors[1].name, actors[1].password);
  const managerBefore = page.requests.length;
  await page.navigate("/app/admin/settings#performance-logs");
  await page.wait("!!document.querySelector('#fx-rate')", "manager allowed settings projection");
  assert.equal(await page.eval("!!document.querySelector('[data-performance-logs], #model-diagnostics')"), false);
  assert.equal(page.requests.slice(managerBefore).some(item => item.url.includes("/performance-logs/")), false);
  await page.navigate("/app/account"); await page.logout();
  report.checks.push("persistent performance collector; one explicit status refresh, local UTC validation, real completed gzip export; responsive admin controls hidden from manager without requests");
}
