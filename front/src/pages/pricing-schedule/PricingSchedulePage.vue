<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { CalendarDays, Plus, Search, X } from "lucide-vue-next";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import PricingTabs from "@/components/pricing/PricingTabs.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Skeleton } from "@/components/ui/skeleton";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { usePricingScheduleStore } from "@/store/pricingScheduleStore";
import { formatTimestamp } from "@/utils/datetime";

const route = useRoute();
const router = useRouter();
const store = usePricingScheduleStore();
const search = ref("");
const includeArchived = ref(true);
const hasLoadedOnce = ref(false);
const page = computed(() => {
  const value = Number(route.query.page);
  return Number.isSafeInteger(value) && value > 0 ? value : 1;
});
const pages = computed(() => Math.max(1, Math.ceil(store.list.total / store.list.page_size)));
const isInitialLoading = computed(
  () => store.listLoading && !hasLoadedOnce.value && !store.list.items.length,
);

async function syncAndLoad(): Promise<void> {
  search.value = typeof route.query.name === "string" ? route.query.name : "";
  includeArchived.value = route.query.archived !== "false";
  await store.loadList({ page: page.value, page_size: 20, name: search.value.trim() || undefined, include_archived: includeArchived.value });
  hasLoadedOnce.value = true;
}
function apply(nextPage = 1): void {
  void router.replace({ name: RouteName.PricingSchedule, query: {
    ...(search.value.trim() ? { name: search.value.trim() } : {}),
    ...(!includeArchived.value ? { archived: "false" } : {}),
    ...(nextPage > 1 ? { page: String(nextPage) } : {}),
  } });
}
function toggleArchived(value: boolean | "indeterminate"): void {
  includeArchived.value = value === true;
  apply(1);
}
function clearSearch(): void {
  search.value = "";
  apply(1);
}
watch(() => route.query, () => void syncAndLoad(), { deep: true });
onMounted(() => void syncAndLoad());
onBeforeUnmount(() => store.stop());
</script>

