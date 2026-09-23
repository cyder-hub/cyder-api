import test from "node:test";
import assert from "node:assert/strict";
import {
  createScheduleDraft, formatDateLabel, nextRuleKey, parseClock, toSchedulePayload,
  toggleExcludedDate, toggleIncludedDate, validateScheduleDraft, validCalendarDate,
} from "../src/pages/pricing-schedule/composables/scheduleEditor.ts";

function validDraft() {
  const draft = createScheduleDraft();
  draft.name = "Business schedule";
  draft.timezone = "Asia/Shanghai";
  draft.rules[0].name = "Business hours";
  return draft;
}

test("one day condition supports multiple same-day intervals, including an end at 24:00", () => {
  const draft = validDraft();
  draft.rules[0].intervals[0].end = "12:00";
  draft.rules[0].intervals.push({ start: "13:00", end: "24:00" });
  const payload = toSchedulePayload(draft);
  assert.deepEqual(payload.rules[0].intervals, [
    { start_minute: 540, end_minute: 720 },
    { start_minute: 780, end_minute: 1440 },
  ].sort((a, b) => a.start_minute - b.start_minute));
  assert.equal(parseClock("24:00"), null);
  assert.equal(parseClock("24:00", true), 1440);
  assert.equal(parseClock("24:01", true), null);
  assert.deepEqual(validateScheduleDraft(draft), []);
  draft.rules[0].intervals[0].start = "24:00";
  assert.ok(validateScheduleDraft(draft).some((issue) => issue.code === "interval"));
  draft.rules[0].intervals[0].start = "13:00";
  draft.rules[0].intervals[0].end = "14:00";
  assert.ok(validateScheduleDraft(draft).some((issue) => issue.code === "overlap"));
});

test("include and exclude pickers toggle discrete dates and preserve year across time zones", () => {
  const draft = validDraft();
  assert.equal(toggleIncludedDate(draft, "2026-12-31", "rule_1"), "added");
  assert.equal(toggleIncludedDate(draft, "2027-01-01", "rule_1"), "added");
  assert.equal(toggleIncludedDate(draft, "2026-02-28", "rule_1"), "added");
  assert.deepEqual(draft.include_dates.map((entry) => entry.date), ["2026-02-28", "2026-12-31", "2027-01-01"]);
  assert.equal(toggleIncludedDate(draft, "2026-02-28", "rule_1"), "removed");
  draft.rules.push({ rule_key: "rule_2", name: "Weekend", day_kind: "SATURDAY_AND_SUNDAY", intervals: [{ start: "00:00", end: "24:00" }] });
  assert.equal(toggleIncludedDate(draft, "2026-12-31", "rule_2"), "conflict");
  assert.equal(draft.include_dates.find((entry) => entry.date === "2026-12-31").rule_key, "rule_1");
  toggleExcludedDate(draft, "2026-12-31");
  assert.deepEqual(draft.exclude_dates, ["2026-12-31"]);
  assert.equal(toSchedulePayload(draft).include_dates[0].date, "2026-12-31");
  assert.equal(toSchedulePayload(draft).exclude_dates[0], "2026-12-31");
  toggleExcludedDate(draft, "2026-12-31");
  assert.deepEqual(draft.exclude_dates, []);
  assert.equal(formatDateLabel("2027-01-01", "en-US"), "2027-01-01 Fri");
  assert.equal(formatDateLabel("2027-01-01", "zh-CN"), "2027-01-01 星期五");
  assert.equal(validCalendarDate("2028-02-29"), true);
  assert.equal(validCalendarDate("2027-02-29"), false);
});

test("deleting referenced rules and malformed or conflicting dates block payload creation", () => {
  const draft = validDraft();
  toggleIncludedDate(draft, "2026-10-01", "rule_1");
  draft.rules.splice(0, 1);
  assert.ok(validateScheduleDraft(draft).some((issue) => issue.path === "include_dates.0" && issue.code === "missingRule"));
  assert.equal(toSchedulePayload(draft), null);
  draft.rules.push({ rule_key: "rule_1", name: "Restored", day_kind: "EVERY_DAY", intervals: [{ start: "00:00", end: "24:00" }] });
  draft.include_dates.push({ date: "2026-10-01", rule_key: "other" });
  assert.ok(validateScheduleDraft(draft).some((issue) => issue.code === "conflictingDate"));
  draft.include_dates.pop();
  draft.exclude_dates.push("2026-02-30");
  assert.ok(validateScheduleDraft(draft).some((issue) => issue.code === "date"));
  draft.exclude_dates = [];
  draft.timezone = "Unknown/Nowhere";
  assert.ok(validateScheduleDraft(draft).some((issue) => issue.code === "timezone"));
  draft.timezone = "UTC";
  draft.rules[0].rule_key = "Rule 1";
  assert.ok(validateScheduleDraft(draft).some((issue) => issue.code === "ruleKey"));
  assert.equal(nextRuleKey([{ ...draft.rules[0], rule_key: "rule_1" }]), "rule_2");
});
