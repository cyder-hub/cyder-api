<script setup lang="ts">
import { createInitialRead } from "@/services/initialRead";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { Grid2X2, List, X } from "lucide-vue-next";
import { useAuthStore } from "@/store/authStore";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { ToggleGroup, ToggleGroupItem } from "@/components/ui/toggle-group";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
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
const billing = ref<"ALL" | "FREE" | "PAID">("ALL");
const onlyLogical = ref(false);
const page = ref(1);
const catalog = ref<SelfModelPage | null>(null);
const providers = ref<SelfModelPage["providers"]>([]);
const loading = ref(true);
const failureReason = ref<SelfQueryReason>("UNAVAILABLE");
const failed = ref(false);
const priceEpoch = ref(0);
const connectionGuide = ref<InstanceType<typeof SelfConnectionGuide> | null>(null);
function openGuide(row: SelfModelRow): void {
  const entries = names(row);
  if (entries[0]) void connectionGuide.value?.open(entries, entries[0].name);
}
let controller: AbortController | null = null;
let readSignature = "";
let searchTimer: ReturnType<typeof setTimeout> | null = null;

const hasFilters = computed(() => Boolean(search.value || providerIds.value.length || billing.value !== "ALL" || onlyLogical.value));
function viewKey(): string | null { return auth.subject ? accountViewPreferenceKey(auth.subject.user_id) : null; }
function setMode(next: unknown): void {
  if (next !== "cards" && next !== "table") return;
  mode.value = next;
  const key = viewKey();
  if (key) try { localStorage.setItem(key, next); } catch { /* Browser storage may be unavailable. */ }
}

async function load(): Promise<void> {
  if (accountVerificationState().pending) return;
  const signature=JSON.stringify([search.value,providerIds.value,billing.value,onlyLogical.value,page.value]);
  if(controller && readSignature===signature)return;
  controller?.abort();
  const current = new AbortController();
  controller = current;
  readSignature=signature;
  loading.value = true;
  failed.value = false; failureReason.value = "UNAVAILABLE";
  try {
    const result = await listSelfModels({
      search: search.value || undefined,
      provider_ids: providerIds.value.length ? providerIds.value.join(",") : undefined,
      billing: billing.value === "ALL" ? undefined : billing.value,
      only_logical: onlyLogical.value,
      limit: PAGE_SIZE,
      offset: (page.value - 1) * PAGE_SIZE,
    }, current.signal);
    if (current.signal.aborted || controller !== current) return;
    if (result.total > 0 && !result.items.length && page.value > 1) { page.value -= 1; void load(); return; }
    if (catalog.value?.access_state_id !== result.access_state_id) {
      priceEpoch.value += 1;
      if (connectionGuide.value?.isOpen()) { connectionGuide.value.close(); toastController.info(t("selfConnection.errors.changed")); }
    }
    catalog.value = result;
    providers.value = result.providers;
  } catch (failure) {
    if (!current.signal.aborted && controller === current) { failed.value = true; failureReason.value = selfQueryReason(failure); }
  } finally {
    if (controller === current) { controller = null; loading.value = false; }
  }
}
function filterChanged(): void { connectionGuide.value?.close(); page.value = 1; catalog.value = null; priceEpoch.value += 1; void load(); }
function cancelSearch(): void { if (searchTimer !== null) { clearTimeout(searchTimer); searchTimer = null; } }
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
function clearSearch(): void { searchDraft.value = ""; applySearch(); }
function chooseBilling(value: string): void { billing.value = value as typeof billing.value; filterChanged(); }
function toggleProvider(id: number, checked: boolean): void {
  providerIds.value = checked ? [...providerIds.value, id] : providerIds.value.filter((value) => value !== id);
  filterChanged();
}
function toggleLogical(checked: boolean): void { onlyLogical.value = checked; filterChanged(); }
function reset(): void {
  cancelSearch();
  search.value = ""; searchDraft.value = ""; providerIds.value = []; billing.value = "ALL"; onlyLogical.value = false;
  filterChanged();
}
function changePage(next: number): void { connectionGuide.value?.close(); page.value = next; catalog.value = null; priceEpoch.value += 1; void load(); }
async function copyName(name: string): Promise<void> {
  if (await copyText(name)) toastController.success(t("selfModels.copied"));
  else toastController.error(t("selfModels.copyFailed"));
}
function clearScope(): void {
  cancelSearch();
  failed.value = false; failureReason.value = "UNAVAILABLE";
  connectionGuide.value?.close();
  controller?.abort(); catalog.value = null; providers.value = []; priceEpoch.value += 1;
  search.value = ""; searchDraft.value = ""; providerIds.value = []; billing.value = "ALL"; onlyLogical.value = false; page.value = 1;
}
const stopScope = onAccountScopeChange(clearScope);
const initialRead=createInitialRead(load,()=>accountVerificationState().pending);
const stopVerification = onAccountVerificationChange((state) => { if (state.pending) {cancelSearch();controller?.abort();controller=null;loading.value=false;connectionGuide.value?.close();priceEpoch.value++;} else initialRead(); });
onMounted(() => {
  const key = viewKey();
  if (key) try { mode.value = localStorage.getItem(key) === "table" ? "table" : "cards"; } catch { mode.value = "cards"; }
  initialRead();
});
onBeforeUnmount(() => { stopScope(); stopVerification(); clearScope(); });

