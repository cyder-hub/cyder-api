<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { BadgeDollarSign, FilterX, Loader2, Plus, Search } from "lucide-vue-next";

import CrudPageLayout from "@/components/CrudPageLayout.vue";
import PricingTabs from "@/components/pricing/PricingTabs.vue";
import { Button } from "@/components/ui/button";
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
  ModelKind,
  RateCardListQuery,
  CardState,
} from "@/services/types";
import { useRateCardStore } from "@/store/rateCardStore";
import RateCardCards from "./components/RateCardCards.vue";
import RateCardTable from "./components/RateCardTable.vue";
import {
  buildRateCardRouteQuery,
  createDebouncedRateCardSearch,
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

const page = computed(() => store.filters.page ?? 1);
const pageSize = computed(() => store.filters.page_size ?? 20);
const pageCount = computed(() =>
  Math.max(1, Math.ceil(store.total / pageSize.value)),
);
const isEmpty = computed(() => !store.items.length);

function hydrateControls(filters: RateCardListQuery): void {
  nameInput.value = filters.name ?? "";
  currencyInput.value = filters.currency ?? "ALL";
  modelKind.value = filters.model_kind ?? "ALL";
  cardState.value = filters.state ?? "ALL";
}

async function loadRouteQuery(): Promise<void> {
  const filters = parseRateCardRouteQuery(route.query as RateCardRouteQuery);
  hydrateControls(filters);
  try {
    await store.loadList(filters);
  } catch {
    // The store owns the visible error state.
  }
}

function replaceFilters(patch: Partial<RateCardListQuery>): void {
  const current = parseRateCardRouteQuery(route.query as RateCardRouteQuery);
  const next = { ...current, ...patch };
  void router.replace({
    name: "RateCard",
    query: buildRateCardRouteQuery(next),
  });
}

const search = createDebouncedRateCardSearch((name) => {
  replaceFilters({ name: name.trim() || undefined, page: 1 });
});

function onSearchInput(value: string | number): void {
  nameInput.value = String(value);
  search.schedule(nameInput.value);
}

function applyStructuredFilters(): void {
  replaceFilters({
    model_kind: modelKind.value === "ALL" ? undefined : modelKind.value,
    currency: currencyInput.value === "ALL" ? undefined : currencyInput.value,
    state: cardState.value === "ALL" ? undefined : cardState.value,
    page: 1,
  });
}

function resetFilters(): void {
  search.cancel();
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
  search.cancel();
  store.stop();
});
</script>

<template>
  <CrudPageLayout
    :title="$t('rateCardPage.title')"
    :loading="store.listLoading"
    :error="store.listError?.message"
    :empty="isEmpty"
    content-class="space-y-4"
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

    <section class="rounded-xl border border-gray-200 bg-white p-4" :aria-label="$t('rateCardPage.filters.title')">
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-4">
        <div class="sm:col-span-2">
          <Label for="rate-card-search">{{ $t("rateCardPage.filters.name") }}</Label>
          <div class="relative mt-1.5">
            <Search class="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-gray-400" />
            <Input
              id="rate-card-search"
              :model-value="nameInput"
              class="pl-9"
              :placeholder="$t('rateCardPage.filters.namePlaceholder')"
              @update:model-value="onSearchInput"
            />
          </div>
        </div>
        <div>
          <Label for="rate-card-model-kind-filter">{{ $t("rateCardPage.filters.modelKind") }}</Label>
          <Select v-model="modelKind" @update:model-value="applyStructuredFilters">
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
          <Select v-model="currencyInput" @update:model-value="applyStructuredFilters"><SelectTrigger id="rate-card-currency" class="mt-1.5 w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ $t("rateCardPage.filters.all") }}</SelectItem><SelectItem value="USD">USD</SelectItem><SelectItem value="CNY">CNY</SelectItem></SelectContent></Select>
        </div>
        <div>
          <Label for="rate-card-state-filter">{{ $t("rateCardPage.filters.state") }}</Label>
          <Select v-model="cardState" @update:model-value="applyStructuredFilters">
            <SelectTrigger id="rate-card-state-filter" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="ALL">{{ $t("rateCardPage.filters.all") }}</SelectItem>
              <SelectItem value="ACTIVE">{{ $t("rateCardPage.status.active") }}</SelectItem>
              <SelectItem value="ARCHIVED">{{ $t("rateCardPage.status.archived") }}</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div class="flex items-end sm:col-span-2 xl:col-span-1">
          <Button variant="outline" class="w-full" @click="resetFilters">
            <FilterX class="h-4 w-4" />
            {{ $t("rateCardPage.filters.reset") }}
          </Button>
        </div>
      </div>
    </section>

    <RateCardCards class="md:hidden" :cards="store.items" @open="openCard" />
    <RateCardTable class="hidden md:block" :cards="store.items" @open="openCard" />

    <footer class="flex flex-col gap-3 rounded-xl border border-gray-200 bg-white px-4 py-3 sm:flex-row sm:items-center sm:justify-between">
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
  </CrudPageLayout>
</template>
