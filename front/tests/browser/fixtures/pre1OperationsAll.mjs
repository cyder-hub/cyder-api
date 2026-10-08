import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { root } from "../helpers/productionConsole.mjs";

// Four focused scenarios retain independent fixtures. The final joint scenario
// joins proxy/financial evidence, notification faults and all three identities
// in one ordinary product/database; native dual-DB/TLS runtime tests complement it.
export function runAllOperationsSmoke() {
  const artifactDir = mkdtempSync(join(tmpdir(), "cyder-pre1-operations-all-"));
  const sections = [];
  for (const section of ["audit", "statistics", "settings", "events", "joint"]) {
    const result = spawnSync(process.execPath, [join(root, "front/tests/browser/pre1-operations-smoke.mjs"), "--section", section], { cwd: root, encoding: "utf8", timeout: 180_000, maxBuffer: 4 * 1024 * 1024 });
    writeFileSync(join(artifactDir, `${section}.log`), `${result.stdout ?? ""}${result.stderr ?? ""}`, { mode: 0o600 });
    assert.equal(result.status, 0, `${section} production browser gate: ${result.stderr?.slice(-1500) ?? result.error?.message}`);
    const reports = (result.stdout ?? "").split("\n").filter(line => line.startsWith("{"));
    const report = JSON.parse(reports.at(-1));
    assert.equal(report.result, "passed");
    sections.push({ section, report });
    console.log(JSON.stringify({ section, result: "passed", artifactDir: report.artifactDir }));
  }
  const report = { result: "passed", sections, artifactDir, production_router: true, million_scale_validation: "SKIPPED_NOT_REQUIRED" };
  writeFileSync(join(artifactDir, "all-browser-report.json"), JSON.stringify(report, null, 2), { mode: 0o600 });
  console.log(JSON.stringify(report));
}
