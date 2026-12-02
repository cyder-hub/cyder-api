<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Download, Loader2, Plus, RefreshCw } from "lucide-vue-next";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Checkbox } from "@/components/ui/checkbox";
import { Badge } from "@/components/ui/badge";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import * as providerService from "@/services/providers";
import type { ModelDiscoveryEntry, ModelDiscoveryResponse, ProviderListItem, ImportModelResult } from "@/services/types";
import { normalizeError } from "@/utils/error";
import { useChannelDefinitionStore } from "@/store/channelDefinitionStore";
import { useCatalogStoreRefresh } from "@/composables/useCatalogStoreRefresh";
import { canReadModelDirectory, canAcceptDiscovery, discoveryCredentialOptions, discoveryRows, failedImportSelection, MAX_DISCOVERY_SELECTION, mergeImportResults, reconcileDiscoveryModels, selectDiscoveryPage, selectableDiscoveryEntry, settledImportIds, toggleDiscoverySelection } from "../composables/modelDiscoveryState";

const props = defineProps<{ providerId: number | null }>();
const open = defineModel<boolean>("open", { required: true });
const emit = defineEmits<{ refreshed: [detail: ProviderListItem] }>();
const { t } = useI18n();
const definitions = useChannelDefinitionStore();
const { refreshCatalogStores } = useCatalogStoreRefresh();
const saved = ref<ProviderListItem | null>(null);
const credential = ref<string | null>(null);
const result = ref<ModelDiscoveryResponse | null>(null);
const outcomes = ref<ImportModelResult[]>([]);
const selected = ref(new Set<string>());
const search = ref("");
const unmatchedOnly = ref(true);
const page = ref(1);
const pageSize = ref(20);
const busy = ref<"load" | "read" | "import" | null>(null);
const error = ref<string | null>(null);
const limit = ref(false);
const needsReload = ref(false);
let serial = 0;
let controller: AbortController | null = null;
const definition = computed(() => saved.value ? definitions.byType.get(saved.value.provider.channel_type) : null);
const options = computed(() => definition.value && saved.value ? discoveryCredentialOptions(saved.value.provider_credentials, definition.value.credential_form) : []);
const settled = computed(() => settledImportIds(outcomes.value));
const rows = computed(() => discoveryRows(result.value, search.value, unmatchedOnly.value));
const pages = computed(() => Math.max(1, Math.ceil(rows.value.length / pageSize.value)));
const shown = computed(() => rows.value.slice((page.value - 1) * pageSize.value, page.value * pageSize.value));
const canRead = computed(() => !!saved.value && canReadModelDirectory(definition.value, options.value, credential.value));
const canAdd = computed(() => !!result.value && result.value.completeness === "COMPLETE" && !needsReload.value && saved.value?.provider.revision === result.value.provider_revision && selected.value.size > 0 && selected.value.size <= MAX_DISCOVERY_SELECTION && [...selected.value].every(id => result.value!.models.some(entry => entry.id === id && selectableDiscoveryEntry(result.value, entry, settled.value))));