<template>
  <CrudPageLayout
    :title="$t('pricingSchedulePage.title')"
    :loading="isInitialLoading"
    :error="store.listError"
    :empty="!isInitialLoading && !store.listLoading && !store.list.items.length"
    state-mode="inline"
    page-class="app-page--fill"
    shell-class="app-page-shell--fill"
    content-class="app-section--fill"
  >
    <template #navigation>
      <PricingTabs model-value="schedules">
        <template #actions>
          <Button class="w-full sm:w-auto" @click="router.push({ name: RouteName.PricingScheduleNew })">
            <Plus class="h-4 w-4" />{{ $t("pricingSchedulePage.create") }}
          </Button>
        </template>
      </PricingTabs>
    </template>
    <template #loading>
      <div class="overflow-hidden rounded-xl border border-gray-200/80 bg-white">
        <div class="grid grid-cols-6 gap-4 border-b border-gray-200/80 bg-gray-50/80 px-4 py-3">
          <Skeleton v-for="i in 6" :key="i" class="h-3.5 w-20" />
        </div>
        <div class="divide-y divide-gray-100">
          <div v-for="i in 5" :key="i" class="grid grid-cols-6 items-center gap-4 px-4 py-3.5">
            <Skeleton class="h-4 w-32" />
            <Skeleton class="h-3.5 w-28" />
            <Skeleton class="h-3.5 w-28" />
            <Skeleton class="h-4 w-14" />
            <Skeleton class="h-3.5 w-28" />
            <Skeleton class="ml-auto h-7 w-16" />
          </div>
        </div>
      </div>
    </template>
    <template #error="{ error: pageError }">
      <div role="alert" class="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700">
        <p>{{ pageError }}</p>
        <Button class="mt-3" variant="outline" size="sm" @click="syncAndLoad">{{ $t("common.retry") }}</Button>
      </div>
    </template>

    <section class="rounded-xl border border-gray-200/80 bg-white p-3">
      <div class="flex flex-col gap-2.5 sm:flex-row sm:items-center">
        <div class="relative min-w-0 flex-1 sm:max-w-md">
          <Label for="schedule-search" class="sr-only">{{ $t("pricingSchedulePage.search") }}</Label>
          <Search class="pointer-events-none absolute left-3 top-1/2 size-3.5 -translate-y-1/2 text-gray-400" />
          <Input
            id="schedule-search"
            v-model="search"
            :placeholder="$t('pricingSchedulePage.search')"
            class="h-9 bg-gray-50/50 pl-8.5 pr-8 text-sm focus-visible:bg-white"
            @keyup.enter="apply()"
          />
          <Button
            v-if="search"
            type="button"
            variant="ghost"
            size="icon-sm"
            class="absolute top-1/2 right-1 h-7 w-7 min-h-0 -translate-y-1/2 text-gray-400 hover:text-gray-700 sm:h-7 sm:w-7"
            :aria-label="$t('common.clear')"
            @click="clearSearch"
          >
            <X class="h-3.5 w-3.5" />
          </Button>
        </div>
        <div class="flex flex-wrap items-center gap-3">
          <div class="flex items-center gap-2">
            <Checkbox id="schedule-archived" :model-value="includeArchived" @update:model-value="toggleArchived" />
            <Label for="schedule-archived" class="cursor-pointer text-xs text-gray-700">{{ $t("pricingSchedulePage.includeArchived") }}</Label>
          </div>
          <Button variant="outline" size="sm" class="h-9 px-3 text-xs" @click="apply()">{{ $t("pricingSchedulePage.apply") }}</Button>
        </div>
      </div>
    </section>

    <template #empty>
      <div class="flex flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 bg-white py-20 text-center">
        <CalendarDays class="mx-auto size-10 stroke-1 text-gray-400" />
        <p class="mt-3 text-sm font-medium text-gray-600">{{ $t("pricingSchedulePage.empty") }}</p>
      </div>
    </template>

    <template v-if="!isInitialLoading && !store.listError && store.list.items.length">
      <div class="grid grid-cols-1 gap-3 md:hidden" :class="{ 'opacity-60 transition-opacity': store.listLoading }">
        <article
          v-for="item in store.list.items"
          :key="item.id"
          class="rounded-xl border border-gray-200/80 bg-white p-4"
        >
          <div class="flex items-start justify-between gap-2">
            <Button
              variant="link"
              class="h-auto min-w-0 truncate p-0 text-left font-semibold text-gray-900 sm:h-auto"
              @click="router.push({ name: RouteName.PricingScheduleEdit, params: { id: item.id } })"
            >
              {{ item.name }}
            </Button>
            <Badge v-if="item.archived_at !== null" variant="outline" class="shrink-0 border-gray-200 bg-gray-100 text-gray-600">
              {{ $t("pricingSchedulePage.archived") }}
            </Badge>
          </div>
          <dl class="mt-3 grid grid-cols-2 gap-2 text-xs">
            <div>
              <dt class="text-gray-500">{{ $t("pricingSchedulePage.current") }}</dt>
              <dd class="mt-0.5 font-mono text-gray-800">
                {{ item.effective_version_id ? formatTimestamp(item.versions.find(version => version.id === item.effective_version_id)!.effective_from) : $t("pricingSchedulePage.none") }}
              </dd>
            </div>
            <div>
              <dt class="text-gray-500">{{ $t("pricingSchedulePage.future") }}</dt>
              <dd class="mt-0.5 font-mono text-gray-800">
                {{ item.future_version_id ? formatTimestamp(item.versions.find(version => version.id === item.future_version_id)!.effective_from) : $t("pricingSchedulePage.none") }}
              </dd>
            </div>
          </dl>
          <div class="mt-3 flex items-center justify-between border-t border-gray-100 pt-3 text-xs text-gray-500">
            <span>{{ $t("pricingSchedulePage.references") }}: <strong class="font-mono text-gray-800">{{ item.current_reference_count }} / {{ item.future_reference_count }}</strong></span>
            <Button size="sm" variant="outline" @click="router.push({ name: RouteName.PricingScheduleEdit, params: { id: item.id } })">
              {{ $t("pricingSchedulePage.open") }}
            </Button>
          </div>
        </article>
      </div>

      <div
        class="app-table-region hidden overflow-hidden rounded-xl border border-gray-200/80 bg-white md:block"
        :class="{ 'opacity-60 transition-opacity': store.listLoading }"
      >
        <Table scroll>
          <TableHeader sticky>
            <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
              <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("pricingScheduleEditor.name") }}</TableHead>
              <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("pricingSchedulePage.current") }}</TableHead>
              <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("pricingSchedulePage.future") }}</TableHead>
              <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("pricingSchedulePage.references") }}</TableHead>
              <TableHead class="text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("pricingSchedulePage.updated") }}</TableHead>
              <TableHead class="text-right text-[11px] font-medium uppercase tracking-wider text-gray-500">{{ $t("common.actions") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow
              v-for="item in store.list.items"
              :key="item.id"
              class="border-b border-gray-100 transition-colors hover:bg-gray-50/70"
            >
              <TableCell>
                <div class="flex flex-wrap items-center gap-2">
                  <Button
                    variant="link"
                    class="h-auto p-0 text-left font-semibold text-gray-900 hover:text-gray-700 sm:h-auto"
                    @click="router.push({ name: RouteName.PricingScheduleEdit, params: { id: item.id } })"
                  >
                    {{ item.name }}
                  </Button>
                  <Badge v-if="item.archived_at !== null" variant="outline" class="border-gray-200 bg-gray-100 text-[11px] text-gray-600">
                    {{ $t("pricingSchedulePage.archived") }}
                  </Badge>
                </div>
              </TableCell>
              <TableCell class="whitespace-nowrap font-mono text-xs text-gray-700">
                {{ item.effective_version_id ? formatTimestamp(item.versions.find(version => version.id === item.effective_version_id)!.effective_from) : $t("pricingSchedulePage.none") }}
              </TableCell>
              <TableCell class="whitespace-nowrap font-mono text-xs text-gray-600">
                {{ item.future_version_id ? formatTimestamp(item.versions.find(version => version.id === item.future_version_id)!.effective_from) : $t("pricingSchedulePage.none") }}
              </TableCell>
              <TableCell class="font-mono text-xs tabular-nums text-gray-700">
                {{ item.current_reference_count }} / {{ item.future_reference_count }}
              </TableCell>
              <TableCell class="whitespace-nowrap font-mono text-xs text-gray-500">
                {{ formatTimestamp(item.updated_at) }}
              </TableCell>
              <TableCell class="text-right">
                <Button
                  variant="ghost"
                  size="sm"
                  class="h-8 px-2.5 text-xs text-gray-700 hover:text-gray-950"
                  @click="router.push({ name: RouteName.PricingScheduleEdit, params: { id: item.id } })"
                >
                  {{ $t("pricingSchedulePage.open") }}
                </Button>
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>

      <div
        v-if="store.list.total > 0"
        data-table-pagination
        class="flex shrink-0 flex-wrap items-center justify-between gap-2 text-xs text-gray-500"
      >
        <span>{{ $t("pricingSchedulePage.total", { count: store.list.total }) }}</span>
        <div class="flex items-center gap-2">
          <Button variant="outline" size="sm" :disabled="page <= 1" @click="apply(page - 1)">{{ $t("pricingSchedulePage.previous") }}</Button>
          <span class="tabular-nums">{{ page }} / {{ pages }}</span>
          <Button variant="outline" size="sm" :disabled="page >= pages" @click="apply(page + 1)">{{ $t("pricingSchedulePage.next") }}</Button>
        </div>
      </div>
    </template>
  </CrudPageLayout>
</template>
