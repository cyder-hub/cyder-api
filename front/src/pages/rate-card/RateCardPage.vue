<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import {
  BadgeDollarSign,
  Filter,
  FilterX,
  Loader2,
  Plus,
  Search,
  SlidersHorizontal,
} from "lucide-vue-next";

import CrudPageLayout from "@/components/CrudPageLayout.vue";
import PricingTabs from "@/components/pricing/PricingTabs.vue";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@/components/ui/collapsible";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import type {
  CardState,
  RateCardBindingState,
  ModelKind,
  RateCardListQuery,
  RateCardVersionFeature,
} from "@/services/types";
import { useRateCardStore } from "@/store/rateCardStore";
import RateCardCards from "./components/RateCardCards.vue";
import RateCardTable from "./components/RateCardTable.vue";
import {
  buildRateCardRouteQuery,
  parseRateCardRouteQuery,
  type RateCardRouteQuery,
} from "./composables/rateCardListState";

const route = useRoute();
const router = useRouter();
const store = useRateCardStore();

const nameInput = ref("");
const currencyInput = ref("ALL");
const modelKind = ref<ModelKind | "ALL">("ALL");
const cardState = ref<CardState | "ALL">("ALL");
const versionFeatures = ref<RateCardVersionFeature[]>([]);
const bindingState = ref<RateCardBindingState | "ALL">("ALL");
const modelIdInput = ref<string | number>("");
const pageSizeInput = ref("20");
const advancedOpen = ref(false);
const filterError = ref<string | null>(null);
let preserveTextDraftOnNextRoute = false;

const page = computed(() => store.filters.page ?? 1);
const pageSize = computed(() => store.filters.page_size ?? 20);
const pageCount = computed(() =>
  Math.max(1, Math.ceil(store.total / pageSize.value)),
);
const isEmpty = computed(() => !store.items.length);
const versionFeatureOptions: RateCardVersionFeature[] = [
  "HAS_CURRENT",
  "HAS_FUTURE",
  "HAS_HISTORY",
  "NO_VERSION",
];
const appliedFilterCount = computed(() => {
  const filters = parseRateCardRouteQuery(route.query as RateCardRouteQuery);
  return [
    filters.name,
    filters.model_kind,
    filters.currency,
    filters.state,
    filters.binding_state,
    filters.model_id,
    ...(filters.version_feature ?? []),
  ].filter(Boolean).length;
});

function hydrateControls(filters: RateCardListQuery): void {
  nameInput.value = filters.name ?? "";
  currencyInput.value = filters.currency ?? "ALL";
  modelKind.value = filters.model_kind ?? "ALL";
  cardState.value = filters.state ?? "ALL";
  versionFeatures.value = [...(filters.version_feature ?? [])];
  bindingState.value = filters.binding_state ?? "ALL";
  modelIdInput.value = filters.model_id ? String(filters.model_id) : "";
  pageSizeInput.value = String(filters.page_size ?? 20);
}

async function loadRouteQuery(): Promise<void> {
  const filters = parseRateCardRouteQuery(route.query as RateCardRouteQuery);
  const draftName = nameInput.value;
  const draftModelId = modelIdInput.value;
  const preserveTextDraft = preserveTextDraftOnNextRoute;
  preserveTextDraftOnNextRoute = false;
  hydrateControls(filters);
  if (preserveTextDraft) {
    nameInput.value = draftName;
    modelIdInput.value = draftModelId;
  }
  filterError.value = null;
  try {
    await store.loadList(filters);
  } catch {
    // The store owns the visible error state.
  }
}

function replaceFilters(patch: Partial<RateCardListQuery>): void {
  const current = parseRateCardRouteQuery(route.query as RateCardRouteQuery);
  const next = { ...current, ...patch };
  preserveTextDraftOnNextRoute = true;
  void router.replace({
    name: "RateCard",
    query: buildRateCardRouteQuery(next),
  });
}

