<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { Check, ExternalLink, Search } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { getPricingSchedule, listPricingSchedules } from "@/services/pricingSchedules";
import type { PricingScheduleDetail } from "@/services/types/pricingSchedules";
import { formatClock } from "@/pages/pricing-schedule/composables/scheduleEditor";
import { formatTimestamp } from "@/utils/datetime";
import { scheduleFailureMessage } from "@/pages/pricing-schedule/composables/schedulePageState";

const props = defineProps<{ modelValue: number | null; disabled?: boolean }>();
const emit = defineEmits<{ "update:modelValue": [value: number | null] }>();
const search = ref("");
const page = ref(1);
const total = ref(0);
const items = ref<PricingScheduleDetail[]>([]);
const selected = ref<PricingScheduleDetail | null>(null);
const loading = ref(false);
const error = ref<string | null>(null);
let listController: AbortController | null = null;
let detailController: AbortController | null = null;
let requestId = 0;
const currentVersion = computed(() => selected.value?.versions.find((item) => item.id === selected.value?.effective_version_id) ?? null);
const futureVersion = computed(() => selected.value?.versions.find((item) => item.id === selected.value?.future_version_id) ?? null);
const summaryVersion = computed(() => currentVersion.value ?? futureVersion.value);
function ruleSummary(): string {
  return summaryVersion.value?.payload.rules.map((rule) => `${rule.name}: ${rule.intervals.map((interval) => `${formatClock(interval.start_minute)}–${formatClock(interval.end_minute)}`).join(", ")}`).join(" · ") ?? "";
}
async function loadList(nextPage = 1): Promise<void> {
  listController?.abort();
  const controller = new AbortController(); listController = controller;
  const current = ++requestId;
  loading.value = true; error.value = null;
  try {
    const result = await listPricingSchedules({ page: nextPage, page_size: 20, name: search.value.trim() || undefined, include_archived: false }, controller.signal);
    if (current === requestId) { items.value = result.items; total.value = result.total; page.value = result.page; }
  } catch (cause) { if (!controller.signal.aborted && current === requestId) error.value = scheduleFailureMessage(cause, "Could not load pricing schedules"); }
  finally { if (current === requestId) loading.value = false; }
}
async function loadSelected(id: number | null): Promise<void> {
  detailController?.abort();
  if (id === null) { selected.value = null; return; }
  const fromList = items.value.find((item) => item.id === id);
  if (fromList) { selected.value = fromList; return; }
  const controller = new AbortController(); detailController = controller;
  try { const value = await getPricingSchedule(id, controller.signal); if (!controller.signal.aborted) selected.value = value; }
  catch (cause) { if (!controller.signal.aborted) error.value = scheduleFailureMessage(cause, "Could not load the selected schedule"); }
}
function select(item: PricingScheduleDetail): void { selected.value = item; emit("update:modelValue", item.id); }
watch(() => props.modelValue, (id) => void loadSelected(id), { immediate: true });
onMounted(() => void loadList());
onBeforeUnmount(() => { listController?.abort(); detailController?.abort(); requestId++; });
</script>

