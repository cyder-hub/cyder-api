<script setup lang="ts">
import { createInitialRead } from "@/services/initialRead";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { ArrowUpRight, Box, Check, ChevronsUpDown, Copy, Grid2X2, List, Search, X } from "lucide-vue-next";
import { useAuthStore } from "@/store/authStore";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Skeleton } from "@/components/ui/skeleton";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import {
  Pagination,
  PaginationContent,
  PaginationEllipsis,
  PaginationFirst,
  PaginationItem,
  PaginationLast,
  PaginationNext,
  PaginationPrevious,
} from "@/components/ui/pagination";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { listSelfModels } from "@/services/selfModels";
import type { SelfModelPage, SelfModelRow } from "@/services/types/selfModels";
import { toastController } from "@/services/uiFeedback";
import { copyText } from "@/utils/clipboard";
import { accountViewPreferenceKey, callableNames, hasPriceDetails } from "./modelState";
import SelfModelNames from "./SelfModelNames.vue";
import SelfPricePopover from "./SelfPricePopover.vue";
import SelfConnectionGuide from "./SelfConnectionGuide.vue";

const { t } = useAppI18n();
const auth = useAuthStore();
const PAGE_SIZE = 20;
const mode = ref<"cards" | "table">("cards");
const searchDraft = ref("");
const search = ref("");
const providerIds = ref<number[]>([]);
const providerSearch = ref("");
const billing = ref<"ALL" | "FREE" | "PAID">("ALL");
const onlyLogical = ref(false);
const page = ref(1);
const catalog = ref<SelfModelPage | null>(null);
const providers = ref<SelfModelPage["providers"]>([]);
const loading = ref(true);
const failureReason = ref<SelfQueryReason>("UNAVAILABLE");
const failed = ref(false);
const priceEpoch = ref(0);
const copiedName = ref<string | null>(null);
const connectionGuide = ref<InstanceType<typeof SelfConnectionGuide> | null>(null);

let copyTimer: ReturnType<typeof setTimeout> | null = null;
function openGuide(row: SelfModelRow): void {
  const entries = names(row);
  if (entries[0]) void connectionGuide.value?.open(entries, entries[0].name);
}

let controller: AbortController | null = null;
let readSignature = "";
let searchTimer: ReturnType<typeof setTimeout> | null = null;

const hasFilters = computed(() => Boolean(search.value || providerIds.value.length || billing.value !== "ALL" || onlyLogical.value));
const filteredProviders = computed(() => {
  const needle = providerSearch.value.trim().toLowerCase();
  if (!needle) return providers.value;
  return providers.value.filter((provider) => provider.name.toLowerCase().includes(needle) || provider.key.toLowerCase().includes(needle));
});

function viewKey(): string | null {
  return auth.subject ? accountViewPreferenceKey(auth.subject.user_id) : null;
}
function setMode(next: unknown): void {
  if (next !== "cards" && next !== "table") return;
  mode.value = next;
  const key = viewKey();
  if (key) {
    try {
      localStorage.setItem(key, next);
    } catch {
      /* Browser storage may be unavailable. */
    }
  }
}

async function load(): Promise<void> {
  if (accountVerificationState().pending) return;
  const signature = JSON.stringify([search.value, providerIds.value, billing.value, onlyLogical.value, page.value]);
  if (controller && readSignature === signature) return;
  controller?.abort();
  const current = new AbortController();
  controller = current;
  readSignature = signature;
  loading.value = true;
  failed.value = false;
  failureReason.value = "UNAVAILABLE";
  try {
    const result = await listSelfModels(
      {
        search: search.value || undefined,
        provider_ids: providerIds.value.length ? providerIds.value.join(",") : undefined,
        billing: billing.value === "ALL" ? undefined : billing.value,
        only_logical: onlyLogical.value,
        limit: PAGE_SIZE,
        offset: (page.value - 1) * PAGE_SIZE,
      },
      current.signal,
    );
    if (current.signal.aborted || controller !== current) return;
    if (result.total > 0 && !result.items.length && page.value > 1) {
      page.value -= 1;
      void load();
      return;
    }
    if (catalog.value?.access_state_id !== result.access_state_id) {
      priceEpoch.value += 1;
      if (connectionGuide.value?.isOpen()) {
        connectionGuide.value.close();
        toastController.info(t("selfConnection.errors.changed"));
      }
    }
    catalog.value = result;
    providers.value = result.providers;
  } catch (failure) {
    if (!current.signal.aborted && controller === current) {
      failed.value = true;
      failureReason.value = selfQueryReason(failure);
    }
  } finally {
    if (controller === current) {
      controller = null;
      loading.value = false;
    }
  }
}

