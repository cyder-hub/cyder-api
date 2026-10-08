import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

const ROOT = new URL("../", import.meta.url);
const source = (path) => readFile(new URL(path, ROOT), "utf8");

test("shared foundation uses Reka OTP, collapsible, progress, skeleton, and pagination primitives", async () => {
  const [otp, slot, collapsible, progress, skeleton, pagination, workbench] =
    await Promise.all([
      source("src/components/ui/input-otp/InputOTP.vue"),
      source("src/components/ui/input-otp/InputOTPSlot.vue"),
      source("src/components/ui/collapsible/Collapsible.vue"),
      source("src/components/ui/progress/Progress.vue"),
      source("src/components/ui/skeleton/Skeleton.vue"),
      source("src/components/ui/pagination/Pagination.vue"),
      source("src/pages/record/components/payload/PayloadAnalysisWorkbench.vue"),
    ]);
  assert.match(otp, /PinInputRoot/);
  assert.match(slot, /PinInputInput/);
  assert.match(collapsible, /CollapsibleRoot/);
  assert.match(progress, /ProgressRoot/);
  assert.match(skeleton, /animate-pulse/);
  assert.match(pagination, /PaginationRoot/);
  assert.match(workbench, /<Progress/);
  assert.match(workbench, /<ProgressIndicator/);
});

test("current cost operations and Logical availability stay concise", async () => {
  const [cost, availability] = await Promise.all([
    source("src/components/CostAnalysisMaintenance.vue"),
    source("src/pages/logical-model/components/LogicalAvailabilityDrawer.vue"),
  ]);
  assert.match(cost, /runCostAnalysisReconciliation/);
  assert.match(cost, /startCostAnalysisUsdBackfill/);
  assert.doesNotMatch(cost, /<details|<summary/);
  assert.doesNotMatch(availability, /<details|<summary/);
  assert.match(availability, /logical_model\.operations/);
});