function onSearchInput(value: string | number): void {
  nameInput.value = String(value);
}

function applyEnumFilters(): void {
  filterError.value = null;
  replaceFilters({
    model_kind: modelKind.value === "ALL" ? undefined : modelKind.value,
    currency: currencyInput.value === "ALL" ? undefined : currencyInput.value,
    state: cardState.value === "ALL" ? undefined : cardState.value,
    version_feature: versionFeatures.value.length ? [...versionFeatures.value] : undefined,
    binding_state: bindingState.value === "ALL" ? undefined : bindingState.value,
    page_size: Number(pageSizeInput.value),
    page: 1,
  });
}

function parseModelId(): number | undefined | null {
  const value = String(modelIdInput.value ?? "").trim();
  if (!value) return undefined;
  if (!/^\d+$/.test(value)) return null;
  const parsed = Number(value);
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : null;
}

function applyTextFilters(): void {
  const modelId = parseModelId();
  if (modelId === null) {
    filterError.value = "rateCardPage.filters.invalidModelId";
    return;
  }
  filterError.value = null;
  replaceFilters({
    name: nameInput.value.trim() || undefined,
    model_id: modelId,
    page: 1,
  });
}

function toggleVersionFeature(
  feature: RateCardVersionFeature,
  checked: boolean | "indeterminate",
): void {
  const next = new Set(versionFeatures.value);
  if (checked === true) next.add(feature);
  else next.delete(feature);
  versionFeatures.value = [...next];
  applyEnumFilters();
}

function resetFilters(): void {
  preserveTextDraftOnNextRoute = false;
  filterError.value = null;
  hydrateControls({ page: 1, page_size: 20 });
  void router.replace({
    name: "RateCard",
    query: buildRateCardRouteQuery({ page: 1, page_size: 20 }),
  });
}

function changePage(nextPage: number): void {
  replaceFilters({ page: Math.min(Math.max(1, nextPage), pageCount.value) });
}


function openCard(id: number): void {
  void router.push({
    name: "RateCardEdit",
    params: { id },
    query: { returnTo: route.fullPath },
  });
}

watch(
  () => route.query,
  () => void loadRouteQuery(),
  { deep: true },
);

onMounted(() => void loadRouteQuery());
onBeforeUnmount(() => {
  store.stop();
});
</script>