function invalidate(): void {
  serial += 1; controller?.abort(); controller = null; busy.value = null; error.value = null;
}
function clearDirectory(): void { result.value = null; selected.value = new Set(); limit.value = false; needsReload.value = false; page.value = 1; }
function accepted(ticket: { serial: number; providerId: number; credential: string | null }): boolean {
  return canAcceptDiscovery(serial, open.value, props.providerId, credential.value, ticket);
}
async function load(): Promise<void> {
  invalidate(); clearDirectory(); saved.value = null; outcomes.value = []; credential.value = null;
  search.value = ""; unmatchedOnly.value = true;
  if (!open.value || !props.providerId) return;
  const ticket = { serial, providerId: props.providerId, credential: null };
  const abort = new AbortController(); controller = abort; busy.value = "load";
  try {
    const [detail] = await Promise.all([providerService.getProviderDetail(ticket.providerId, abort.signal), definitions.fetchDefinitions()]);
    if (!accepted(ticket)) return;
    saved.value = detail; busy.value = null; controller = null;
    if (!definition.value?.model_discovery.public_catalog && options.value.length === 1) credential.value = options.value[0]!.value;
  } catch (cause) { if (accepted(ticket)) error.value = normalizeError(cause, t("modelDiscovery.loadFailed")).message; }
  finally { if (accepted(ticket)) { busy.value = null; controller = null; } }
}
function selectable(entry: ModelDiscoveryEntry): boolean { return !needsReload.value && selectableDiscoveryEntry(result.value, entry, settled.value); }
function toggle(entry: ModelDiscoveryEntry, checked: boolean): void {
  if (busy.value || needsReload.value) return;
  const next = toggleDiscoverySelection(selected.value, result.value, entry, checked, settled.value);
  selected.value = next.selection; limit.value = next.limit;
}
function selectPage(): void {
  if (busy.value || needsReload.value) return;
  const next = selectDiscoveryPage(selected.value, result.value, shown.value, settled.value);
  selected.value = next.selection; limit.value = next.limit;
}
function rowReason(entry: ModelDiscoveryEntry): string {
  if (entry.issue) return t(`modelDiscovery.entryIssues.${entry.issue}`);
  if (entry.existing_model_id !== null || settled.value.has(entry.id)) return t("modelDiscovery.existing");
  if (entry.public_name_conflict) return t("modelDiscovery.publicConflict");
  return t("modelDiscovery.available");
}
async function read(): Promise<void> {
  if (!canRead.value || !props.providerId || busy.value) return;
  invalidate(); clearDirectory();
  const ticket = { serial, providerId: props.providerId, credential: credential.value };
  const abort = new AbortController(); controller = abort; busy.value = "read";
  try {
    const detail = await providerService.getProviderDetail(ticket.providerId, abort.signal);
    if (!accepted(ticket)) return;
    saved.value = detail;
    if (!canRead.value) { error.value = t("modelDiscovery.savedContextChanged"); return; }
    const response = await providerService.readProviderModelDirectory(ticket.providerId, ticket.credential === null ? null : Number(ticket.credential), abort.signal);
    if (!accepted(ticket)) return;
    result.value = response;
    if (response.provider_revision !== detail.provider.revision) {
      const current = await providerService.getProviderDetail(ticket.providerId, abort.signal);
      if (!accepted(ticket)) return;
      saved.value = current;
      needsReload.value = response.provider_revision !== current.provider.revision;
    }
  } catch (cause) { if (accepted(ticket)) error.value = normalizeError(cause, t("modelDiscovery.readFailed")).message; }
  finally { if (accepted(ticket)) { busy.value = null; controller = null; } }
}
async function refreshSaved(ticket: { serial: number; providerId: number; credential: string | null }, signal: AbortSignal): Promise<void> {
  const detail = await providerService.getProviderDetail(ticket.providerId, signal);
  if (!accepted(ticket)) return;
  saved.value = detail;
  if (result.value) {
    if (detail.provider.revision !== result.value.provider_revision) { needsReload.value = true; selected.value = new Set(); }
    result.value = reconcileDiscoveryModels(result.value, detail.models);
  }
  emit("refreshed", detail);
  await refreshCatalogStores();
}
async function add(): Promise<void> {
  if (!canAdd.value || !result.value || !props.providerId || busy.value) return;
  const ids = [...selected.value]; const revision = result.value.provider_revision;
  invalidate();
  const ticket = { serial, providerId: props.providerId, credential: credential.value };
  const abort = new AbortController(); controller = abort; busy.value = "import";
  try {
    const response = await providerService.importProviderModels(ticket.providerId, revision, ids, abort.signal);
    if (!accepted(ticket)) return;
    outcomes.value = mergeImportResults(outcomes.value, response.results);
    // Preserve committed identity even if the subsequent refresh fails.
    result.value = { ...result.value!, models: result.value!.models.map(entry => {
      const outcome = response.results.find(item => item.upstream_id === entry.id && item.status !== "FAILED");
      return outcome ? { ...entry, existing_model_id: outcome.model_id, existing_model_revision: outcome.model_revision, public_name_conflict: false } : entry;
    }) };
    selected.value = failedImportSelection(response.results, result.value, settled.value);
    try { await refreshSaved(ticket, abort.signal); }
    catch { if (accepted(ticket)) { needsReload.value = true; selected.value = new Set(); error.value = t("modelDiscovery.refreshFailed"); } }
    if (accepted(ticket) && !needsReload.value) selected.value = failedImportSelection(response.results, result.value, settled.value);
  } catch (cause) {
    if (!accepted(ticket)) return;
    needsReload.value = true; selected.value = new Set();
    error.value = `${t("modelDiscovery.resultUnknown")} ${normalizeError(cause).message}`;
    try { await refreshSaved(ticket, abort.signal); } catch { /* Keep the explicit reload requirement. */ }
  } finally { if (accepted(ticket)) { busy.value = null; controller = null; } }
}
watch(credential, () => { invalidate(); clearDirectory(); }, { flush: "sync" });
watch([search, unmatchedOnly, pageSize], () => { page.value = 1; });
watch(pages, value => { page.value = Math.min(page.value, value); });
watch([open, () => props.providerId], () => { if (open.value) void load(); else { invalidate(); clearDirectory(); saved.value = null; outcomes.value = []; credential.value = null; } }, { immediate: true });
onBeforeUnmount(invalidate);
</script>

