import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import {
  createEphemeralPolicyState,
  copyDraft,
  defaultHash,
  effectiveAffixes,
  newExactRule,
  resolvePolicySave,
  textWarnings,
  utf8Bytes,
  validateDraft,
  validateExact,
  validateHash,
} from "../src/pages/account-sensitive-content/policyState.ts";
import { createProtectedManagerRequestRecovery } from "../src/services/httpAuthRefresh.ts";

const ids = [
  "private_key",
  "openai_api_key",
  "anthropic_api_key",
  "google_api_key",
  "github_token",
  "gitlab_token",
  "aws_access_key_id",
];
const limits = {
  exact_rules: 100,
  exact_text_bytes: 256,
  target_bytes: 256,
  affix_bytes: 128,
  digest_lengths: [8, 16, 24, 32, 64],
  exact_default_prefix: "TEXT_HIDDEN_BY_CYDER_",
  default_suffix: "_END",
};
const view = (revision = 0) => ({
  revision,
  limits,
  providers: [],
  warnings: [],
  catalog: ids.map((rule_id) => ({
    rule_id,
    default_prefix: "TYPE_",
    default_suffix: "_END",
  })),
  policy: {
    format_version: 1,
    presets: ids.map((rule_id) => ({
      rule_id,
      enabled: false,
      action: "REPLACE",
      hash: defaultHash(),
    })),
    exact_rules: [],
    excluded_provider_ids: [],
  },
});
const exact = (
  original = "synthetic-original",
  replacement = { mode: "HASH", ...defaultHash() },
) => ({ ...newExactRule(), original, replacement });

test("exact entry defaults and byte limits preserve Unicode, spaces and disabled duplicates", () => {
  assert.deepEqual(newExactRule(), {
    id: null,
    original: "",
    enabled: true,
    action: "REPLACE",
    replacement: { mode: "HASH", prefix: "", suffix: "", digest_length: 16 },
  });
  assert.equal(utf8Bytes("😀".repeat(64)), 256);
  assert.equal(validateExact(exact("😀".repeat(64)), [], -1, limits), null);
  assert.equal(
    validateExact(exact("😀".repeat(64) + "a"), [], -1, limits),
    "ORIGINAL_BYTES",
  );
  assert.equal(validateExact(exact(""), [], -1, limits), "EMPTY");
  assert.equal(validateExact(exact("ABC1234"), [], -1, limits), "SHORT_ASCII");
  assert.equal(validateExact(exact("ABC12345"), [], -1, limits), null);
  assert.equal(validateExact(exact(" "), [], -1, limits), null);
  assert.equal(validateExact(exact("中文"), [], -1, limits), null);
  assert.equal(
    validateExact(
      exact("secret-text"),
      [{ ...exact("secret-text"), enabled: false }],
      -1,
      limits,
    ),
    "DUPLICATE",
  );
  assert.equal(
    validateExact(exact("Secret-text"), [exact("secret-text")], -1, limits),
    null,
  );
  assert.equal(validateExact(exact("é"), [exact("e\u0301")], -1, limits), null);
  assert.equal(
    validateExact(exact("secret-text"), [exact("secret-text")], 0, limits),
    null,
  );
});

test("custom replacements use their full text and validate target rather than hash fields", () => {
  assert.equal(
    validateExact(
      exact("source-text", { mode: "CUSTOM", text: "😀".repeat(64) }),
      [],
      -1,
      limits,
    ),
    null,
  );
  assert.equal(
    validateExact(
      exact("source-text", { mode: "CUSTOM", text: "😀".repeat(64) + "a" }),
      [],
      -1,
      limits,
    ),
    "TARGET_BYTES",
  );
  assert.equal(
    validateExact(
      exact("source-text", { mode: "CUSTOM", text: "1234567" }),
      [],
      -1,
      limits,
    ),
    "SHORT_ASCII",
  );
  assert.equal(
    validateExact(
      exact("source-text", { mode: "CUSTOM", text: " " }),
      [],
      -1,
      limits,
    ),
    null,
  );
  const draft = copyDraft({
    ...view().policy,
    exact_rules: [
      {
        ...exact("source-text", { mode: "CUSTOM", text: " source-text " }),
        final_target: "must-not-submit",
      },
    ],
  });
  assert.deepEqual(Object.keys(draft.exact_rules[0].replacement), [
    "mode",
    "text",
  ]);
  assert.equal("final_target" in draft.exact_rules[0], false);
  assert.equal(draft.exact_rules[0].replacement.text, " source-text ");
});

