import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED,
  COST_ANALYSIS_PROJECTION_REBUILD_INTERRUPTED,
  claimCostAnalysisRecoveryNotice,
  requiresCostAnalysisProjectionUpgrade,
  resetCostAnalysisRecoveryNotice,
} from "../src/services/costAnalysisRecoveryNotice.ts";

const ROOT = new URL("../", import.meta.url);
const source = (path) => readFile(new URL(path, ROOT), "utf8");

function projectionStatus(overrides = {}) {
  return {
    mode: "READY",
    health: "HEALTHY",
    active_epoch: 1,
    last_success_at: null,
    last_reconciliation_at: null,
    last_rebuild_started_at: null,
    last_rebuild_completed_at: null,
    last_observed_pending: 0,
    last_observed_scanned: 0,
    last_observed_repaired: 0,
    last_observed_failed: 0,
    consecutive_failures: 0,
    last_safe_error_code: null,
    freshness: {
      source_watermark_at: null,
      projected_watermark_at: null,
      freshness_lag_ms: 0,
      generated_at: Date.now(),
    },
    ...overrides,
  };
}

test("only the exact schema-upgrade state claims one recovery notice", () => {
  const upgrade = projectionStatus({
    mode: "REBUILD_FAILED",
    health: "DEGRADED",
    last_safe_error_code: COST_ANALYSIS_PROJECTION_SCHEMA_UPGRADE_REQUIRED,
  });

  assert.equal(requiresCostAnalysisProjectionUpgrade(projectionStatus()), false);
  assert.equal(
    requiresCostAnalysisProjectionUpgrade(
      projectionStatus({
        mode: "REBUILD_FAILED",
        health: "DEGRADED",
        last_safe_error_code: "REBUILD_STORAGE_FAILED",
      }),
    ),
    false,
  );
  assert.equal(requiresCostAnalysisProjectionUpgrade(upgrade), true);

  const interrupted = projectionStatus({
    mode: "REBUILD_FAILED",
    health: "DEGRADED",
    last_safe_error_code: COST_ANALYSIS_PROJECTION_REBUILD_INTERRUPTED,
  });
  assert.equal(requiresCostAnalysisProjectionUpgrade(interrupted), false);

  resetCostAnalysisRecoveryNotice();
  assert.equal(claimCostAnalysisRecoveryNotice(upgrade), true);
  assert.equal(claimCostAnalysisRecoveryNotice(upgrade), false);
  resetCostAnalysisRecoveryNotice();
  assert.equal(claimCostAnalysisRecoveryNotice(interrupted), true);
});

test("the console prompt navigates to an explicit Settings rebuild workflow", async () => {
  const [app, notice, page, section, service] = await Promise.all([
    source("src/App.vue"),
    source("src/components/manager/CostAnalysisRecoveryNotice.vue"),
    source("src/pages/settings/SettingsPage.vue"),
    source("src/pages/settings/components/SettingsCostAnalysisSection.vue"),
    source("src/services/costAnalysis.ts"),
  ]);

  assert.match(app, /<CostAnalysisRecoveryNotice/);
  assert.match(notice, /claimCostAnalysisRecoveryNotice\(status\)/);
  assert.match(notice, /name: "Settings", hash: "#cost-analysis"/);
  assert.doesNotMatch(notice, /rebuildCostAnalysisProjection/);
  assert.doesNotMatch(notice, /localStorage|sessionStorage/);
  assert.match(page, /<SettingsCostAnalysisSection/);
  assert.match(page, /"#cost-analysis"/);
  assert.match(section, /rebuildCostAnalysisProjection\(\{\}, rebuildController\.signal\)/);
  assert.match(section, /status\.value\?\.mode !== "REBUILDING"/);
  assert.match(section, /setTimeout\(\(\) => void loadStatus\(false\), POLL_INTERVAL_MS\)/);
  assert.match(service, /COST_ANALYSIS_BASE\}\/rebuild/);
});

test("English and Chinese explain clean installs and manual upgrade rebuilds", async () => {
  const [english, chinese] = await Promise.all([
    source("src/i18n/locales/en/messages.json").then(JSON.parse),
    source("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);
  for (const messages of [english, chinese]) {
    assert.ok(messages.settingsPage.costAnalysis.readyDescription);
    assert.ok(messages.settingsPage.costAnalysis.upgradeRequired);
    assert.ok(messages.settingsPage.costAnalysis.notice.openSettings);
    assert.ok(messages.settingsPage.costAnalysis.confirm.action);
  }
});