<template>
  <section data-rate-card-schedule-picker class="rounded-xl border border-gray-200/80 bg-gray-50/60 p-4">
    <h3 class="text-sm font-semibold text-gray-900">{{ $t("rateCardSchedule.scheduleTitle") }}</h3>
    <p class="mt-1 text-xs text-gray-500">{{ $t("rateCardSchedule.scheduleImpact") }}</p>
    <div v-if="selected" class="mt-3 rounded-lg border border-gray-200/80 bg-white p-3.5">
      <div class="flex flex-wrap items-center gap-2">
        <span class="text-sm font-semibold text-gray-900">{{ selected.name }}</span>
        <Badge v-if="selected.archived_at !== null" variant="secondary">{{ $t("pricingSchedulePage.archived") }}</Badge>
      </div>
      <p class="mt-1 text-xs text-gray-600">{{ summaryVersion?.payload.timezone ?? "—" }} · {{ $t("pricingSchedulePage.current") }} {{ currentVersion ? formatTimestamp(currentVersion.effective_from) : $t("pricingSchedulePage.none") }} · {{ $t("pricingSchedulePage.future") }} {{ futureVersion ? formatTimestamp(futureVersion.effective_from) : $t("pricingSchedulePage.none") }}</p>
      <p v-if="ruleSummary()" class="mt-1 text-xs text-gray-500">{{ ruleSummary() }}</p>
      <div class="mt-2.5 flex flex-wrap items-center gap-2 border-t border-gray-100 pt-2.5">
        <RouterLink class="inline-flex items-center gap-1 text-xs font-medium text-gray-900 underline underline-offset-2" :to="{ name: RouteName.PricingScheduleEdit, params: { id: selected.id } }">
          <ExternalLink class="size-3.5" />{{ $t("rateCardSchedule.manageSchedule") }}
        </RouterLink>
        <Button variant="ghost" size="sm" class="h-7 min-h-0 px-2 text-xs text-gray-600 sm:h-7 sm:min-h-0" :disabled="disabled" @click="emit('update:modelValue', null)">
          {{ $t("rateCardSchedule.clearSchedule") }}
        </Button>
      </div>
    </div>
    <div class="mt-3 flex flex-wrap gap-2">
      <div class="relative min-w-48 flex-1">
        <Label for="rate-card-schedule-search" class="sr-only">{{ $t("rateCardSchedule.searchSchedule") }}</Label>
        <Search class="pointer-events-none absolute left-3 top-1/2 size-3.5 -translate-y-1/2 text-gray-400" />
        <Input id="rate-card-schedule-search" v-model="search" class="h-9 bg-white pl-8.5 text-sm" :placeholder="$t('rateCardSchedule.searchSchedule')" :disabled="disabled" @keyup.enter="loadList(1)" />
      </div>
      <Button variant="outline" size="sm" class="h-9 bg-white" :disabled="disabled || loading" @click="loadList(1)">{{ $t("pricingSchedulePage.apply") }}</Button>
    </div>
    <p v-if="error" role="alert" class="mt-2 text-sm text-red-700">{{ error }}</p>
    <p v-if="!loading && !items.length" class="mt-3 text-xs text-gray-500">{{ $t("rateCardSchedule.noSchedules") }}</p>
    <div v-else class="mt-3 max-h-56 space-y-1.5 overflow-y-auto">
      <Button
        v-for="item in items"
        :key="item.id"
        variant="ghost"
        class="flex h-auto min-h-10 w-full items-center justify-between gap-2 whitespace-normal rounded-lg border px-3 py-2 text-left sm:h-auto"
        :class="item.id === modelValue ? 'border-gray-900/25 bg-white text-gray-950' : 'border-transparent bg-white/70 hover:border-gray-200 hover:bg-white'"
        :disabled="disabled"
        :aria-pressed="item.id === modelValue"
        @click="select(item)"
      >
        <span class="min-w-0 flex-1">
          <span class="block text-sm font-medium text-gray-900">{{ item.name }}</span>
          <span class="block text-xs text-gray-500">{{ item.versions.find(version => version.id === item.effective_version_id)?.payload.timezone ?? item.versions[0]?.payload.timezone }}</span>
        </span>
        <Check v-if="item.id === modelValue" class="h-4 w-4 shrink-0 text-gray-900" />
      </Button>
    </div>
    <div v-if="total > 20" class="mt-3 flex items-center justify-end gap-2 text-xs">
      <Button variant="outline" size="sm" class="bg-white" :disabled="page <= 1 || loading" @click="loadList(page - 1)">{{ $t("pricingSchedulePage.previous") }}</Button>
      <span class="tabular-nums text-gray-500">{{ page }} / {{ Math.ceil(total / 20) }}</span>
      <Button variant="outline" size="sm" class="bg-white" :disabled="page * 20 >= total || loading" @click="loadList(page + 1)">{{ $t("pricingSchedulePage.next") }}</Button>
    </div>
  </section>
</template>