test("affix pairs have four exact combinations and enforce UTF-8 and total target budgets", () => {
  assert.deepEqual(effectiveAffixes(defaultHash(), "DEFAULT_", "_END"), [
    "DEFAULT_",
    "_END",
  ]);
  assert.deepEqual(
    effectiveAffixes({ ...defaultHash(), prefix: "pre" }, "DEFAULT_", "_END"),
    ["pre", ""],
  );
  assert.deepEqual(
    effectiveAffixes({ ...defaultHash(), suffix: "post" }, "DEFAULT_", "_END"),
    ["", "post"],
  );
  assert.deepEqual(
    effectiveAffixes(
      { ...defaultHash(), prefix: " ", suffix: "\n" },
      "DEFAULT_",
      "_END",
    ),
    [" ", "\n"],
  );
  for (const digest_length of limits.digest_lengths)
    assert.equal(
      validateHash({ ...defaultHash(), digest_length }, limits, "D_", "_E"),
      null,
    );
  assert.equal(
    validateHash({ ...defaultHash(), digest_length: 12 }, limits, "D_", "_E"),
    "DIGEST",
  );
  assert.equal(
    validateHash(
      { ...defaultHash(), prefix: "😀".repeat(32) },
      limits,
      "D_",
      "_E",
    ),
    null,
  );
  assert.equal(
    validateHash(
      { ...defaultHash(), prefix: "😀".repeat(32) + "a" },
      limits,
      "D_",
      "_E",
    ),
    "AFFIX_BYTES",
  );
  assert.equal(
    validateHash(
      { prefix: "a".repeat(128), suffix: "b".repeat(112), digest_length: 16 },
      limits,
      "D_",
      "_E",
    ),
    null,
  );
  assert.equal(
    validateHash(
      { prefix: "a".repeat(128), suffix: "b".repeat(113), digest_length: 16 },
      limits,
      "D_",
      "_E",
    ),
    "TARGET_BYTES",
  );
});

test("one hundred entries include disabled rules, advisory warnings do not block a valid draft", () => {
  const draft = copyDraft(view().policy);
  draft.exact_rules = Array.from({ length: 100 }, (_, at) => ({
    ...exact(`synthetic-${at}`),
    enabled: false,
  }));
  assert.equal(validateDraft(draft, view()), null);
  draft.exact_rules.push(exact("entry-101"));
  assert.equal(validateDraft(draft, view()), "CAPACITY");
  assert.ok(textWarnings(" ").includes("ALL_WHITESPACE"));
  assert.ok(textWarnings("中文").includes("SHORT_UNICODE"));
  assert.ok(textWarnings("aaaaaaaa").includes("FEW_DISTINCT_CHARACTERS"));
  assert.ok(textWarnings("12345678").includes("ALL_DIGITS"));
  assert.ok(textWarnings("ab\u0345cd\u0345ef").includes("ALL_LETTERS"));
  assert.ok(textWarnings("\u0085".repeat(8)).includes("ALL_WHITESPACE"));
  assert.equal(textWarnings("\ufeff".repeat(8)).includes("ALL_WHITESPACE"), false);
});

test("clearing page state releases policy and preview and rejects all late responses", () => {
  const state = createEphemeralPolicyState(),
    old = state.epoch();
  const result = view(3);
  result.policy.exact_rules = [
    { ...exact(), id: "rule", final_target: "synthetic-target" },
  ];
  assert.equal(state.accept(result, old), true);
  state.draft.value.exact_rules[0].original = "edited";
  assert.equal(
    state.view.value.policy.exact_rules[0].original,
    "synthetic-original",
  );
  const ticket = state.previewTicket();
  assert.equal(state.acceptPreview({ result_text: "plaintext" }, ticket), true);
  state.invalidatePreview();
  assert.equal(state.preview.value, null);
  assert.equal(state.acceptPreview({ result_text: "late" }, ticket), false);
  state.clear();
  assert.equal(state.draft.value, null);
  assert.equal(state.view.value, null);
  assert.equal(state.preview.value, null);
  assert.equal(state.accept(result, old), false);
  assert.equal(state.acceptPreview({ result_text: "late" }, ticket), false);
});

