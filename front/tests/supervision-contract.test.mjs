import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = path => readFileSync(new URL(path, import.meta.url), "utf8");

test("frontend supervision IDs exactly match the current backend task catalog", () => {
  const dto = read("../src/services/types/dashboard.ts").split("export type SupervisedTaskPolicy")[0];
  const front = [...dto.matchAll(/\| "([a-z_]+)"/g)].map(match => match[1]);
  const rust = read("../../server/src/service/lifecycle/supervision.rs").split("define_task_catalog! {")[1].split("\n}")[0];
  const backend = [...rust.matchAll(/=> \("([a-z_]+)"/g)].map(match => match[1]);
  assert.deepEqual(front, backend);
  assert.equal(front.length, 8);
  assert.ok(front.includes("request_evidence_persistence"));
  assert.ok(front.includes("performance_log_writer"));
});