<template>
  <Dialog v-model:open="open">
    <DialogContent class="sm:max-w-4xl" data-model-discovery>
      <DialogHeader>
        <div class="flex items-center justify-center gap-1.5 sm:justify-start"><DialogTitle>{{ $t("modelDiscovery.title") }}</DialogTitle><HelpHint :label="$t('common.details')" :content="$t('modelDiscovery.savedOnly')" /></div>
        <DialogDescription class="sr-only">{{ $t("modelDiscovery.savedOnly") }}</DialogDescription>
      </DialogHeader>
      <p v-if="busy === 'load'" class="flex items-center gap-2 text-sm text-gray-600"><Loader2 class="size-4 animate-spin" />{{ $t("common.loading") }}</p>
      <div v-if="saved" class="space-y-4">
        <p class="text-sm font-medium">{{ saved.provider.name }} <span class="font-normal text-gray-500">· {{ $t(`providerEditPage.channel.types.${saved.provider.channel_type}`) }}</span></p>
        <p v-if="definition && !definition.model_discovery.supported" class="text-sm text-gray-600">{{ $t("modelDiscovery.unsupported") }}</p>
        <div v-if="definition?.model_discovery.public_catalog" class="flex items-center gap-1.5 text-sm"><span>{{ $t("modelDiscovery.publicCatalogLabel") }}</span><HelpHint :label="$t('common.details')" :content="$t('modelDiscovery.publicCatalog')" /></div>
        <div v-if="definition?.model_discovery.supported" class="flex flex-col gap-3 sm:flex-row sm:items-end">
          <div v-if="!definition.model_discovery.public_catalog" class="min-w-0 flex-1 space-y-1.5"><Label for="discovery-credential">{{ $t("modelDiscovery.credential") }}</Label><Select :model-value="credential ?? undefined" :disabled="!!busy || options.length === 0" @update:model-value="credential = String($event)"><SelectTrigger id="discovery-credential" class="w-full"><SelectValue :placeholder="$t('modelDiscovery.chooseCredential')" /></SelectTrigger><SelectContent><SelectGroup><SelectItem v-for="option in options" :key="option.value" :value="option.value">{{ option.label }}</SelectItem></SelectGroup></SelectContent></Select></div>
          <Button :disabled="!canRead || !!busy" @click="read"><Loader2 v-if="busy === 'read'" class="animate-spin" /><Download v-else />{{ $t("modelDiscovery.read") }}</Button>
        </div>
        <p v-if="definition?.model_discovery.supported && !definition.model_discovery.public_catalog && options.length === 0" class="text-sm text-gray-600">{{ $t("modelDiscovery.noCredential") }}</p>
        <section v-if="result" class="space-y-3" aria-live="polite">
          <div class="flex flex-wrap items-center gap-2"><Badge variant="outline">{{ $t(`modelDiscovery.completeness.${result.completeness}`) }}</Badge><span class="text-xs text-gray-500">{{ $t("modelDiscovery.readSummary", { count: result.models.length, pages: result.pages_read, duplicates: result.duplicates }) }}</span></div>
          <HelpHint :label="$t('common.details')" :content="$t('modelDiscovery.directoryHint')" />
          <p v-if="result.reason" role="alert" class="text-sm text-red-700">{{ $t(`modelDiscovery.reasons.${result.reason}`) }}</p>
          <p v-if="result.upstream_status !== null" class="text-xs text-gray-600">{{ $t("modelDiscovery.upstreamStatus", { status: result.upstream_status }) }}</p>
          <HelpHint v-if="result.completeness === 'INCOMPLETE'" :label="$t('common.details')" :content="$t('modelDiscovery.incompleteHint')" />
          <p v-if="result.missing_ids" class="text-sm text-gray-600">{{ $t("modelDiscovery.missingIds", { count: result.missing_ids }) }}</p>
          <div class="flex flex-col gap-3 sm:flex-row sm:items-end">
            <div class="flex-1 space-y-1.5"><Label for="discovery-search">{{ $t("modelDiscovery.search") }}</Label><Input id="discovery-search" v-model="search" :placeholder="$t('modelDiscovery.searchPlaceholder')" /></div>
            <div class="flex items-center gap-2 pb-2"><Checkbox id="discovery-unmatched" :model-value="unmatchedOnly" @update:model-value="unmatchedOnly = $event === true" /><Label for="discovery-unmatched">{{ $t("modelDiscovery.unmatchedOnly") }}</Label></div>
          </div>
          <div class="flex flex-wrap items-center justify-between gap-2 text-xs text-gray-600"><span>{{ $t("modelDiscovery.selectionSummary", { selected: selected.size, max: MAX_DISCOVERY_SELECTION }) }}</span><div class="flex max-w-full flex-wrap gap-2"><Button variant="outline" size="sm" class="h-auto min-h-10 max-w-full whitespace-normal" :disabled="!!busy || needsReload || !shown.some(selectable)" @click="selectPage">{{ $t("modelDiscovery.selectPage") }}</Button><Button variant="ghost" size="sm" :disabled="selected.size === 0 || !!busy" @click="selected = new Set(); limit = false">{{ $t("modelDiscovery.clearSelection") }}</Button></div></div>
          <p v-if="limit" role="alert" class="text-sm text-red-700">{{ $t("modelDiscovery.selectionLimit") }}</p>
          <p v-if="result.models.length === 0" class="py-6 text-center text-sm text-gray-500">{{ $t(result.completeness === 'COMPLETE' ? 'modelDiscovery.empty' : 'modelDiscovery.noResults') }}</p>
          <p v-else-if="rows.length === 0" class="py-6 text-center text-sm text-gray-500">{{ $t(search ? 'modelDiscovery.noMatches' : 'modelDiscovery.allExisting') }}</p>
          <div v-if="shown.length" class="space-y-2 md:hidden"><div v-for="(entry, index) in shown" :key="entry.id" class="flex items-start gap-3 rounded-lg border border-gray-200 p-3"><Checkbox :id="`discovery-mobile-${index}`" :model-value="selected.has(entry.id)" :disabled="!selectable(entry) || !!busy" :aria-label="$t('modelDiscovery.selectModel', { name: entry.id })" @update:model-value="toggle(entry, $event === true)" /><div class="min-w-0 flex-1"><Label :for="`discovery-mobile-${index}`" class="break-all font-mono text-xs leading-5">{{ entry.id }}</Label><p class="mt-1 text-xs text-gray-500">{{ rowReason(entry) }}</p></div></div></div>
          <div v-if="shown.length" class="hidden overflow-hidden rounded-lg border border-gray-200 md:block"><Table><TableHeader><TableRow><TableHead class="w-12">{{ $t("modelDiscovery.select") }}</TableHead><TableHead>{{ $t("modelDiscovery.modelId") }}</TableHead><TableHead>{{ $t("modelDiscovery.statusColumn") }}</TableHead></TableRow></TableHeader><TableBody><TableRow v-for="(entry, index) in shown" :key="entry.id"><TableCell><Checkbox :id="`discovery-desktop-${index}`" :model-value="selected.has(entry.id)" :disabled="!selectable(entry) || !!busy" :aria-label="$t('modelDiscovery.selectModel', { name: entry.id })" @update:model-value="toggle(entry, $event === true)" /></TableCell><TableCell><Label :for="`discovery-desktop-${index}`" class="break-all font-mono text-xs">{{ entry.id }}</Label></TableCell><TableCell class="text-xs text-gray-500">{{ rowReason(entry) }}</TableCell></TableRow></TableBody></Table></div>
          <div v-if="rows.length" class="flex flex-wrap items-center justify-between gap-2 text-xs text-gray-600"><span>{{ $t("modelDiscovery.pagination", { page, pages, count: rows.length }) }}</span><div class="flex items-center gap-2"><Label for="discovery-page-size" class="sr-only">{{ $t("modelDiscovery.pageSize") }}</Label><Select :model-value="String(pageSize)" @update:model-value="pageSize = Number($event)"><SelectTrigger id="discovery-page-size" class="w-20"><SelectValue /></SelectTrigger><SelectContent><SelectGroup><SelectItem v-for="size in [20, 50, 100]" :key="size" :value="String(size)">{{ size }}</SelectItem></SelectGroup></SelectContent></Select><Button variant="outline" size="sm" :disabled="page <= 1" @click="page -= 1">{{ $t("modelDiscovery.previous") }}</Button><Button variant="outline" size="sm" :disabled="page >= pages" @click="page += 1">{{ $t("modelDiscovery.next") }}</Button></div></div>
        </section>
        <section v-if="outcomes.length" class="space-y-2 border-t border-gray-200 pt-3" aria-live="polite" data-model-import-results><h3 class="text-sm font-semibold">{{ $t("modelDiscovery.importResults") }}</h3><div v-for="outcome in outcomes" :key="outcome.upstream_id" class="space-y-1 border-b border-gray-100 pb-2 text-xs"><div class="flex flex-wrap items-center justify-between gap-2"><span class="break-all font-mono">{{ outcome.upstream_id }}</span><Badge variant="outline">{{ $t(`modelDiscovery.statuses.${outcome.status}`) }}</Badge></div><p v-if="outcome.reason" :class="outcome.status === 'FAILED' ? 'text-red-700' : 'text-gray-600'">{{ $t(`modelDiscovery.importReasons.${outcome.reason}`) }}</p></div></section>
      </div>
      <p v-if="needsReload" role="alert" class="text-sm text-gray-600">{{ $t("modelDiscovery.savedContextChanged") }}</p>
      <p v-if="error" role="alert" class="text-sm text-red-700">{{ error }}</p>
      <DialogFooter class="sticky -bottom-4 flex-col border-t border-gray-100 bg-white pt-3 sm:-bottom-6 sm:flex-col">
        <div class="flex w-full justify-end"><HelpHint :label="$t('common.details')" :content="[$t('modelDiscovery.defaultImpact'), $t('modelDiscovery.defaultPriceHint')].join(' ')" /></div>
        <div class="flex w-full flex-col gap-2 sm:flex-row sm:justify-end"><Button v-if="!saved && !busy" variant="outline" @click="load"><RefreshCw />{{ $t("modelDiscovery.reload") }}</Button><Button variant="outline" @click="open = false">{{ $t(busy ? 'modelDiscovery.cancel' : 'common.close') }}</Button><Button :disabled="!canAdd || !!busy" @click="add"><Loader2 v-if="busy === 'import'" class="animate-spin" /><Plus v-else />{{ $t("modelDiscovery.addSelected", { count: selected.size }) }}</Button></div>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>