test("CAS conflict and uncertain save perform exactly one write and one readback", async () => {
  for (const failure of [
    { response: { status: 409 } },
    new Error("network uncertainty"),
    { response: { status: 503 } },
  ]) {
    let writes = 0,
      reads = 0;
    const result = await resolvePolicySave(2, copyDraft(view().policy), {
      current: () => true,
      save: async (revision) => {
        assert.equal(revision, 2);
        writes++;
        throw failure;
      },
      read: async () => {
        reads++;
        return view(3);
      },
    });
    assert.equal(
      result.kind,
      failure.response?.status === 409 ? "CONFLICT" : "UNCERTAIN",
    );
    assert.equal(result.view.revision, 3);
    assert.equal(writes, 1);
    assert.equal(reads, 1);
  }
  let reads = 0;
  assert.deepEqual(
    await resolvePolicySave(2, copyDraft(view().policy), {
      current: () => true,
      save: async () => {
        throw { response: { status: 400 } };
      },
      read: async () => {
        reads++;
        return view();
      },
    }),
    { kind: "INVALID" },
  );
  assert.equal(reads, 0);
  assert.deepEqual(
    await resolvePolicySave(2, copyDraft(view().policy), {
      current: () => true,
      save: async () => {
        throw new Error();
      },
      read: async () => {
        throw new Error();
      },
    }),
    { kind: "READBACK_FAILED" },
  );
});

test("account changes discard successful writes and prevent uncertain old-account readback", async () => {
  let current = true,
    reads = 0;
  assert.deepEqual(
    await resolvePolicySave(0, copyDraft(view().policy), {
      current: () => current,
      save: async () => {
        current = false;
        return view(1);
      },
      read: async () => {
        reads++;
        return view();
      },
    }),
    { kind: "SUPERSEDED" },
  );
  current = true;
  assert.deepEqual(
    await resolvePolicySave(0, copyDraft(view().policy), {
      current: () => current,
      save: async () => {
        current = false;
        throw new Error();
      },
      read: async () => {
        reads++;
        return view();
      },
    }),
    { kind: "SUPERSEDED" },
  );
  assert.equal(reads, 0);
});

test("personal policy commands opt out of auth replay and page teardown has no durable draft", async () => {
  const [service, page, sheet, router, nav] = await Promise.all([
    readFile(
      new URL("../src/services/selfSensitiveContent.ts", import.meta.url),
      "utf8",
    ),
    readFile(
      new URL(
        "../src/pages/account-sensitive-content/SelfSensitiveContentPage.vue",
        import.meta.url,
      ),
      "utf8",
    ),
    readFile(
      new URL(
        "../src/pages/account-sensitive-content/ExactRuleSheet.vue",
        import.meta.url,
      ),
      "utf8",
    ),
    readFile(new URL("../src/router/index.ts", import.meta.url), "utf8"),
    readFile(new URL("../src/router/nav-items.ts", import.meta.url), "utf8"),
  ]);
  assert.match(service, /_skipAuthRetry: true/);
  assert.match(service, /request\.put[\s\S]*noReplay/);
  assert.match(
    router,
    /path: "sensitive-content"[\s\S]*RouteName.SelfSensitiveContent/,
  );
  assert.match(nav, /RouteName.SelfSensitiveContent/);
  assert.match(page, /onAccountScopeChange\(clearSensitive\)/);
  assert.match(page, /onBeforeRouteLeave\(clearSensitive\)/);
  assert.match(page, /if \(state\.pending \|\| state\.failed\) clearSensitive\(\)/);
  assert.match(sheet, /: null;[\s\S]*flush: "sync"/);
  assert.doesNotMatch(
    page + service + sheet,
    /localStorage|sessionStorage|console\.|use.*Store|\/api\/admin/,
  );
  let replayed = false;
  const recover = createProtectedManagerRequestRecovery({
    recoverAccess: async () => {
      replayed = true;
      return "token";
    },
    revokeSession: () => undefined,
  });
  const error = {
    response: { status: 401 },
    config: { url: "/api/me/sensitive-content", _skipAuthRetry: true },
  };
  await assert.rejects(recover(error), (caught) => caught === error);
  assert.equal(replayed, false);
});
