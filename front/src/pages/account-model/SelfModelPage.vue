<script setup lang="ts">
import { createInitialRead } from "@/services/initialRead";
import { Loader2,RefreshCw } from "lucide-vue-next";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useAuthStore } from "@/store/authStore";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { listSelfModels } from "@/services/selfModels";
import type { SelfModelPage, SelfModelRow } from "@/services/types/selfModels";
import { toastController } from "@/services/uiFeedback";
import { copyText } from "@/utils/clipboard";
import { accountViewPreferenceKey, callableNames } from "./modelState";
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
function openGuide(row: SelfModelRow, name: string): void { void connectionGuide.value?.open(names(row), name); }
let controller: AbortController | null = null;
let readSignature = "";

const hasFilters = computed(() => Boolean(search.value || providerIds.value.length || billing.value !== "ALL" || onlyLogical.value));
function viewKey(): string | null { return auth.subject ? accountViewPreferenceKey(auth.subject.user_id) : null; }
function setMode(next: "cards" | "table"): void {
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
function applySearch(): void { search.value = searchDraft.value.trim(); filterChanged(); }
function chooseBilling(value: string): void { billing.value = value as typeof billing.value; filterChanged(); }
function toggleProvider(id: number, checked: boolean): void {
  providerIds.value = checked ? [...providerIds.value, id] : providerIds.value.filter((value) => value !== id);
  filterChanged();
}
function toggleLogical(checked: boolean): void { onlyLogical.value = checked; filterChanged(); }
function reset(): void {
  search.value = ""; searchDraft.value = ""; providerIds.value = []; billing.value = "ALL"; onlyLogical.value = false;
  filterChanged();
}
function changePage(next: number): void { connectionGuide.value?.close(); page.value = next; catalog.value = null; priceEpoch.value += 1; void load(); }
async function copyName(name: string): Promise<void> {
  if (await copyText(name)) toastController.success(t("selfModels.copied"));
  else toastController.error(t("selfModels.copyFailed"));
}
function clearScope(): void {
  failed.value = false; failureReason.value = "UNAVAILABLE";
  connectionGuide.value?.close();
  controller?.abort(); catalog.value = null; providers.value = []; priceEpoch.value += 1;
  search.value = ""; searchDraft.value = ""; providerIds.value = []; billing.value = "ALL"; onlyLogical.value = false; page.value = 1;
}
const stopScope = onAccountScopeChange(clearScope);
const initialRead=createInitialRead(load,()=>accountVerificationState().pending);
const stopVerification = onAccountVerificationChange((state) => { if (state.pending) {controller?.abort();controller=null;loading.value=false;connectionGuide.value?.close();priceEpoch.value++;} else initialRead(); });
onMounted(() => {
  const key = viewKey();
  if (key) try { mode.value = localStorage.getItem(key) === "table" ? "table" : "cards"; } catch { mode.value = "cards"; }
  initialRead();
});
onBeforeUnmount(() => { stopScope(); stopVerification(); clearScope(); });

function names(row: SelfModelRow): ReturnType<typeof callableNames> { return callableNames(row); }
</script>

<template>
  <div class="app-page"><div class="app-page-shell space-y-4" data-self-models>
    <div class="flex flex-wrap items-end gap-3 border-b border-gray-100 pb-4">
      <Button variant="outline" size="sm" :disabled="loading" @click="load"><Loader2 v-if="loading" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button>
      <div class="min-w-44 flex-1 sm:max-w-72"><label for="self-model-search" class="mb-1 block text-xs text-gray-500">{{ t("selfModels.search") }}</label><Input id="self-model-search" v-model="searchDraft" maxlength="100" :placeholder="t('selfModels.searchPlaceholder')" @keydown.enter="applySearch" /></div>
      <Button variant="outline" size="sm" @click="applySearch">{{ t("selfModels.search") }}</Button>
      <Popover><PopoverTrigger as-child><Button variant="outline" size="sm">{{ t("selfModels.providers", { count: providerIds.length }) }}</Button></PopoverTrigger><PopoverContent class="max-h-72 w-64 space-y-2 overflow-y-auto"><label v-for="provider in providers" :key="provider.id" class="flex cursor-pointer items-center gap-2 text-sm"><Checkbox :model-value="providerIds.includes(provider.id)" @update:model-value="toggleProvider(provider.id, Boolean($event))" /><span class="min-w-0 break-words">{{ provider.name }}</span></label><p v-if="!providers.length" class="text-xs text-gray-500">{{ t("selfModels.noProviders") }}</p></PopoverContent></Popover>
      <div class="w-36"><Select :model-value="billing" @update:model-value="chooseBilling(String($event))"><SelectTrigger><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ALL">{{ t("selfModels.allBilling") }}</SelectItem><SelectItem value="FREE">{{ t("selfModels.free") }}</SelectItem><SelectItem value="PAID">{{ t("selfModels.paid") }}</SelectItem></SelectContent></Select></div>
      <label class="flex cursor-pointer items-center gap-2 text-sm"><Checkbox :model-value="onlyLogical" @update:model-value="toggleLogical(Boolean($event))" />{{ t("selfModels.onlyLogical") }}</label>
      <Button variant="ghost" size="sm" :disabled="!hasFilters" @click="reset">{{ t("selfModels.reset") }}</Button>
      <div class="ml-auto flex gap-1"><Button size="sm" :variant="mode === 'cards' ? 'secondary' : 'ghost'" @click="setMode('cards')">{{ t("selfModels.cards") }}</Button><Button size="sm" :variant="mode === 'table' ? 'secondary' : 'ghost'" @click="setMode('table')">{{ t("selfModels.table") }}</Button></div>
    </div>
    <SelfErrorNotice v-if="failed" context="query" :reason="failureReason" :title="t('selfModels.loadFailed')" retry-read @retry="load" />
    <p v-if="loading" role="status" class="py-8 text-center text-sm text-gray-500">{{ t("common.loading") }}</p>
    <template v-else-if="catalog">
      <p v-if="catalog.total === 0" class="py-12 text-center text-sm text-gray-500">{{ t("selfModels.empty") }}</p>
      <template v-else>
        <div v-if="mode === 'cards'" class="grid gap-3 sm:grid-cols-2 xl:grid-cols-3"><article v-for="row in catalog.items" :key="row.model_id" class="min-w-0 rounded-lg border border-gray-200 bg-white p-4"><div class="flex flex-wrap items-start justify-between gap-2"><div class="min-w-0"><p class="text-xs text-gray-500">{{ row.provider_name }}</p><h2 class="mt-1 break-words text-sm font-semibold">{{ row.model_name }}</h2></div><Badge :variant="row.billing === 'PAID' ? 'secondary' : 'outline'">{{ t(row.billing === 'PAID' ? 'selfModels.paid' : row.billing === 'FREE' ? 'selfModels.free' : 'selfModels.unknown') }}</Badge></div><div class="mt-3 flex flex-wrap gap-1"><Badge v-for="scene in row.scenes" :key="scene.scene" variant="outline">{{ t(`modelCapabilities.items.${scene.scene}.label`) }} · {{ t(`selfModels.priceStatus.${scene.status}`) }}</Badge></div><div class="mt-3 space-y-2"><div v-for="entry in names(row).slice(0, 3)" :key="`${entry.kind}:${entry.name}`" class="flex min-w-0 items-center justify-between gap-2 text-xs"><span class="min-w-0 break-all font-mono">{{ entry.name }}</span><Button variant="ghost" size="sm" class="shrink-0" @click="copyName(entry.name)">{{ t("selfModels.copy") }}</Button><Button variant="outline" size="sm" class="shrink-0" @click="openGuide(row, entry.name)" data-open-connection>{{ t("selfConnection.open") }}</Button></div><Popover v-if="names(row).length > 3"><PopoverTrigger as-child><Button variant="ghost" size="sm">{{ t("selfModels.moreNames", { count: names(row).length - 3 }) }}</Button></PopoverTrigger><PopoverContent class="max-h-64 w-[min(20rem,calc(100vw-2rem))] space-y-2 overflow-y-auto"><div v-for="entry in names(row).slice(3)" :key="`${entry.kind}:${entry.name}`" class="flex items-center justify-between gap-2 text-xs"><span class="min-w-0 break-all font-mono">{{ entry.name }}</span><Button variant="ghost" size="sm" class="shrink-0" @click="copyName(entry.name)">{{ t("selfModels.copy") }}</Button><Button variant="outline" size="sm" class="shrink-0" @click="openGuide(row, entry.name)" data-open-connection>{{ t("selfConnection.open") }}</Button></div></PopoverContent></Popover><p v-if="!names(row).length" class="text-xs text-gray-500">{{ t("selfModels.noCallableNames") }}</p></div><div class="mt-4 border-t border-gray-100 pt-3"><SelfPricePopover :key="`${row.model_id}:${catalog.access_state_id}:${priceEpoch}`" :model-id="row.model_id" :access-state-id="catalog.access_state_id" @stale="load" /></div></article></div>
        <div v-else class="app-table-region"><Table scroll><TableHeader><TableRow><TableHead>{{ t("selfModels.provider") }}</TableHead><TableHead>{{ t("selfModels.model") }}</TableHead><TableHead>{{ t("selfModels.billing") }}</TableHead><TableHead>{{ t("selfModels.callNames") }}</TableHead><TableHead>{{ t("selfModels.price") }}</TableHead></TableRow></TableHeader><TableBody><TableRow v-for="row in catalog.items" :key="row.model_id"><TableCell class="max-w-40 break-words">{{ row.provider_name }}</TableCell><TableCell class="max-w-48 break-words font-medium">{{ row.model_name }}</TableCell><TableCell><Badge :variant="row.billing === 'PAID' ? 'secondary' : 'outline'">{{ t(row.billing === 'PAID' ? 'selfModels.paid' : row.billing === 'FREE' ? 'selfModels.free' : 'selfModels.unknown') }}</Badge></TableCell><TableCell class="min-w-48 max-w-80"><div class="space-y-1"><div v-for="entry in names(row).slice(0, 2)" :key="`${entry.kind}:${entry.name}`" class="flex items-center justify-between gap-2"><span class="min-w-0 break-all font-mono text-xs">{{ entry.name }}</span><Button variant="ghost" size="sm" @click="copyName(entry.name)">{{ t("selfModels.copy") }}</Button><Button variant="outline" size="sm" class="shrink-0" @click="openGuide(row, entry.name)" data-open-connection>{{ t("selfConnection.open") }}</Button></div><Popover v-if="names(row).length > 2"><PopoverTrigger as-child><Button variant="ghost" size="sm">{{ t("selfModels.moreNames", { count: names(row).length - 2 }) }}</Button></PopoverTrigger><PopoverContent class="max-h-64 w-72 space-y-2 overflow-y-auto"><div v-for="entry in names(row).slice(2)" :key="`${entry.kind}:${entry.name}`" class="flex items-center justify-between gap-2"><span class="min-w-0 break-all font-mono text-xs">{{ entry.name }}</span><Button variant="ghost" size="sm" @click="copyName(entry.name)">{{ t("selfModels.copy") }}</Button><Button variant="outline" size="sm" class="shrink-0" @click="openGuide(row, entry.name)" data-open-connection>{{ t("selfConnection.open") }}</Button></div></PopoverContent></Popover></div></TableCell><TableCell><SelfPricePopover :key="`${row.model_id}:${catalog.access_state_id}:${priceEpoch}`" :model-id="row.model_id" :access-state-id="catalog.access_state_id" @stale="load" /></TableCell></TableRow></TableBody></Table></div>
        <div class="flex items-center justify-between gap-3 border-t border-gray-100 pt-3 text-sm"><span class="text-gray-500">{{ t("selfModels.pageCount", { page, total: catalog.total }) }}</span><div class="flex gap-2"><Button variant="outline" size="sm" :disabled="page <= 1" @click="changePage(page - 1)">{{ t("selfModels.previous") }}</Button><Button variant="outline" size="sm" :disabled="page * PAGE_SIZE >= catalog.total" @click="changePage(page + 1)">{{ t("selfModels.next") }}</Button></div></div>
      </template>
    </template>
    <SelfConnectionGuide ref="connectionGuide" :access-state-id="catalog?.access_state_id ?? null" @stale="load" />
  </div></div>
</template>
