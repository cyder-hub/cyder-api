import test from "node:test";
import assert from "node:assert/strict";

import { buildModelPageState } from "../src/pages/model/composables/modelViewModel.ts";

const models = [
  {
    id: 2,
    provider_id: 2,
    provider_key: "anthropic",
    provider_name: "Anthropic",
    public_name: "claude-3-5-sonnet",
    upstream_model_name: "claude-3-5-sonnet",
    is_enabled: true,
  },
  {
    id: 1,
    provider_id: 1,
    provider_key: "openai",
    provider_name: "OpenAI",
    public_name: "gpt-4o",
    upstream_model_name: "gpt-4o-2024-08-06",
    is_enabled: true,
  },
];

test("model page state keeps page chrome visible when search has no matches", () => {
  const state = buildModelPageState(models, "does-not-exist");

  assert.equal(state.isPageEmpty, false);
  assert.equal(state.isSearchEmpty, true);
  assert.deepEqual(state.filteredItems, []);
});

test("model page state sorts models and matches provider and real model fields", () => {
  const state = buildModelPageState(models, "2024-08");

  assert.equal(state.isPageEmpty, false);
  assert.equal(state.isSearchEmpty, false);
  assert.deepEqual(
    state.filteredItems.map((item) => item.id),
    [1],
  );

  const unfilteredState = buildModelPageState(models, "");
  assert.deepEqual(
    unfilteredState.filteredItems.map((item) => item.id),
    [2, 1],
  );
});

test("model library billing view separates free models from bound Rate Cards", async () => {
  const { buildModelBillingView } = await import(
    "../src/pages/model/composables/modelBillingPresentation.ts"
  );
  const names = new Map([
    [301, "Conversation USD"],
    [302, "Image generation USD"],
  ]);

  assert.deepEqual(
    buildModelBillingView(
      {
        billing_profiles: [
          { scene: "CONVERSATION", accounting_mode: "COST_ONLY", rate_card_id: null },
        ],
      },
      names,
    ),
    {
      mode: "FREE",
      costPolicy: "INCLUDED",
      rateCardNames: [],
      bindings: [],
      unboundScenes: [],
    },
  );

  assert.deepEqual(
    buildModelBillingView(
      {
        billing_profiles: [
          { scene: "CONVERSATION", accounting_mode: "WALLET_AND_COST", rate_card_id: 301 },
          { scene: "IMAGE_GENERATION", accounting_mode: "WALLET_AND_COST", rate_card_id: 302 },
          { scene: "EMBEDDING", accounting_mode: "WALLET_AND_COST", rate_card_id: 301 },
        ],
      },
      names,
    ),
    {
      mode: "METERED",
      costPolicy: "INCLUDED",
      rateCardNames: ["Conversation USD", "Image generation USD"],
      bindings: [
        { scene: "CONVERSATION", rateCardId: 301, name: "Conversation USD" },
        {
          scene: "IMAGE_GENERATION",
          rateCardId: 302,
          name: "Image generation USD",
        },
        { scene: "EMBEDDING", rateCardId: 301, name: "Conversation USD" },
      ],
      unboundScenes: [],
    },
  );

  assert.deepEqual(
    buildModelBillingView(
      {
        billing_profiles: [
          { scene: "CONVERSATION", accounting_mode: "WALLET_AND_COST", rate_card_id: null },
          { scene: "IMAGE_GENERATION", accounting_mode: "WALLET_AND_COST", rate_card_id: 999 },
        ],
      },
      names,
    ),
    {
      mode: "METERED",
      costPolicy: "INCLUDED",
      rateCardNames: ["#999"],
      bindings: [
        { scene: "IMAGE_GENERATION", rateCardId: 999, name: null },
      ],
      unboundScenes: ["CONVERSATION"],
    },
  );
});

test("model library table and cards render billing facts", async () => {
  const { readFile } = await import("node:fs/promises");
  const read = (path) =>
    readFile(new URL(`../${path}`, import.meta.url), "utf8");
  const [page, table, cards, list] = await Promise.all([
    read("src/pages/model/ModelPage.vue"),
    read("src/pages/model/components/ModelTable.vue"),
    read("src/pages/model/components/ModelCards.vue"),
    read("src/pages/model/composables/useModelList.ts"),
  ]);
  for (const source of [table, cards]) {
    assert.match(source, /buildModelBillingView/);
    assert.match(source, /modelPage\.table\.billingMetered/);
    assert.match(source, /modelPage\.table\.billingFree/);
    assert.match(source, /modelPage\.table\.billingUnbound/);
  }
  assert.match(list, /getRateCardList/);
  assert.match(list, /rateCardNameById/);
  assert.match(page, /:rate-card-name-by-id="rateCardNameById"/);
});
