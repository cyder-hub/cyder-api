import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { sensitiveSummaryView } from "../src/components/sensitive-content/summaryView.ts";

const id = "e9e8a82b-e4e4-4e4e-8a8a-e9e8a82be4e4";
const summary = (overrides = {}) => ({
  schema_version: 1,
  request_id: id,
  user_id: 2,
  provider_id: 3,
  policy_revision: 5,
  catalog_version: 1,
  status: "EVALUATED",
  candidates: 0,
  replacements: 0,
  mappings: 0,
  restorations: 0,
  failure_reason: null,
  rules: [],
  ...overrides,
});

test("historical absence, not evaluated and evaluated without matches remain distinct", () => {
  assert.deepEqual(sensitiveSummaryView(null), { state: "ABSENT" });
  assert.deepEqual(sensitiveSummaryView(undefined), { state: "ABSENT" });
  assert.equal(sensitiveSummaryView(summary()).status, "UNMATCHED");
  for (const status of [
    "NOT_EVALUATED",
    "NOT_APPLICABLE",
    "DISABLED",
    "PROVIDER_EXCLUDED",
    "BLOCKED",
    "FAILED",
    "CANCELLED",
  ]) {
    const view = sensitiveSummaryView(summary({ status }));
    assert.equal(view.state, "PRESENT");
    assert.equal(view.status, status);
  }
});

test("request counts and deleted exact identities require no mutable policy lookup", () => {
  const value = summary({
    candidates: 3,
    replacements: 2,
    mappings: 1,
    restorations: 0,
    rules: [
      {
        rule_id: { kind: "EXACT", id },
        action: "REPLACE",
        candidates: 3,
        replacements: 2,
      },
    ],
  });
  const view = sensitiveSummaryView(value);
  assert.equal(view.status, "EVALUATED");
  assert.equal(view.restorations, 0);
  assert.equal(view.rules[0].id, id);
  assert.equal(view.rules[0].presetId, null);
  assert.equal(view.policyRevision, 5);
  value.rules[0].replacements = 99;
  assert.equal(
    view.rules[0].replacements,
    2,
    "the projected fact is independent of source mutation",
  );
});

test("closed summary projection drops all secret-shaped extensions and free text", () => {
  const secret = "synthetic-plaintext-must-not-render";
  const view = sensitiveSummaryView(
    summary({
      original: secret,
      replacement: secret,
      prefix: secret,
      suffix: secret,
      diagnostics: { text: secret },
      rules: [
        {
          rule_id: { kind: "PRESET", id: "private_key", description: secret },
          action: "REPLACE",
          candidates: 1,
          replacements: 1,
          original: secret,
          final_target: secret,
        },
      ],
    }),
  );
  assert.equal(view.state, "PRESENT");
  assert.equal(JSON.stringify(view).includes(secret), false);
  assert.equal(view.rules[0].presetId, "private_key");
});

test("unknown schemas, malformed identities and unbounded rows are not echoed into the UI", () => {
  for (const value of [
    summary({ schema_version: 2 }),
    summary({ status: "synthetic-secret" }),
    summary({ candidates: "synthetic-secret" }),
    summary({ restorations: -1 }),
    summary({ policy_revision: "synthetic-secret" }),
    summary({ failure_reason: "synthetic-secret" }),
    summary({ rules: Array.from({ length: 108 }, () => ({})) }),
    summary({
      rules: [
        {
          rule_id: { kind: "EXACT", id: "synthetic-secret" },
          action: "REPLACE",
          candidates: 1,
          replacements: 1,
        },
      ],
    }),
    summary({
      rules: [
        {
          rule_id: { kind: "PRESET", id: "synthetic-secret" },
          action: "BLOCK",
          candidates: 1,
          replacements: 0,
        },
      ],
    }),
  ]) {
    assert.deepEqual(sensitiveSummaryView(value), { state: "INVALID" });
  }
});

test("all fixed failure reasons survive cancellation and failures as safe codes", () => {
  for (const failure_reason of [
    "SENSITIVE_CONTENT_BLOCKED",
    "SENSITIVE_CONTENT_RULE_CONFLICT",
    "SENSITIVE_CONTENT_REPLACEMENT_COLLISION",
    "SENSITIVE_CONTENT_LIMIT_EXCEEDED",
    "SENSITIVE_CONTENT_POLICY_UNAVAILABLE",
    "SENSITIVE_CONTENT_BUSY",
    "SENSITIVE_CONTENT_PROCESSING_FAILED",
  ]) {
    const view = sensitiveSummaryView(
      summary({
        status: "FAILED",
        candidates: 2,
        replacements: 1,
        mappings: 1,
        failure_reason,
      }),
    );
    assert.equal(view.failureReason, failure_reason);
    assert.equal(view.replacements, 1);
  }
  assert.equal(
    sensitiveSummaryView(summary({ policy_revision: 0, status: "DISABLED" }))
      .policyRevision,
    0,
  );
  assert.equal(
    sensitiveSummaryView(
      summary({ policy_revision: null, status: "NOT_EVALUATED" }),
    ).policyRevision,
    null,
  );
});

test("self and administrator details use the same component without policy or Artifact access", async () => {
  const [self, admin, component] = await Promise.all([
    readFile(
      new URL(
        "../src/pages/account-record/SelfRecordPage.vue",
        import.meta.url,
      ),
      "utf8",
    ),
    readFile(
      new URL(
        "../src/pages/record/components/RecordDiagnosticsPanel.vue",
        import.meta.url,
      ),
      "utf8",
    ),
    readFile(
      new URL(
        "../src/components/sensitive-content/SensitiveContentSummary.vue",
        import.meta.url,
      ),
      "utf8",
    ),
  ]);
  assert.match(
    self,
    /<SensitiveContentSummary :summary="detail.sensitive_content"/,
  );
  assert.match(
    admin,
    /<SensitiveContentSummary :summary="record.sensitive_content"/,
  );
  assert.doesNotMatch(
    component,
    /getSelfSensitiveContent|final_target|original|prefix|suffix|Artifact|v-html|console\.|title=|JSON\.stringify/,
  );
});

test("both languages cover every protection state and fixed reason", async () => {
  const en = JSON.parse(
    await readFile(
      new URL("../src/i18n/locales/en/messages.json", import.meta.url),
      "utf8",
    ),
  );
  const zh = JSON.parse(
    await readFile(
      new URL("../src/i18n/locales/zh/messages.json", import.meta.url),
      "utf8",
    ),
  );
  assert.deepEqual(
    Object.keys(en.sensitiveSummary.status),
    Object.keys(zh.sensitiveSummary.status),
  );
  assert.equal(Object.keys(en.sensitiveSummary.status).length, 9);
  assert.deepEqual(
    Object.keys(en.sensitiveSummary.reasons),
    Object.keys(zh.sensitiveSummary.reasons),
  );
  assert.equal(Object.keys(en.sensitiveSummary.reasons).length, 7);
  for (const lang of [en, zh])
    for (const label of Object.values(lang.sensitiveSummary.status))
      assert.ok(label.length > 0);
});
