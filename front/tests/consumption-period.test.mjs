import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import {
  buildConsumptionPeriodRange,
  consumptionPeriodScope,
  createConsumptionLoadGate,
} from "../src/composables/useConsumptionPeriod.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

test("consumption periods use local calendar boundaries and half-open ranges", () => {
  const now = new Date(2026, 8, 15, 13, 45, 12, 345);

  const today = buildConsumptionPeriodRange("today", now);
  assert.equal(today.interval, "hour");
  assert.equal(today.start.getHours(), 0);
  assert.equal(today.start.getMinutes(), 0);
  assert.equal(today.end.getTime(), now.getTime());

  const yesterday = buildConsumptionPeriodRange("yesterday", now);
  assert.equal(yesterday.end.getTime(), today.start.getTime());
  assert.equal(yesterday.start.getDate(), 14);
  assert.equal(yesterday.interval, "hour");

  const last7 = buildConsumptionPeriodRange("last7", now);
  assert.equal(last7.interval, "day");
  assert.equal(last7.end.getTime(), now.getTime());
  assert.equal(last7.start.getDate(), 9);

  const previousMonth = buildConsumptionPeriodRange("previousMonth", now);
  assert.equal(previousMonth.start.getTime(), new Date(2026, 7, 1).getTime());
  assert.equal(previousMonth.end.getTime(), new Date(2026, 8, 1).getTime());
  assert.ok(previousMonth.start < previousMonth.end);
});

test("consumption period boundaries retain DST transitions in local time", () => {
  const previousTimezone = process.env.TZ;
  try {
    process.env.TZ = "America/New_York";
    const now = new Date(2026, 10, 2, 12, 0, 0, 0);
    const range = buildConsumptionPeriodRange("yesterday", now);
    assert.equal(range.start.getHours(), 0);
    assert.equal(range.end.getHours(), 0);
    assert.equal(range.end.getTime() - range.start.getTime(), 25 * 60 * 60 * 1000);
  } finally {
    if (previousTimezone === undefined) delete process.env.TZ;
    else process.env.TZ = previousTimezone;
  }
});

test("period summary scope preserves exact bounds and independent filters", () => {
  const range = buildConsumptionPeriodRange("last30", new Date(2026, 8, 15, 13, 45, 12, 345));
  assert.deepEqual(
    consumptionPeriodScope(range, "Asia/Shanghai", { provider_id: 7, api_key_id: 91 }),
    {
      range: {
        start_time: range.start.getTime(),
        end_time: range.end.getTime(),
      },
      timezone: "Asia/Shanghai",
      filters: { provider_id: 7, api_key_id: 91 },
    },
  );
});

test("a later consumption load invalidates an older response", () => {
  const gate = createConsumptionLoadGate();
  const first = gate.begin();
  const second = gate.begin();
  assert.equal(gate.isCurrent(first), false);
  assert.equal(gate.isCurrent(second), true);
});