<template>
  <CrudPageLayout
    :title="$t('rateCardPage.title')"
    :loading="store.listLoading"
    :error="store.listError?.message"
    :empty="isEmpty"
    state-mode="inline"
    page-class="app-page--fill"
    shell-class="app-page-shell--fill"
    content-class="app-section--fill space-y-4"
  >
    <template #navigation><PricingTabs model-value="rate-cards" /></template>
    <template #actions>
      <Button class="w-full sm:w-auto" @click="router.push({ name: 'RateCardNew' })">
        <Plus class="h-4 w-4" />
        {{ $t("rateCardPage.actions.create") }}
      </Button>
    </template>

    <template #loading>
      <div class="flex items-center justify-center py-20 text-sm text-gray-500">
        <Loader2 class="mr-2 h-5 w-5 animate-spin" />
        {{ $t("rateCardPage.loading") }}
      </div>
    </template>

    <template #error="{ error }">
      <div class="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700">
        <p>{{ error }}</p>
        <Button variant="outline" size="sm" class="mt-3" @click="loadRouteQuery">
          {{ $t("common.retry") }}
        </Button>
      </div>
    </template>

    <template #empty>
      <div class="rounded-xl border border-dashed border-gray-300 bg-white px-6 py-20 text-center">
        <BadgeDollarSign class="mx-auto h-10 w-10 stroke-1 text-gray-400" />
        <p class="mt-3 text-sm font-medium text-gray-700">{{ $t("rateCardPage.empty") }}</p>
        <p class="mt-1 text-xs text-gray-500">{{ $t("rateCardPage.emptyHint") }}</p>
        <div class="mt-4 flex flex-col justify-center gap-2 sm:flex-row">
          <Button variant="outline" @click="resetFilters">
            <FilterX class="h-4 w-4" />
            {{ $t("rateCardPage.filters.reset") }}
          </Button>
          <Button @click="router.push({ name: 'RateCardNew' })">
            <Plus class="h-4 w-4" />
            {{ $t("rateCardPage.actions.create") }}
          </Button>
        </div>
      </div>
    </template>

    <section class="rounded-xl border border-gray-200 bg-white p-3 sm:p-4" :aria-label="$t('rateCardPage.filters.title')">
      <div class="flex flex-col gap-3 lg:flex-row lg:items-end">
        <div class="min-w-0 flex-1">
          <Label for="rate-card-search">{{ $t("rateCardPage.filters.name") }}</Label>
          <div class="relative mt-1.5">
            <Search class="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-gray-400" />
            <Input
              id="rate-card-search"
              :model-value="nameInput"
              class="pl-9"
              :placeholder="$t('rateCardPage.filters.namePlaceholder')"
              @keydown.enter.prevent="applyTextFilters"
              @update:model-value="onSearchInput"
            />
          </div>
        </div>
        <div class="grid grid-cols-1 gap-3 sm:grid-cols-3 lg:w-[33rem]">
          <div>
            <Label for="rate-card-model-kind-filter">{{ $t("rateCardPage.filters.modelKind") }}</Label>
            <Select v-model="modelKind" @update:model-value="applyEnumFilters">
              <SelectTrigger id="rate-card-model-kind-filter" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="ALL">{{ $t("rateCardPage.filters.all") }}</SelectItem>
                <SelectItem value="CHAT">{{ $t("modelKinds.CHAT") }}</SelectItem>
                <SelectItem value="EMBEDDING">{{ $t("modelKinds.EMBEDDING") }}</SelectItem>
                <SelectItem value="RERANK">{{ $t("modelKinds.RERANK") }}</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div>
            <Label for="rate-card-currency">{{ $t("rateCardPage.filters.currency") }}</Label>
            <Select v-model="currencyInput" @update:model-value="applyEnumFilters">
              <SelectTrigger id="rate-card-currency" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="ALL">{{ $t("rateCardPage.filters.all") }}</SelectItem>
                <SelectItem value="USD">USD</SelectItem>
                <SelectItem value="CNY">CNY</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div>
            <Label for="rate-card-state-filter">{{ $t("rateCardPage.filters.state") }}</Label>
            <Select v-model="cardState" @update:model-value="applyEnumFilters">
              <SelectTrigger id="rate-card-state-filter" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="ALL">{{ $t("rateCardPage.filters.all") }}</SelectItem>
                <SelectItem value="ACTIVE">{{ $t("rateCardPage.status.active") }}</SelectItem>
                <SelectItem value="ARCHIVED">{{ $t("rateCardPage.status.archived") }}</SelectItem>
              </SelectContent>
            </Select>
          </div>
        </div>
        <div class="flex flex-col gap-2 sm:flex-row lg:shrink-0">
          <Button data-rate-card-apply class="w-full sm:w-auto" @click="applyTextFilters">
            <Filter class="h-4 w-4" />
            {{ $t("rateCardPage.filters.apply") }}
          </Button>
          <Button variant="outline" class="w-full sm:w-auto" @click="resetFilters">
            <FilterX class="h-4 w-4" />
            {{ $t("rateCardPage.filters.reset") }}
          </Button>
        </div>
      </div>

      <p v-if="filterError" class="mt-2 text-sm text-red-700" role="alert">
        {{ $t(filterError) }}
      </p>

      <Collapsible v-model:open="advancedOpen" data-rate-card-advanced class="mt-3 rounded-lg border border-gray-100 bg-gray-50/70">
        <CollapsibleTrigger class="px-3 py-2 text-sm font-medium text-gray-700">
          <span class="flex items-center gap-2">
            <SlidersHorizontal class="h-4 w-4 text-gray-500" />
            {{ $t("rateCardPage.filters.advanced") }}
            <span v-if="appliedFilterCount" class="rounded-full bg-gray-200 px-1.5 py-0.5 text-[10px] tabular-nums text-gray-600">
              {{ appliedFilterCount }}
            </span>
          </span>
        </CollapsibleTrigger>
        <CollapsibleContent>
          <div class="grid grid-cols-1 gap-3 border-t border-gray-100 p-3 sm:grid-cols-2 lg:grid-cols-4">
            <div class="sm:col-span-2 lg:col-span-2">
              <p class="text-xs font-medium text-gray-600">{{ $t("rateCardPage.filters.versionFeatures") }}</p>
              <div class="mt-2 grid grid-cols-1 gap-2 sm:grid-cols-2">
                <div v-for="feature in versionFeatureOptions" :key="feature" class="flex items-center gap-2 text-sm text-gray-700">
                  <Checkbox
                    :id="`rate-card-feature-${feature}`"
                    :model-value="versionFeatures.includes(feature)"
                    @update:model-value="toggleVersionFeature(feature, $event)"
                  />
                  <Label :for="`rate-card-feature-${feature}`" class="font-normal">
                    {{ $t(`rateCardPage.feature.${feature}`) }}
                  </Label>
                </div>
              </div>
            </div>
            <div>
              <Label for="rate-card-binding-state">{{ $t("rateCardPage.filters.binding") }}</Label>
              <Select v-model="bindingState" @update:model-value="applyEnumFilters">
                <SelectTrigger id="rate-card-binding-state" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="ALL">{{ $t("rateCardPage.filters.all") }}</SelectItem>
                  <SelectItem value="BOUND">{{ $t("rateCardPage.filters.bound") }}</SelectItem>
                  <SelectItem value="UNBOUND">{{ $t("rateCardPage.filters.unbound") }}</SelectItem>
                </SelectContent>
              </Select>
            </div>
            <div>
              <Label for="rate-card-page-size">{{ $t("rateCardPage.filters.pageSize") }}</Label>
              <Select v-model="pageSizeInput" @update:model-value="applyEnumFilters">
                <SelectTrigger id="rate-card-page-size" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="20">20</SelectItem>
                  <SelectItem value="50">50</SelectItem>
                  <SelectItem value="100">100</SelectItem>
                </SelectContent>
              </Select>
            </div>
            <div>
              <Label for="rate-card-model-id">{{ $t("rateCardPage.filters.modelId") }}</Label>
              <Input id="rate-card-model-id" v-model="modelIdInput" class="mt-1.5" inputmode="numeric" type="number" min="1" step="1" @keydown.enter.prevent="applyTextFilters" />
            </div>
          </div>
        </CollapsibleContent>
      </Collapsible>
    </section>

    <template v-if="!store.listLoading && !store.listError && !isEmpty">
      <RateCardCards class="md:hidden" :cards="store.items" @open="openCard" />
      <RateCardTable class="hidden md:block" :cards="store.items" @open="openCard" />

      <footer data-table-pagination class="flex shrink-0 flex-col gap-3 rounded-xl border border-gray-200 bg-white px-4 py-3 sm:flex-row sm:items-center sm:justify-between">
        <p class="text-sm text-gray-500">
          {{ $t("rateCardPage.pagination.summary", { total: store.total, page, pages: pageCount }) }}
        </p>
        <div class="grid grid-cols-2 gap-2 sm:flex">
          <Button variant="outline" :disabled="page <= 1 || store.listLoading" @click="changePage(page - 1)">
            {{ $t("rateCardPage.pagination.previous") }}
          </Button>
          <Button variant="outline" :disabled="page >= pageCount || store.listLoading" @click="changePage(page + 1)">
            {{ $t("rateCardPage.pagination.next") }}
          </Button>
        </div>
      </footer>
    </template>
  </CrudPageLayout>
</template>
