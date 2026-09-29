<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import { CalendarDays, Loader2, Plus, Search } from "lucide-vue-next";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import PricingTabs from "@/components/pricing/PricingTabs.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { usePricingScheduleStore } from "@/store/pricingScheduleStore";
import { formatTimestamp } from "@/utils/datetime";

const route = useRoute();
const router = useRouter();
const store = usePricingScheduleStore();
const search = ref("");
const includeArchived = ref(true);
const page = computed(() => {
  const value = Number(route.query.page);
  return Number.isSafeInteger(value) && value > 0 ? value : 1;
});
const pages = computed(() => Math.max(1, Math.ceil(store.list.total / store.list.page_size)));
function syncAndLoad(): void {
  search.value = typeof route.query.name === "string" ? route.query.name : "";
  includeArchived.value = route.query.archived !== "false";
  void store.loadList({ page: page.value, page_size: 20, name: search.value.trim() || undefined, include_archived: includeArchived.value });
}
function apply(nextPage = 1): void {
  void router.replace({ name: RouteName.PricingSchedule, query: {
    ...(search.value.trim() ? { name: search.value.trim() } : {}),
    ...(!includeArchived.value ? { archived: "false" } : {}),
    ...(nextPage > 1 ? { page: String(nextPage) } : {}),
  } });
}
watch(() => route.query, syncAndLoad, { deep: true });
onMounted(syncAndLoad);
onBeforeUnmount(() => store.stop());
</script>

<template>
  <CrudPageLayout :title="$t('pricingSchedulePage.title')" :loading="store.listLoading" :error="store.listError" :empty="!store.list.items.length" state-mode="inline" content-class="space-y-4">
    <template #navigation><PricingTabs model-value="schedules" /></template>
    <template #actions><Button @click="router.push({ name: RouteName.PricingScheduleNew })"><Plus />{{ $t("pricingSchedulePage.create") }}</Button></template>
    <template #loading><div class="flex justify-center py-16"><Loader2 class="animate-spin" /></div></template>
    <template #error="{ error: pageError }"><div role="alert" class="rounded-xl border border-red-200 bg-red-50 p-4 text-sm text-red-700">{{ pageError }}<Button class="ml-3" variant="outline" @click="syncAndLoad">{{ $t("common.retry") }}</Button></div></template>
    <section class="rounded-xl border border-gray-200 bg-white p-4">
      <div class="flex flex-wrap items-end gap-3">
        <div class="min-w-52 flex-1 sm:max-w-sm"><Label for="schedule-search">{{ $t("pricingSchedulePage.search") }}</Label><div class="relative mt-1.5"><Search class="absolute left-3 top-1/2 size-4 -translate-y-1/2 text-gray-400" /><Input id="schedule-search" v-model="search" class="pl-9" @keyup.enter="apply()" /></div></div>
        <div class="flex min-h-10 items-center gap-2"><Checkbox id="schedule-archived" :model-value="includeArchived" @update:model-value="includeArchived = $event === true" /><Label for="schedule-archived">{{ $t("pricingSchedulePage.includeArchived") }}</Label></div>
        <Button variant="outline" @click="apply()">{{ $t("pricingSchedulePage.apply") }}</Button>
      </div>
    </section>
    <template #empty><div class="rounded-xl border border-dashed border-gray-300 py-16 text-center"><CalendarDays class="mx-auto size-10 text-gray-400" /><p class="mt-3 text-sm text-gray-600">{{ $t("pricingSchedulePage.empty") }}</p></div></template>
    <div class="space-y-3 md:hidden">
      <section v-for="item in store.list.items" :key="item.id" class="rounded-xl border border-gray-200 bg-white p-4">
        <div class="flex items-start justify-between gap-2"><h2 class="min-w-0 break-words font-semibold">{{ item.name }}</h2><Badge v-if="item.archived_at !== null" variant="secondary">{{ $t("pricingSchedulePage.archived") }}</Badge></div>
        <p class="mt-1 text-xs text-gray-500">{{ item.name_key }}</p>
        <p class="mt-3 text-sm text-gray-600">{{ $t("pricingSchedulePage.current") }}: {{ item.effective_version_id ? `#${item.versions.find(version => version.id === item.effective_version_id)?.version_no}` : $t("pricingSchedulePage.none") }} · {{ $t("pricingSchedulePage.future") }}: {{ item.future_version_id ? `#${item.versions.find(version => version.id === item.future_version_id)?.version_no}` : $t("pricingSchedulePage.none") }}</p>
        <Button class="mt-3 w-full" variant="outline" @click="router.push({ name: RouteName.PricingScheduleEdit, params: { id: item.id } })">{{ $t("pricingSchedulePage.open") }}</Button>
      </section>
    </div>
    <div class="hidden overflow-x-auto rounded-xl border border-gray-200 bg-white md:block">
      <Table><TableHeader><TableRow><TableHead>{{ $t("pricingScheduleEditor.name") }}</TableHead><TableHead>{{ $t("pricingSchedulePage.current") }}</TableHead><TableHead>{{ $t("pricingSchedulePage.future") }}</TableHead><TableHead>{{ $t("pricingSchedulePage.references") }}</TableHead><TableHead>{{ $t("pricingSchedulePage.updated") }}</TableHead><TableHead /></TableRow></TableHeader><TableBody>
        <TableRow v-for="item in store.list.items" :key="item.id"><TableCell><div class="font-medium">{{ item.name }} <Badge v-if="item.archived_at !== null" variant="secondary">{{ $t("pricingSchedulePage.archived") }}</Badge></div><div class="text-xs text-gray-500">{{ item.name_key }}</div></TableCell><TableCell>{{ item.effective_version_id ? `#${item.versions.find(version => version.id === item.effective_version_id)?.version_no}` : $t("pricingSchedulePage.none") }}</TableCell><TableCell>{{ item.future_version_id ? `#${item.versions.find(version => version.id === item.future_version_id)?.version_no}` : $t("pricingSchedulePage.none") }}</TableCell><TableCell>{{ item.current_reference_count }} / {{ item.future_reference_count }}</TableCell><TableCell>{{ formatTimestamp(item.updated_at) }}</TableCell><TableCell><Button variant="outline" size="sm" @click="router.push({ name: RouteName.PricingScheduleEdit, params: { id: item.id } })">{{ $t("pricingSchedulePage.open") }}</Button></TableCell></TableRow>
      </TableBody></Table>
    </div>
    <div v-if="store.list.total > 0" class="flex flex-wrap items-center justify-between gap-2 text-sm text-gray-600"><span>{{ $t("pricingSchedulePage.total", { count: store.list.total }) }}</span><div class="flex items-center gap-2"><Button variant="outline" size="sm" :disabled="page <= 1" @click="apply(page - 1)">{{ $t("pricingSchedulePage.previous") }}</Button><span>{{ page }} / {{ pages }}</span><Button variant="outline" size="sm" :disabled="page >= pages" @click="apply(page + 1)">{{ $t("pricingSchedulePage.next") }}</Button></div></div>
  </CrudPageLayout>
</template>
