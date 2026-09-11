import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { navItems } from "../src/router/nav-items.ts";
import { normalizeLogicalModelError } from "../src/pages/logical-model/composables/logicalModelErrors.ts";
import {
  buildLogicalModelPayload,
  createLogicalModelFormDraft,
  validateLogicalModelForm,
} from "../src/pages/logical-model/composables/logicalModelForm.ts";
import { buildLogicalModelPageState } from "../src/pages/logical-model/composables/logicalModelViewModel.ts";

const ROOT = new URL("../", import.meta.url);
const readSource = (path) => readFile(new URL(path, ROOT), "utf8");

function detail(overrides = {}) {
  return {
    logical_model: {
      id: 41,
      public_name: "public-chat",
      description: "operator note",
      model_kind: "CHAT",
      target_model_id: 7,
      is_enabled: true,
      revision: 3,
      deleted_at: null,
      created_at: 1,
      updated_at: 2,
      ...overrides,
    },
    target: {
      id: 7,
      provider_id: 5,
      public_name: "physical-chat",
      upstream_model_name: "upstream-chat",
      model_kind: "CHAT",
      is_enabled: true,
      provider: {
        id: 5,
        provider_key: "provider-a",
        name: "Provider A",
        is_enabled: true,
      },
    },
  };
}

test("Logical Model form emits explicit create fields and immutable name/target updates", () => {
  const createDraft = {
    ...createLogicalModelFormDraft(),
    name: " public-chat ",
    description: " operator note ",
    target_model_id: "7",
    is_enabled: false,
  };
  assert.deepEqual(buildLogicalModelPayload(createDraft, "create"), {
    public_name: "public-chat",
    description: "operator note",
    target_model_id: 7,
    is_enabled: false,
  });

  const editDraft = createLogicalModelFormDraft(detail());
  editDraft.name = "renamed-chat";
  editDraft.target_model_id = "999";
  assert.deepEqual(buildLogicalModelPayload(editDraft, "edit"), {
    description: "operator note",
    is_enabled: true,
    expected_revision: 3,
  });
  assert.equal("public_name" in buildLogicalModelPayload(editDraft, "edit"), false);
  assert.equal("target_model_id" in buildLogicalModelPayload(editDraft, "edit"), false);
});

test("Logical Model form enforces canonical name, description, and create target boundaries", () => {
  assert.deepEqual(
    validateLogicalModelForm(
      {
        ...createLogicalModelFormDraft(),
        name: "public-chat",
        target_model_id: "7",
      },
      "create",
    ),
    {},
  );
  assert.deepEqual(
    validateLogicalModelForm(
      {
        ...createLogicalModelFormDraft(),
        name: "bad/name",
        description: "line\nbreak",
        target_model_id: "0",
      },
      "create",
    ),
    {
      name: "INVALID_NAME",
      description: "CONTROL_CHARACTER",
      target_model_id: "INVALID_TARGET",
    },
  );
  assert.equal(
    validateLogicalModelForm(
      { ...createLogicalModelFormDraft(), name: "A", description: "界".repeat(501) },
      "edit",
    ).description,
    "TOO_LONG",
  );
});

test("Logical Model errors preserve conflict and committed partial-success facts", () => {
  const nameConflict = normalizeLogicalModelError({
    response: {
      status: 409,
      data: { code: 1210, public_name: "public-chat", msg: "conflict" },
    },
  });
  assert.equal(nameConflict.nameConflict, "public-chat");

  const revision = normalizeLogicalModelError({
    response: {
      status: 409,
      data: {
        code: 1211,
        logical_model_id: 41,
        expected_revision: 2,
        actual_revision: 3,
      },
    },
  });
  assert.deepEqual(revision.revisionConflict, {
    logicalModelId: 41,
    expected: 2,
    actual: 3,
  });

  const committed = normalizeLogicalModelError({
    response: {
      status: 503,
      data: {
        code: 1202,
        committed: true,
        resource: { type: "LOGICAL_MODEL", id: 41, revision: 4 },
      },
    },
  });
  assert.deepEqual(committed.committedRuntimeFailure, { id: 41, revision: 4 });
  assert.equal(
    normalizeLogicalModelError({
      response: {
        status: 503,
        data: {
          code: 1202,
          committed: false,
          resource: { type: "LOGICAL_MODEL", id: 41, revision: 4 },
        },
      },
    }).committedRuntimeFailure,
    null,
  );
});

test("Logical Model page state distinguishes initial and searched empty results", () => {
  assert.deepEqual(buildLogicalModelPageState([], ""), {
    items: [],
    isPageEmpty: true,
    isSearchEmpty: false,
  });
  assert.deepEqual(buildLogicalModelPageState([], "public"), {
    items: [],
    isPageEmpty: false,
    isSearchEmpty: true,
  });
  assert.equal(buildLogicalModelPageState([detail()], "public").items.length, 1);
});

test("Provider model editor reloads the complete Logical Model catalog", async () => {
  const providerModelList = await readSource(
    "src/pages/provider-edit/components/ProviderModelList.vue",
  );
  const mountedHook = providerModelList.match(/onMounted\(\(\) => \{([\s\S]*?)\n\}\);/);

  assert.ok(mountedHook, "Provider model editor should load Logical Models on mount");
  assert.match(mountedHook[1], /logicalModelStore\.fetchList\(\)/);
  assert.doesNotMatch(
    mountedHook[1],
    /logicalModelStore\.(?:items|loading)/,
    "a nonempty searched subset must not suppress the unfiltered reload",
  );
});

test("Logical Model page is routed, responsive, localized, and omits later-stage controls", async () => {
  const [router, service, page, drawer, en, zh] = await Promise.all([
    readSource("src/router/index.ts"),
    readSource("src/services/logicalModels.ts"),
    readSource("src/pages/logical-model/LogicalModelPage.vue"),
    readSource("src/pages/logical-model/components/LogicalModelFormDrawer.vue"),
    readSource("src/i18n/locales/en/messages.json").then(JSON.parse),
    readSource("src/i18n/locales/zh/messages.json").then(JSON.parse),
  ]);

  assert.equal(navItems.find((item) => item.path === "/logical-model"), undefined);
  assert.match(router, /path:\s*"logical-model"[\s\S]*name:\s*"LogicalModel"/);
  assert.match(service, /\/ai\/manager\/api\/logical_model/);
  assert.match(service, /buildFilteredQueryString/);
  assert.match(service, /target-switch\/preview/);
  assert.match(service, /target-switch\/apply/);
  assert.match(service, /deletion\/preview/);
  assert.match(service, /deletion\/apply/);
  assert.equal(/availabilityExplain/.test(service), false);
  assert.match(page, /class="md:hidden"/);
  assert.match(page, /class="hidden md:block"/);
  assert.match(page, /CatalogViewTabs/);
  assert.match(page, /committedRuntimeFailure/);
  assert.match(page, /handleRevisionConflict/);
  assert.match(drawer, /isDesktop \? 'right' : 'bottom'/);
  assert.match(drawer, /targetReadonly/);
  assert.match(drawer, /<Switch/);
  assert.doesNotMatch(drawer, /#\$\{model\.id\}|logical_model\.revision/);
  assert.equal(/delete|suffix|switch target/i.test(drawer), false);

  for (const messages of [en, zh]) {
    assert.ok(messages.sidebar.logicalModel);
    assert.ok(messages.logicalModelPage.title);
    assert.ok(messages.logicalModelPage.messages.revisionConflict);
    assert.ok(messages.logicalModelPage.messages.committedDescription);
  }
});