function filterChanged(): void {
  connectionGuide.value?.close();
  page.value = 1;
  priceEpoch.value += 1;
  void load();
}
function cancelSearch(): void {
  if (searchTimer !== null) {
    clearTimeout(searchTimer);
    searchTimer = null;
  }
}
function applySearch(): void {
  cancelSearch();
  const next = searchDraft.value.trim();
  if (next === search.value) return;
  search.value = next;
  filterChanged();
}
function scheduleSearch(value: string | number): void {
  searchDraft.value = String(value);
  cancelSearch();
  if (searchDraft.value.trim() !== search.value) searchTimer = setTimeout(applySearch, 300);
}
function clearSearch(): void {
  searchDraft.value = "";
  applySearch();
}
function chooseBilling(value: unknown): void {
  if (value !== "ALL" && value !== "FREE" && value !== "PAID") return;
  if (value === billing.value) return;
  billing.value = value;
  filterChanged();
}
function toggleProvider(id: number, checked: boolean): void {
  providerIds.value = checked ? [...providerIds.value, id] : providerIds.value.filter((value) => value !== id);
  filterChanged();
}
function clearProviders(): void {
  if (!providerIds.value.length) return;
  providerIds.value = [];
  filterChanged();
}
function toggleLogical(checked: boolean): void {
  onlyLogical.value = checked;
  filterChanged();
}
function reset(): void {
  cancelSearch();
  search.value = "";
  searchDraft.value = "";
  providerIds.value = [];
  providerSearch.value = "";
  billing.value = "ALL";
  onlyLogical.value = false;
  filterChanged();
}
function changePage(next: number): void {
  if (next === page.value) return;
  connectionGuide.value?.close();
  page.value = next;
  priceEpoch.value += 1;
  void load();
}
async function copyName(name: string): Promise<void> {
  if (await copyText(name)) {
    copiedName.value = name;
    if (copyTimer !== null) clearTimeout(copyTimer);
    copyTimer = setTimeout(() => {
      if (copiedName.value === name) copiedName.value = null;
      copyTimer = null;
    }, 1500);
    toastController.success(t("selfModels.copied"));
  } else {
    toastController.error(t("selfModels.copyFailed"));
  }
}
function clearScope(): void {
  cancelSearch();
  if (copyTimer !== null) {
    clearTimeout(copyTimer);
    copyTimer = null;
  }
  copiedName.value = null;
  failed.value = false;
  failureReason.value = "UNAVAILABLE";
  connectionGuide.value?.close();
  controller?.abort();
  catalog.value = null;
  providers.value = [];
  providerSearch.value = "";
  priceEpoch.value += 1;
  search.value = "";
  searchDraft.value = "";
  providerIds.value = [];
  billing.value = "ALL";
  onlyLogical.value = false;
  page.value = 1;
}

const stopScope = onAccountScopeChange(clearScope);
const initialRead = createInitialRead(load, () => accountVerificationState().pending);
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending) {
    cancelSearch();
    controller?.abort();
    controller = null;
    loading.value = false;
    connectionGuide.value?.close();
    priceEpoch.value++;
  } else {
    initialRead();
  }
});

onMounted(() => {
  const key = viewKey();
  if (key) {
    try {
      mode.value = localStorage.getItem(key) === "table" ? "table" : "cards";
    } catch {
      mode.value = "cards";
    }
  }
  initialRead();
});
onBeforeUnmount(() => {
  stopScope();
  stopVerification();
  clearScope();
});

