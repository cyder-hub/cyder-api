<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import {
  BadgeDollarSign,
  FilterX,
  Loader2,
  Plus,
  Search,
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
const scenes: BillingScene[] = [
  "CONVERSATION",
  "IMAGE_GENERATION",
  "IMAGE_EDIT",
  "EMBEDDING",
  "RERANK",
  "COUNT_TOKENS",
  "HOSTED_IMAGE_TOOL",
];
async function load(): Promise<void> {
  const filters = parseRateCardRouteQuery(route.query as RateCardRouteQuery);
  name.value = filters.name ?? "";
  scene.value = filters.scene ?? "ALL";
  currency.value = filters.currency ?? "ALL";
  await store.loadList(filters);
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
    :loading="store.listLoading"
    :error="store.listError?.message"
    :empty="!store.items.length"
    state-mode="inline"
    page-class="app-page--fill"
    shell-class="app-page-shell--fill"
    content-class="app-section--fill space-y-4"
    ><template #navigation><PricingTabs model-value="rate-cards" /></template
    ><template #actions
      ><Button variant="outline" @click="router.push({ name: RouteName.LegacyScheduleCheck })">{{ $t("legacyScheduleCheck.entry") }}</Button><Button @click="router.push({ name: RouteName.RateCardNew })"
        ><Plus />{{ $t("rateCardPage.actions.create") }}</Button
      ></template
    ><template #loading
      ><div class="flex justify-center py-20">
        <Loader2 class="animate-spin" /></div
    ></template>
    <template #error="{ error: pageError }">
      <div
        class="rounded-xl border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-700"
        role="alert"
      >
        <p>{{ pageError }}</p>
        <Button class="mt-3" variant="outline" @click="load">{{
          $t("common.retry")
        }}</Button>
      </div>
    </template>
    <section class="rounded-xl border border-gray-200 bg-white p-4">
      <div
        class="grid grid-cols-1 gap-3 sm:grid-cols-[1fr_14rem_10rem_auto_auto] sm:items-end"
      >
        <div>
          <Label for="rate-card-search">{{
            $t("rateCardPage.filters.name")
          }}</Label>
          <div class="relative mt-1.5">
            <Search
              class="absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-gray-400"
            /><Input
              id="rate-card-search"
              v-model="name"
              class="pl-9"
              @keyup.enter="apply"
            />
          </div>
        </div>
        <div>
          <Label for="rate-card-scene-filter">{{
            $t("rateCardV2.scene")
          }}</Label
          ><Select v-model="scene"
            ><SelectTrigger id="rate-card-scene-filter" class="mt-1.5 w-full"
              ><SelectValue /></SelectTrigger
            ><SelectContent
              ><SelectItem value="ALL">{{
                $t("rateCardPage.filters.all")
              }}</SelectItem
              ><SelectItem
                v-for="value in scenes"
                :key="value"
                :value="value"
                >{{ $t(`modelCapabilities.items.${value}.label`) }}</SelectItem
              ></SelectContent
            ></Select
          >
        </div>
        <div>
          <Label for="rate-card-currency">{{
            $t("rateCardPage.filters.currency")
          }}</Label
          ><Select v-model="currency"
            ><SelectTrigger id="rate-card-currency" class="mt-1.5 w-full"
              ><SelectValue /></SelectTrigger
            ><SelectContent
              ><SelectItem value="ALL">{{
                $t("rateCardPage.filters.all")
              }}</SelectItem
              ><SelectItem value="USD">USD</SelectItem
              ><SelectItem value="CNY">CNY</SelectItem></SelectContent
            ></Select
          >
        </div>
        <Button data-rate-card-apply @click="apply">{{
          $t("rateCardPage.filters.apply")
        }}</Button
        ><Button variant="outline" @click="reset"
          ><FilterX />{{ $t("rateCardPage.filters.reset") }}</Button
        >
      </div>
    </section>
    <template #empty
      ><div
        class="rounded-xl border border-dashed border-gray-300 py-20 text-center"
      >
        <BadgeDollarSign class="mx-auto h-10 w-10 text-gray-400" />
        <p class="mt-3 text-sm text-gray-600">{{ $t("rateCardPage.empty") }}</p>
        <Button class="mt-4" variant="outline" @click="reset">{{
          $t("rateCardPage.filters.reset")
        }}</Button>
      </div></template
    >
    <RateCardCards
      class="md:hidden"
      :cards="store.items"
      @open="open"
    /><RateCardTable
      class="hidden md:block"
      :cards="store.items"
      @open="open"
    />
  </CrudPageLayout>
</template>