function names(row: SelfModelRow): ReturnType<typeof callableNames> { return callableNames(row); }
</script>

<template>
  <div class="app-page"><div class="app-page-shell" data-self-models>
    <div class="flex flex-wrap items-center gap-3 border-b pb-4" data-model-filters>
      <Popover>
        <PopoverTrigger as-child><Button variant="outline" class="h-9">{{ t("selfModels.providers", { count: providerIds.length }) }}</Button></PopoverTrigger>
        <PopoverContent class="flex max-h-72 w-64 flex-col gap-2 overflow-y-auto" align="start">
          <label v-for="provider in providers" :key="provider.id" class="flex cursor-pointer items-center gap-2 text-sm"><Checkbox :model-value="providerIds.includes(provider.id)" @update:model-value="toggleProvider(provider.id, Boolean($event))" /><span class="min-w-0 break-words">{{ provider.name }}</span></label>
          <p v-if="!providers.length" class="text-xs text-muted-foreground">{{ t("selfModels.noProviders") }}</p>
        </PopoverContent>
      </Popover>
      <Select :model-value="billing" @update:model-value="chooseBilling(String($event))">
        <SelectTrigger class="h-9 w-36" :aria-label="t('selfModels.billing')"><SelectValue /></SelectTrigger>
        <SelectContent><SelectGroup><SelectItem value="ALL">{{ t("selfModels.allBilling") }}</SelectItem><SelectItem value="FREE">{{ t("selfModels.free") }}</SelectItem><SelectItem value="PAID">{{ t("selfModels.paid") }}</SelectItem></SelectGroup></SelectContent>
      </Select>
      <label class="flex cursor-pointer items-center gap-2 text-sm"><Checkbox :model-value="onlyLogical" @update:model-value="toggleLogical(Boolean($event))" />{{ t("selfModels.onlyLogical") }}</label>
      <div class="relative min-w-48 flex-1 sm:ml-auto sm:max-w-80">
        <Input id="self-model-search" :model-value="searchDraft" maxlength="100" class="h-9 pr-9" :aria-label="t('selfModels.search')" :placeholder="t('selfModels.searchPlaceholder')" @update:model-value="scheduleSearch" @keydown.enter="applySearch" />
        <Button v-if="searchDraft" variant="ghost" size="icon" class="absolute right-0.5 top-0.5 size-8 text-muted-foreground" :aria-label="t('common.clear')" @click="clearSearch"><X class="size-3.5" /></Button>
      </div>
      <Button variant="ghost" size="sm" :disabled="!hasFilters && !searchDraft" @click="reset">{{ t("selfModels.reset") }}</Button>
      <ToggleGroup type="single" :model-value="mode" variant="outline" size="sm" @update:model-value="setMode">
        <ToggleGroupItem value="cards" :aria-label="t('selfModels.cards')" class="size-9 px-0"><Grid2X2 class="size-4" /></ToggleGroupItem>
        <ToggleGroupItem value="table" :aria-label="t('selfModels.table')" class="size-9 px-0"><List class="size-4" /></ToggleGroupItem>
      </ToggleGroup>
    </div>
    <SelfErrorNotice v-if="failed" context="query" :reason="failureReason" :title="t('selfModels.loadFailed')" retry-read @retry="load" />
    <p v-if="loading" role="status" class="py-8 text-center text-sm text-muted-foreground">{{ t("common.loading") }}</p>
    <template v-else-if="catalog">
      <p v-if="catalog.total === 0" class="py-12 text-center text-sm text-muted-foreground">{{ t("selfModels.empty") }}</p>
      <template v-else>
        <div v-if="mode === 'cards'" class="grid auto-rows-fr grid-cols-[repeat(auto-fill,minmax(min(100%,17rem),1fr))] items-stretch gap-3">
          <Card v-for="row in catalog.items" :key="row.model_id" class="h-full min-w-0 gap-2 rounded-lg py-3 shadow-none" data-model-card>
            <CardHeader class="gap-2 px-3">
              <div class="flex items-center justify-between gap-2">
                <p class="min-w-0 truncate text-xs text-muted-foreground">{{ row.provider_name }}</p>
                <Badge v-if="row.billing !== 'UNKNOWN'" variant="secondary" class="shrink-0 rounded-sm px-1.5 text-[11px] font-normal">{{ t(row.billing === 'FREE' ? 'selfModels.free' : 'selfModels.paid') }}</Badge>
              </div>
              <CardTitle class="min-w-0 text-sm leading-5">
                <button v-if="row.direct_name && row.direct_names.includes(row.direct_name)" type="button" class="max-w-full cursor-pointer break-all text-left font-mono font-semibold decoration-foreground/40 underline-offset-4 transition-colors hover:text-foreground/70 hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring" :aria-label="`${t('selfModels.copy')}: ${row.direct_name}`" :data-copy-model-name="row.direct_name" data-model-name-kind="direct" @click="copyName(row.direct_name)">{{ row.direct_name }}</button>
                <span v-else class="break-all font-mono">{{ row.model_name }}</span>
              </CardTitle>
            </CardHeader>
            <CardContent v-if="names(row).some(entry => entry.name !== row.direct_name)" class="px-3">
              <SelfModelNames :names="names(row).filter(entry => entry.name !== row.direct_name)" :limit="4" @copy="copyName" />
            </CardContent>
            <CardFooter class="mt-auto justify-between gap-2 px-3 pt-1">
              <div class="flex min-w-0 flex-wrap gap-1"><Badge v-for="scene in row.scenes" :key="scene.scene" variant="outline" class="rounded-sm px-1.5 text-[10px] font-normal text-muted-foreground">{{ t(`modelCapabilities.items.${scene.scene}.label`) }}</Badge></div>
              <div class="flex shrink-0 items-center gap-1">
                <SelfPricePopover v-if="hasPriceDetails(row)" :key="`${row.model_id}:${catalog.access_state_id}:${priceEpoch}`" :model-id="row.model_id" :access-state-id="catalog.access_state_id" @stale="load" />
                <Button variant="outline" size="sm" class="h-7 px-2 text-xs" :disabled="!names(row).length" @click="openGuide(row)" data-open-connection>{{ t("selfConnection.open") }}</Button>
              </div>
            </CardFooter>
          </Card>
        </div>
        <div v-else class="app-table-region">
          <Table scroll>
            <TableHeader><TableRow><TableHead>{{ t("selfModels.provider") }}</TableHead><TableHead>{{ t("selfModels.model") }}</TableHead><TableHead>{{ t("selfModels.billing") }}</TableHead><TableHead class="w-[40%]">{{ t("selfModels.callNames") }}</TableHead><TableHead class="text-right">{{ t("common.actions") }}</TableHead></TableRow></TableHeader>
            <TableBody>
              <TableRow v-for="row in catalog.items" :key="row.model_id">
                <TableCell class="max-w-40 break-words align-top pt-4">{{ row.provider_name }}</TableCell>
                <TableCell class="max-w-48 break-words align-top pt-4 font-medium">{{ row.model_name }}</TableCell>
                <TableCell class="align-top pt-4"><Badge v-if="row.billing !== 'UNKNOWN'" variant="secondary">{{ t(row.billing === 'FREE' ? 'selfModels.free' : 'selfModels.paid') }}</Badge><span v-else class="text-muted-foreground">/</span></TableCell>
                <TableCell class="min-w-56 max-w-96 align-top"><SelfModelNames :names="names(row)" :limit="2" @copy="copyName" /></TableCell>
                <TableCell class="align-top pt-3"><div class="flex justify-end gap-2">
                  <SelfPricePopover v-if="hasPriceDetails(row)" :key="`${row.model_id}:${catalog.access_state_id}:${priceEpoch}`" :model-id="row.model_id" :access-state-id="catalog.access_state_id" @stale="load" />
                  <Button variant="outline" size="sm" :disabled="!names(row).length" @click="openGuide(row)" data-open-connection>{{ t("selfConnection.open") }}</Button>
                </div></TableCell>
              </TableRow>
            </TableBody>
          </Table>
        </div>
        <div class="flex items-center justify-between gap-3 border-t pt-3 text-sm"><span class="text-muted-foreground">{{ t("selfModels.pageCount", { page, total: catalog.total }) }}</span><div v-if="catalog.total > PAGE_SIZE" class="flex gap-2"><Button variant="outline" size="sm" :disabled="page <= 1" @click="changePage(page - 1)">{{ t("selfModels.previous") }}</Button><Button variant="outline" size="sm" :disabled="page * PAGE_SIZE >= catalog.total" @click="changePage(page + 1)">{{ t("selfModels.next") }}</Button></div></div>
      </template>
    </template>
    <SelfConnectionGuide ref="connectionGuide" :access-state-id="catalog?.access_state_id ?? null" @stale="load" />
  </div></div>
</template>
