import test from "node:test";
import assert from "node:assert/strict";
import {
  committedScheduleId, isScheduleRevisionConflict, localDateTime, parseLocalDateTime,
  defaultScheduleEffectiveFrom, parseFutureScheduleEffectiveFrom,
  scheduleDraftFromVersion, scheduleVersionPhase, sortScheduleVersions, scheduleEditingBase, scheduleVersionEffectiveFrom, normalizedScheduleName,
} from "../src/pages/pricing-schedule/composables/schedulePageState.ts";

const first = {
  id: 101, effective_from: 1, cancelled_at: null,
  payload: {
    timezone: "Asia/Shanghai",
    rules: [{ rule_key: "business", name: "Business", day_kind: "MONDAY_TO_FRIDAY", intervals: [{ start_minute: 540, end_minute: 720 }, { start_minute: 780, end_minute: 1440 }] }],
    include_dates: [{ date: "2026-12-31", rule_key: "business" }], exclude_dates: ["2027-01-01"],
  },
};
const future = { ...first, id: 102, effective_from: Date.now() + 86_400_000, payload: structuredClone(first.payload) };
const detail = {
  id: 10, name: "Schedule", description: "Description", effective_version_id: 101, future_version_id: 102,
  versions: [first, future],
};

test("saved schedule receipts retain only a verified identity and never imply a fresh create", () => {
  const error = { isAxiosError: true, response: { status: 503, data: {
    code: 1202, symbol: "RUNTIME_SYNC_FAILED", committed: true, resource: { type: "PRICING_SCHEDULE", id: 10 },
  } } };
  assert.equal(committedScheduleId(error), 10);
  for (const id of [0, -1, "10", null, 1.5, Number.MAX_SAFE_INTEGER + 1]) {
    const copy = structuredClone(error); copy.response.data.resource.id = id;
    assert.equal(committedScheduleId(copy), null);
  }
  for (const [key, value] of [["committed", false], ["code", 1001], ["symbol", "OTHER"]]) {
    const copy = structuredClone(error); copy.response.data[key] = value;
    assert.equal(committedScheduleId(copy), null);
  }
  const wrong = structuredClone(error); wrong.response.data.resource.type = "MODEL";
  assert.equal(committedScheduleId(wrong), null);
});

test("version reuse deep-copies all rule intervals and discrete dates without shifting years", () => {
  const draft = scheduleDraftFromVersion(detail, first);
  assert.deepEqual(draft.rules[0].intervals, [{ start: "09:00", end: "12:00" }, { start: "13:00", end: "24:00" }]);
  assert.deepEqual(draft.include_dates, [{ date: "2026-12-31", rule_key: "business" }]);
  draft.rules[0].intervals[0].start = "10:00";
  draft.include_dates[0].date = "2028-02-29";
  draft.exclude_dates.push("2027-01-02");
  assert.equal(first.payload.rules[0].intervals[0].start_minute, 540);
  assert.equal(first.payload.include_dates[0].date, "2026-12-31");
  assert.deepEqual(first.payload.exclude_dates, ["2027-01-01"]);
});

test("version labels use the server-selected effective version, not the latest-created version", () => {
  assert.equal(scheduleVersionPhase(detail, first), "CURRENT");
  assert.equal(scheduleVersionPhase(detail, future), "FUTURE");
  assert.equal(scheduleVersionPhase({ ...detail, effective_version_id: 102, future_version_id: null }, first), "HISTORICAL");
  assert.equal(scheduleVersionPhase(detail, { ...future, cancelled_at: Date.now() }), "CANCELLED");
});

test("CAS conflict recognition is exact and local version times parse as instants", () => {
  assert.equal(isScheduleRevisionConflict({ isAxiosError: true, response: { data: { symbol: "PRICING_SCHEDULE_REVISION_CONFLICT" } } }), true);
  assert.equal(isScheduleRevisionConflict({ isAxiosError: true, response: { data: { symbol: "PRICING_SCHEDULE_REFERENCED" } } }), false);
  const timestamp = parseLocalDateTime("2026-12-31T10:30");
  assert.equal(localDateTime(timestamp), "2026-12-31T10:30");
  assert.equal(parseLocalDateTime("invalid"), null);
});

test("new schedules default to a future minute and reject elapsed times at submission", () => {
  for (const value of ["2026-09-24T10:30:00", "2026-12-31T23:59:59.999"]) {
    const now = Date.parse(value);
    const input = defaultScheduleEffectiveFrom(now);
    const effectiveAt = parseFutureScheduleEffectiveFrom(input, now);
    assert.ok(effectiveAt >= now + 5 * 60_000);
    assert.ok(effectiveAt < now + 6 * 60_000);
    assert.equal(localDateTime(effectiveAt), input);
    assert.equal(parseFutureScheduleEffectiveFrom(input, effectiveAt), null);
    assert.equal(parseFutureScheduleEffectiveFrom(input, effectiveAt + 1), null);
    assert.equal(parseFutureScheduleEffectiveFrom(localDateTime(now), now), null);
  }
  assert.equal(parseFutureScheduleEffectiveFrom("invalid"), null);
});

test("calendar history and editing base use effective time and explicit identities",()=>{
  const past={...first,id:9000,effective_from:100};
  const earlierIdFuture={...future,id:3,effective_from:300};
  const tied={...future,id:4,effective_from:300,cancelled_at:200};
  const input=[past,earlierIdFuture,tied];
  assert.deepEqual(sortScheduleVersions(input).map(v=>v.id),[4,3,9000]);
  assert.deepEqual(input.map(v=>v.id),[9000,3,4]);
  const timeline={...detail,effective_version_id:9000,future_version_id:3,versions:input};
  assert.equal(scheduleEditingBase(timeline).id,9000);
  assert.equal(scheduleEditingBase({...timeline,effective_version_id:null}).id,3);
  assert.equal(scheduleEditingBase({...timeline,effective_version_id:null,future_version_id:null}).id,4);
  assert.equal(scheduleEditingBase({...timeline,effective_version_id:null,future_version_id:null,versions:[]}),null);
});

test("calendar name normalization preserves exact case and validates the submitted UTF8 name",()=>{
  assert.equal(normalizedScheduleName("  Mixed Case  "),"Mixed Case");
  assert.equal(normalizedScheduleName("\u0085 Mixed Case\u3000"),"Mixed Case");
  assert.equal(normalizedScheduleName("\uFEFFName"),"\uFEFFName");
  assert.notEqual(normalizedScheduleName("Mixed Case"),normalizedScheduleName("mixed case"));
  assert.equal(normalizedScheduleName(" "),null);assert.equal(normalizedScheduleName("bad\u0085name"),null);
  assert.equal(normalizedScheduleName("日".repeat(40)),"日".repeat(40));assert.equal(normalizedScheduleName("日".repeat(41)),null);
});

test("calendar time displays distinguish absent versions from a real epoch timestamp",()=>{
  assert.equal(scheduleVersionEffectiveFrom(detail,null),null);
  assert.equal(scheduleVersionEffectiveFrom(detail,999),null);
  assert.equal(scheduleVersionEffectiveFrom({...detail,versions:[{...first,effective_from:0}]},101),0);
});


test("calendar phases use server selectors even when the browser clock would call a version future", () => {
  const serverHistory = { ...first, effective_from: Date.now() + 86_400_000 };
  assert.equal(scheduleVersionPhase({ ...detail, effective_version_id: future.id, future_version_id: null }, serverHistory), "HISTORICAL");
});
