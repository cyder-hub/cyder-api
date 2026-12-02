<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import {
  BadgeDollarSign,
  Plus,
  RotateCcw,
  Search,
  X,
} from "lucide-vue-next";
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
import { Skeleton } from "@/components/ui/skeleton";
import type { BillingScene } from "@/services/types";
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
const name = ref("");
const scene = ref<BillingScene | "ALL">("ALL");
const currency = ref("ALL");
const hasLoadedOnce = ref(false);
const scenes: BillingScene[] = [
  "CONVERSATION",
  "IMAGE_GENERATION",
  "IMAGE_EDIT",
  "EMBEDDING",
  "RERANK",
  "COUNT_TOKENS",
  "HOSTED_IMAGE_TOOL",
];
const isInitialLoading = computed(
  () => store.listLoading && !hasLoadedOnce.value && !store.items.length,
);
const hasActiveFilters = computed(
  () =>
    name.value.trim().length > 0 ||
    scene.value !== "ALL" ||
    currency.value !== "ALL",
);

async function load(): Promise<void> {
  const filters = parseRateCardRouteQuery(route.query as RateCardRouteQuery);
  name.value = filters.name ?? "";
  scene.value = filters.scene ?? "ALL";
  currency.value = filters.currency ?? "ALL";
  await store.loadList(filters);
  hasLoadedOnce.value = true;
}
function apply(): void {
  void router.replace({
    name: RouteName.RateCard,
    query: buildRateCardRouteQuery({
      ...(name.value.trim() ? { name: name.value.trim() } : {}),
      ...(scene.value !== "ALL" ? { scene: scene.value } : {}),
      ...(currency.value !== "ALL" ? { currency: currency.value } : {}),
    }),
  });
}
function clearName(): void {
  name.value = "";
  apply();
}
function reset(): void {
  name.value = "";
  scene.value = "ALL";
  currency.value = "ALL";
  void router.replace({ name: RouteName.RateCard });
}
function open(id: number): void {
  const filters = buildRateCardRouteQuery(parseRateCardRouteQuery(route.query as RateCardRouteQuery));
  void router.push({
    name: RouteName.RateCardEdit,
    params: { id },
    query: {
      returnRoute: RouteName.RateCard,
      returnName: filters.name,
      returnScene: filters.scene,
      returnCurrency: filters.currency,
    },
  });
}
watch(
  () => route.query,
  () => void load(),
  { deep: true },
);
onMounted(() => void load());
onBeforeUnmount(() => store.stop());
</script>
<template>
  <CrudPageLayout
    :title="$t('rateCardPage.title')"
    :loading="isInitialLoading"
    :error="store.listError?.message"
    :empty="!isInitialLoading && !store.listLoading && !store.items.length"
    state-mode="inline"
    page-class="app-page--fill"
    shell-class="app-page-shell--fill"
    content-class="app-section--fill"
  >
    <template #navigation>
      <PricingTabs model-value="rate-cards">
        <template #actions>
          <Button class="w-full sm:w-auto" @click="router.push({ name: RouteName.RateCardNew })">
            <Plus class="h-4 w-4" />{{ $t("rateCardPage.actions.create") }}
          </Button>
        </template>
      </PricingTabs>
    </template>
    <template #loading>
      <div class="overflow-hidden rounded-xl border border-gray-200/80 bg-white">
        <div class="grid grid-cols-6 gap-4 border-b border-gray-200/80 bg-gray-50/80 px-4 py-3">
          <Skeleton class="h-3.5 w-24" />
          <Skeleton class="h-3.5 w-20" />
          <Skeleton class="h-3.5 w-16" />
          <Skeleton class="h-3.5 w-24" />
          <Skeleton class="h-3.5 w-24" />
          <Skeleton class="ml-auto h-3.5 w-14" />
        </div>
        <div class="divide-y divide-gray-100">
          <div v-for="i in 6" :key="i" class="grid grid-cols-6 items-center gap-4 px-4 py-3.5">
            <div class="space-y-1.5">
              <Skeleton class="h-4 w-36" />
              <Skeleton class="h-3 w-24" />
            </div>
            <Skeleton class="h-5 w-24 rounded-md" />
            <Skeleton class="h-5 w-12 rounded-md" />
            <Skeleton class="h-5 w-20 rounded-full" />
            <Skeleton class="h-3.5 w-28" />
            <Skeleton class="ml-auto h-7 w-16" />
          </div>
        </div>
      </div>
    </template>
    <template #error="{ error: pageError }">
      <div
        class="rounded-xl border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-700"
        role="alert"
      >
        <p>{{ pageError }}</p>
        <Button class="mt-3" variant="outline" size="sm" @click="load">{{
          $t("common.retry")
        }}</Button>
      </div>
    </template>

    <section class="rounded-xl border border-gray-200/80 bg-white p-3">
      <div
        class="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-[minmax(0,1.4fr)_13rem_9rem_auto_auto] lg:items-end"
      >
        <div>
          <Label for="rate-card-search" class="mb-1 block text-xs font-medium text-gray-500">{{
            $t("rateCardPage.filters.name")
          }}</Label>
          <div class="relative">
            <Search
              class="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-gray-400"
            />
            <Input
              id="rate-card-search"
              v-model="name"
              :placeholder="$t('rateCardPage.filters.namePlaceholder')"
              class="h-9 bg-gray-50/50 pl-8.5 pr-8 text-sm focus-visible:bg-white"
              @keyup.enter="apply"
            />
            <Button
              v-if="name"
              type="button"
              variant="ghost"
              size="icon-sm"
              class="absolute top-1/2 right-1 h-7 w-7 min-h-0 -translate-y-1/2 text-gray-400 hover:text-gray-700 sm:h-7 sm:w-7"
              :aria-label="$t('common.clear')"
              @click="clearName"
            >
              <X class="h-3.5 w-3.5" />
            </Button>
          </div>
        </div>
        <div>
          <Label for="rate-card-scene-filter" class="mb-1 block text-xs font-medium text-gray-500">{{
            $t("rateCard.scene")
          }}</Label>
          <Select v-model="scene" @update:model-value="apply">
            <SelectTrigger id="rate-card-scene-filter" class="h-9 w-full bg-gray-50/50 text-sm">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="ALL">{{
                $t("rateCardPage.filters.all")
              }}</SelectItem>
              <SelectItem
                v-for="value in scenes"
                :key="value"
                :value="value"
              >
                {{ $t(`modelCapabilities.items.${value}.label`) }}
              </SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div>
          <Label for="rate-card-currency" class="mb-1 block text-xs font-medium text-gray-500">{{
            $t("rateCardPage.filters.currency")
          }}</Label>
          <Select v-model="currency" @update:model-value="apply">
            <SelectTrigger id="rate-card-currency" class="h-9 w-full bg-gray-50/50 text-sm">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="ALL">{{
                $t("rateCardPage.filters.all")
              }}</SelectItem>
              <SelectItem value="USD">USD</SelectItem>
              <SelectItem value="CNY">CNY</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <Button data-rate-card-apply variant="outline" size="sm" class="h-9 px-3 text-xs" @click="apply">
          {{ $t("rateCardPage.filters.apply") }}
        </Button>
        <Button
          v-if="hasActiveFilters"
          variant="ghost"
          size="sm"
          class="h-9 gap-1.5 text-xs text-gray-600 hover:text-gray-900"
          @click="reset"
        >
          <RotateCcw class="h-3.5 w-3.5" />{{ $t("rateCardPage.filters.reset") }}
        </Button>
      </div>
    </section>

    <template #empty>
      <div class="flex flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 bg-white py-20 text-center">
        <BadgeDollarSign class="mx-auto h-10 w-10 stroke-1 text-gray-400" />
        <p class="mt-3 text-sm font-medium text-gray-700">{{ $t("rateCardPage.empty") }}</p>
        <p class="mt-1 text-xs text-gray-500">{{ $t("rateCardPage.emptyHint") }}</p>
        <div class="mt-4 flex flex-wrap items-center justify-center gap-2">
          <Button v-if="hasActiveFilters" variant="outline" size="sm" @click="reset">
            <RotateCcw class="h-3.5 w-3.5" />{{ $t("rateCardPage.filters.reset") }}
          </Button>
          <Button size="sm" @click="router.push({ name: RouteName.RateCardNew })">
            <Plus class="h-3.5 w-3.5" />{{ $t("rateCardPage.actions.create") }}
          </Button>
        </div>
      </div>
    </template>

    <template v-if="!isInitialLoading && !store.listError && store.items.length">
      <RateCardCards
        class="md:hidden"
        :class="{ 'opacity-60 transition-opacity': store.listLoading }"
        :cards="store.items"
        @open="open"
      />
      <RateCardTable
        class="hidden md:block"
        :class="{ 'opacity-60 transition-opacity': store.listLoading }"
        :cards="store.items"
        @open="open"
      />
    </template>
  </CrudPageLayout>
</template>