function names(row: SelfModelRow): ReturnType<typeof callableNames> {
  return callableNames(row);
}
function primaryCallable(row: SelfModelRow): ReturnType<typeof callableNames>[number] | null {
  if (row.direct_name && row.direct_names.includes(row.direct_name)) {
    return { kind: "direct", name: row.direct_name };
  }
  return names(row)[0] ?? null;
}
function extraCallables(row: SelfModelRow): ReturnType<typeof callableNames> {
  const primary = primaryCallable(row);
  if (!primary) return [];
  return names(row).filter((entry) => entry.name !== primary.name);
}
function sceneSummary(row: SelfModelRow): string {
  return row.scenes.map((scene) => t(`modelCapabilities.items.${scene.scene}.label`)).join(" / ");
}
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell" data-self-models>
      <!-- Unified Compact Filter Toolbar -->
      <div
        class="flex flex-wrap items-center gap-2 border-b border-gray-100 pb-4"
        data-model-filters
      >
        <!-- Leading Search -->
        <div class="relative min-w-0 flex-1 basis-full sm:basis-56 sm:max-w-72">
          <Search class="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-gray-400" aria-hidden="true" />
          <Input
            id="self-model-search"
            :model-value="searchDraft"
            maxlength="100"
            class="h-9 bg-white pl-8 pr-8 text-sm"
            :aria-label="t('selfModels.search')"
            :placeholder="t('selfModels.searchPlaceholder')"
            @update:model-value="scheduleSearch"
            @keydown.enter="applySearch"
          />
          <Button
            v-if="searchDraft"
            variant="ghost"
            size="icon"
            class="absolute right-1 top-1/2 size-7 -translate-y-1/2 text-gray-400 hover:text-gray-700"
            :aria-label="t('common.clear')"
            @click="clearSearch"
          >
            <X class="size-3.5" />
          </Button>
        </div>

        <!-- Provider Multi-Select Popover -->
        <Popover @update:open="open => { if (!open) providerSearch = ''; }">
          <PopoverTrigger as-child>
            <Button
              variant="outline"
              class="h-9 gap-2 px-3 font-normal transition-colors hover:bg-gray-50"
              :class="providerIds.length ? 'border-gray-300 bg-gray-50/80 text-gray-900' : 'bg-white text-gray-700'"
            >
              <span>{{ t("selfModels.providers", { count: providerIds.length }) }}</span>
              <ChevronsUpDown class="size-3.5 shrink-0 text-gray-400" aria-hidden="true" />
            </Button>
          </PopoverTrigger>
          <PopoverContent
            class="w-72 max-w-[calc(100vw-2rem)] overflow-hidden rounded-lg border-gray-200/90 bg-white p-0 shadow-sm"
            align="start"
          >
            <div v-if="providers.length" class="flex items-center gap-1.5 border-b border-gray-100 bg-gray-50/60 p-2">
              <div class="relative min-w-0 flex-1">
                <Search class="pointer-events-none absolute left-2 top-1/2 size-3.5 -translate-y-1/2 text-gray-400" aria-hidden="true" />
                <Input
                  v-model="providerSearch"
                  maxlength="100"
                  class="h-8 bg-white pl-7 text-xs"
                  :placeholder="t('selfModels.provider')"
                  :aria-label="t('selfModels.provider')"
                />
              </div>
              <Button
                v-if="providerIds.length"
                variant="ghost"
                size="sm"
                class="h-8 shrink-0 px-2 text-xs text-gray-500 hover:text-gray-900"
                @click="clearProviders"
              >
                {{ t("common.clear") }}
              </Button>
            </div>
            <div class="max-h-60 overflow-y-auto p-1.5">
              <label
                v-for="provider in filteredProviders"
                :key="provider.id"
                class="flex cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-xs transition-colors hover:bg-gray-50 sm:text-sm"
              >
                <Checkbox
                  :model-value="providerIds.includes(provider.id)"
                  @update:model-value="toggleProvider(provider.id, Boolean($event))"
                />
                <span class="min-w-0 flex-1 break-words text-gray-800">{{ provider.name }}</span>
              </label>
              <p v-if="!filteredProviders.length" class="px-2 py-3 text-center text-xs text-gray-400">
                {{ t("selfModels.noProviders") }}
              </p>
            </div>
          </PopoverContent>
        </Popover>

        <!-- Billing Segmented Toggle -->
        <ToggleGroup
          type="single"
          variant="outline"
          size="sm"
          :model-value="billing"
          :aria-label="t('selfModels.billing')"
          class="h-9"
          @update:model-value="chooseBilling"
        >
          <ToggleGroupItem value="ALL" class="h-9 px-2.5 text-xs">{{ t("selfModels.allBilling") }}</ToggleGroupItem>
          <ToggleGroupItem value="FREE" class="h-9 px-2.5 text-xs">{{ t("selfModels.free") }}</ToggleGroupItem>
          <ToggleGroupItem value="PAID" class="h-9 px-2.5 text-xs">{{ t("selfModels.paid") }}</ToggleGroupItem>
        </ToggleGroup>

        <!-- Logical Only Chip Toggle -->
        <label
          class="inline-flex h-9 cursor-pointer select-none items-center gap-2 rounded-md border px-3 text-xs font-medium transition-colors"
          :class="
            onlyLogical
              ? 'border-gray-300 bg-gray-50/80 text-gray-900'
              : 'border-input bg-white text-gray-600 hover:bg-gray-50 hover:text-gray-900'
          "
        >
          <Checkbox :model-value="onlyLogical" @update:model-value="toggleLogical(Boolean($event))" />
          <span>{{ t("selfModels.onlyLogical") }}</span>
        </label>

        <!-- Right Controls: Reset & View Switcher -->
        <div class="ml-auto flex items-center gap-1.5">
          <Button
            variant="ghost"
            size="sm"
            class="h-9 px-2.5 text-xs text-gray-500 hover:bg-gray-100/80 hover:text-gray-900"
            :disabled="!hasFilters && !searchDraft"
            @click="reset"
          >
            {{ t("selfModels.reset") }}
          </Button>
          <ToggleGroup type="single" :model-value="mode" variant="outline" size="sm" @update:model-value="setMode">
            <ToggleGroupItem value="cards" :aria-label="t('selfModels.cards')" class="size-9 px-0">
              <Grid2X2 class="size-4" />
            </ToggleGroupItem>
            <ToggleGroupItem value="table" :aria-label="t('selfModels.table')" class="size-9 px-0">
              <List class="size-4" />
            </ToggleGroupItem>
          </ToggleGroup>
        </div>
      </div>

      <SelfErrorNotice
        v-if="failed"
        context="query"
        :reason="failureReason"
        :title="t('selfModels.loadFailed')"
        retry-read
        @retry="load"
      />

      <!-- Zero-Jump Loading Skeletons (initial load only) -->
      <template v-if="loading && !catalog">
        <span role="status" class="sr-only">{{ t("common.loading") }}</span>
        <div
          v-if="mode === 'cards'"
          class="grid auto-rows-fr grid-cols-[repeat(auto-fill,minmax(min(100%,19rem),1fr))] items-stretch gap-4"
        >
          <div
            v-for="index in 6"
            :key="index"
            class="flex h-full min-h-[10.75rem] flex-col rounded-xl border border-gray-200/80 bg-white p-4"
          >
            <div class="flex min-h-5 items-center justify-between gap-2">
              <Skeleton class="h-3.5 w-32" />
              <Skeleton class="h-5 w-11 rounded-full" />
            </div>
            <Skeleton class="mt-2 h-6 w-40" />
            <Skeleton class="mt-2 h-8 w-full rounded-lg" />
            <div class="mt-auto flex items-center justify-between gap-2 border-t border-gray-100 pt-2.5">
              <Skeleton class="h-7 w-14 rounded-md" />
              <Skeleton class="h-7 w-16 rounded-lg" />
            </div>
          </div>
        </div>

        <div v-else class="overflow-hidden rounded-lg border border-gray-200 bg-white">
          <Table scroll>
            <TableHeader>
              <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
                <TableHead class="text-xs font-medium text-gray-500">{{ t("selfModels.provider") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("selfModels.model") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("selfModels.billing") }}</TableHead>
                <TableHead class="w-[38%] text-xs font-medium text-gray-500">{{ t("selfModels.callNames") }}</TableHead>
                <TableHead class="text-right text-xs font-medium text-gray-500">{{ t("common.actions") }}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              <TableRow v-for="index in 6" :key="index" class="hover:bg-transparent">
                <TableCell><Skeleton class="h-4 w-24" /></TableCell>
                <TableCell>
                  <div class="space-y-1.5">
                    <Skeleton class="h-4 w-36" />
                    <Skeleton class="h-4 w-16 rounded-sm" />
                  </div>
                </TableCell>
                <TableCell><Skeleton class="h-5 w-12 rounded-full" /></TableCell>
                <TableCell>
                  <div class="flex gap-1.5">
                    <Skeleton class="h-6 w-36 rounded-md" />
                    <Skeleton class="h-6 w-24 rounded-md" />
                  </div>
                </TableCell>
                <TableCell class="text-right">
                  <div class="flex justify-end gap-1.5">
                    <Skeleton class="size-7 rounded-md" />
                    <Skeleton class="h-7 w-14 rounded-md" />
                  </div>
                </TableCell>
              </TableRow>
            </TableBody>
          </Table>
        </div>

        <div class="flex min-h-9 items-center justify-between gap-3 border-t border-gray-100 pt-3">
          <Skeleton class="h-4 w-32" />
        </div>
      </template>

      <template v-else-if="catalog">
        <span v-if="loading" role="status" class="sr-only">{{ t("common.loading") }}</span>
        <div
          v-if="catalog.total === 0"
          class="flex flex-col items-center justify-center rounded-xl border border-gray-100 bg-gray-50/50 py-16 text-center transition-opacity duration-150"
          :class="loading && 'pointer-events-none opacity-60'"
        >
          <Box class="h-9 w-9 stroke-1 text-gray-300" aria-hidden="true" />
          <p class="mt-2.5 text-sm font-medium text-gray-500">{{ t("selfModels.empty") }}</p>
        </div>

        <template v-else>
          <!-- Layered Editorial Cards View -->
          <div
            v-if="mode === 'cards'"
            class="grid auto-rows-fr grid-cols-[repeat(auto-fill,minmax(min(100%,19rem),1fr))] items-stretch gap-4 transition-opacity duration-150"
            :class="loading && 'pointer-events-none opacity-60'"
          >
            <article
              v-for="row in catalog.items"
              :key="row.model_id"
              class="group flex h-full min-w-0 flex-col rounded-xl border border-gray-200/80 bg-white p-4 transition-colors hover:border-gray-300"
              data-model-card
            >
              <!-- Layer 1: Provider · Capabilities (plain text) + Billing pill -->
              <div class="flex min-h-5 items-center justify-between gap-2">
                <div class="flex min-w-0 items-center gap-1.5 text-xs">
                  <span class="shrink-0 truncate font-medium text-gray-500 max-w-[55%]">{{ row.provider_name }}</span>
                  <template v-if="row.scenes.length">
                    <span class="shrink-0 text-gray-300" aria-hidden="true">·</span>
                    <span class="min-w-0 truncate text-gray-400" :title="sceneSummary(row)">{{ sceneSummary(row) }}</span>
                  </template>
                </div>
                <Badge
                  v-if="row.billing !== 'UNKNOWN'"
                  variant="secondary"
                  class="shrink-0 rounded-full border-0 px-2 py-0 text-[11px] leading-5 font-medium"
                  :class="row.billing === 'FREE' ? 'bg-emerald-50/90 text-emerald-700' : 'bg-gray-100 text-gray-700'"
                >{{ t(row.billing === 'FREE' ? 'selfModels.free' : 'selfModels.paid') }}</Badge>
              </div>

              <!-- Layer 2: Readable Model Title + Single-Line Copy Slot + Optional Single-Row Aliases -->
              <div class="mt-2 flex min-w-0 flex-1 flex-col">
                <h3
                  class="min-w-0 truncate text-[15px] leading-6 font-semibold tracking-tight text-gray-900"
                  :title="row.model_name"
                >
                  {{ row.model_name }}
                </h3>

                <Button
                  v-if="primaryCallable(row)"
                  variant="ghost"
                  class="group/copy mt-2 flex h-8 min-h-0 sm:h-8 sm:min-h-0 w-full min-w-0 items-center justify-between gap-2 rounded-lg bg-gray-50/90 px-2.5 py-0 sm:py-0 text-left font-normal transition-colors hover:bg-gray-100/90"
                  :title="primaryCallable(row)!.name"
                  :aria-label="`${t('selfModels.copy')}: ${primaryCallable(row)!.name}`"
                  :data-copy-model-name="primaryCallable(row)!.name"
                  :data-model-name-kind="primaryCallable(row)!.kind"
                  @click="copyName(primaryCallable(row)!.name)"
                >
                  <span
                    class="min-w-0 flex-1 truncate font-mono text-xs"
                    :class="primaryCallable(row)!.kind === 'logical' ? 'text-sky-700' : 'text-gray-700'"
                  >{{ primaryCallable(row)!.name }}</span>
                  <Check
                    v-if="copiedName === primaryCallable(row)!.name"
                    class="size-3.5 shrink-0 text-emerald-600"
                    aria-hidden="true"
                  />
                  <Copy
                    v-else
                    class="size-3.5 shrink-0 text-gray-400 transition-colors group-hover/copy:text-gray-700"
                    aria-hidden="true"
                  />
                </Button>

                <div v-if="extraCallables(row).length" class="mt-1.5 min-w-0">
                  <SelfModelNames
                    variant="compact"
                    :names="extraCallables(row)"
                    :limit="1"
                    @copy="copyName"
                  />
                </div>
              </div>

              <!-- Layer 3: Balanced Action Footer (Price + Connect) -->
              <div class="mt-3.5 flex items-center justify-between gap-2 border-t border-gray-100 pt-2.5">
                <div class="-ml-2 flex items-center">
                  <SelfPricePopover
                    v-if="hasPriceDetails(row)"
                    :key="`${row.model_id}:${catalog.access_state_id}:${priceEpoch}`"
                    :model-id="row.model_id"
                    :access-state-id="catalog.access_state_id"
                    show-label
                    align="start"
                    @stale="load"
                  />
                </div>
                <Button
                  variant="outline"
                  size="sm"
                  class="group/connect ml-auto h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-lg border-gray-200 bg-white px-2.5 py-0 sm:py-0 text-xs font-medium text-gray-800 shadow-none transition-colors hover:border-gray-300 hover:bg-gray-50 hover:text-gray-900"
                  :disabled="!names(row).length"
                  data-open-connection
                  @click="openGuide(row)"
                >
                  <span>{{ t("selfConnection.open") }}</span>
                  <ArrowUpRight class="size-3.5 text-gray-400 transition-transform group-hover/connect:translate-x-0.5 group-hover/connect:-translate-y-0.5 group-hover/connect:text-gray-700" aria-hidden="true" />
                </Button>
              </div>
            </article>
          </div>

          <!-- Table View -->
          <div
            v-else
            class="app-table-region overflow-hidden rounded-lg border border-gray-200 bg-white transition-opacity duration-150"
            :class="loading && 'pointer-events-none opacity-60'"
          >
            <Table scroll>
              <TableHeader>
                <TableRow class="bg-gray-50/80 hover:bg-gray-50/80">
                  <TableHead class="text-xs font-medium text-gray-500">{{ t("selfModels.provider") }}</TableHead>
                  <TableHead class="text-xs font-medium text-gray-500">{{ t("selfModels.model") }}</TableHead>
                  <TableHead class="text-xs font-medium text-gray-500">{{ t("selfModels.billing") }}</TableHead>
                  <TableHead class="w-[38%] text-xs font-medium text-gray-500">{{ t("selfModels.callNames") }}</TableHead>
                  <TableHead class="text-right text-xs font-medium text-gray-500">{{ t("common.actions") }}</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                <TableRow v-for="row in catalog.items" :key="row.model_id" class="transition-colors hover:bg-gray-50/60">
                  <TableCell class="max-w-40 break-words align-top pt-3.5 text-xs font-medium text-gray-600 sm:text-sm">
                    {{ row.provider_name }}
                  </TableCell>
                  <TableCell class="max-w-56 break-words align-top pt-3.5">
                    <div class="font-medium text-gray-900">{{ row.model_name }}</div>
                    <div v-if="row.scenes.length" class="mt-1 text-[11px] text-gray-400">
                      {{ sceneSummary(row) }}
                    </div>
                  </TableCell>
                  <TableCell class="align-top pt-3.5">
                    <Badge
                      v-if="row.billing !== 'UNKNOWN'"
                      variant="secondary"
                      class="rounded-full border-0 px-2 py-0 text-[11px] leading-5 font-medium"
                      :class="row.billing === 'FREE' ? 'bg-emerald-50/90 text-emerald-700' : 'bg-gray-100 text-gray-700'"
                    >{{ t(row.billing === 'FREE' ? 'selfModels.free' : 'selfModels.paid') }}</Badge>
                    <span v-else class="text-gray-400">/</span>
                  </TableCell>
                  <TableCell class="min-w-56 max-w-96 align-top pt-3">
                    <SelfModelNames :names="names(row)" :limit="3" @copy="copyName" />
                  </TableCell>
                  <TableCell class="align-top pt-2.5">
                    <div class="flex items-center justify-end gap-1.5">
                      <SelfPricePopover
                        v-if="hasPriceDetails(row)"
                        :key="`${row.model_id}:${catalog.access_state_id}:${priceEpoch}`"
                        :model-id="row.model_id"
                        :access-state-id="catalog.access_state_id"
                        @stale="load"
                      />
                      <Button
                        variant="outline"
                        size="sm"
                        class="h-7 min-h-0 sm:h-7 sm:min-h-0 gap-1 rounded-lg border-gray-200 bg-white px-2.5 py-0 sm:py-0 text-xs text-gray-700 shadow-none hover:border-gray-300 hover:bg-gray-50 hover:text-gray-900"
                        :disabled="!names(row).length"
                        data-open-connection
                        @click="openGuide(row)"
                      >
                        <span>{{ t("selfConnection.open") }}</span>
                        <ArrowUpRight class="size-3.5 text-gray-400" aria-hidden="true" />
                      </Button>
                    </div>
                  </TableCell>
                </TableRow>
              </TableBody>
            </Table>
          </div>

          <!-- Unified Pagination Bar -->
          <div class="flex min-h-9 flex-wrap items-center justify-between gap-3 border-t border-gray-100 pt-3 text-xs">
            <span class="text-gray-500 tabular-nums">{{ t("selfModels.pageCount", { page, total: catalog.total }) }}</span>
            <Pagination
              v-if="catalog.total > PAGE_SIZE"
              v-slot="{ page: current }"
              class="mx-0 w-auto justify-end"
              :total="catalog.total"
              :items-per-page="PAGE_SIZE"
              :page="page"
              :disabled="loading"
              :sibling-count="1"
              show-edges
              @update:page="changePage"
            >
              <PaginationContent v-slot="{ items }">
                <PaginationFirst />
                <PaginationPrevious />
                <template v-for="(item, index) in items" :key="index">
                  <PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">
                    {{ item.value }}
                  </PaginationItem>
                  <PaginationEllipsis v-else :index="index" />
                </template>
                <PaginationNext />
                <PaginationLast />
              </PaginationContent>
            </Pagination>
          </div>
        </template>
      </template>

      <SelfConnectionGuide ref="connectionGuide" :access-state-id="catalog?.access_state_id ?? null" @stale="load" />
    </div>
  </div>
</template>
