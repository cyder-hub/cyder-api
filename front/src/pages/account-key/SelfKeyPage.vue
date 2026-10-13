<script setup lang="ts">
import { createInitialRead } from "@/services/initialRead";
import { Loader2,RefreshCw } from "lucide-vue-next";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { selfQueryReason } from "@/services/selfErrors";
import type { SelfQueryReason } from "@/services/types/selfErrors";
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { onBeforeRouteLeave } from "vue-router";
import { useAppI18n } from "@/i18n";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Pagination, PaginationContent, PaginationEllipsis, PaginationFirst, PaginationItem, PaginationLast, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import { Textarea } from "@/components/ui/textarea";
import { accountVerificationState, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { createSelfKey, listSelfKeys, revokeSelfKey, rotateSelfKey } from "@/services/selfKeys";
import type { SelfKey, SelfKeyPage } from "@/services/types/selfKeys";
import { confirm, toastController } from "@/services/uiFeedback";
import { formatTimestamp } from "@/utils/datetime";
import { buildSelfKeyCreate, canCreateKey, canRotateKey, createEphemeralKeySecret, keyCapacity } from "./keyState";

const { t, locale } = useAppI18n();
const PAGE_SIZE = 20;
const page = ref(1);
const keys = ref<SelfKeyPage | null>(null);
const loading = ref(true);
const failureReason = ref<SelfQueryReason>("UNAVAILABLE");
const error = ref<string | null>(null);
const busy = ref(false);
const createOpen = ref(false);
const name = ref("");
const description = ref("");
const expiresAt = ref("");
const formError = ref("");
const secret = createEphemeralKeySecret();
const issued = secret.issued;
const capacity = computed(() => keys.value ? keyCapacity(keys.value) : "AVAILABLE");
let controller: AbortController | null = null;
let readPage = 0;

function resetDraft(): void {
  name.value = "";
  description.value = "";
  expiresAt.value = "";
  formError.value = "";
}
function clearSensitive(): void {
  controller?.abort(); keys.value = null; error.value = null; failureReason.value = "UNAVAILABLE";
  secret.clear();
  createOpen.value = false;
  resetDraft();
}

async function load(): Promise<void> {
  if(accountVerificationState().pending)return;
  if(controller && readPage===page.value)return;
  controller?.abort();
  const current = new AbortController();
  controller = current;
  readPage=page.value;
  loading.value = true;
  error.value = null; failureReason.value = "UNAVAILABLE";
  try {
    const result = await listSelfKeys(PAGE_SIZE, (page.value - 1) * PAGE_SIZE, current.signal);
    if (current.signal.aborted) return;
    if (result.total > 0 && result.items.length === 0 && page.value > 1) {
      page.value -= 1;
      void load();
      return;
    }
    keys.value = result;
  } catch (failure) { if (!current.signal.aborted) { error.value = t("selfKeys.loadFailed"); failureReason.value = selfQueryReason(failure); } }
  finally { if (controller===current) {controller=null;loading.value=false;} }
}

async function create(): Promise<void> {
  if (!keys.value || !canCreateKey(keys.value) || busy.value) return;
  const payload = buildSelfKeyCreate(name.value, description.value, expiresAt.value, Date.now());
  if (!payload) { formError.value = t("selfKeys.invalidDraft"); return; }
  formError.value = "";
  const started = secret.epoch();
  busy.value = true;
  try {
    const result = await createSelfKey(payload);
    if (!secret.accept(result, started)) return;
    createOpen.value = false;
    resetDraft();
    await load();
  } catch {
    if (secret.epoch() !== started) return;
    toastController.warn(t("selfKeys.commandUncertain"));
    await load();
  } finally { busy.value = false; }
}

async function rotate(key: SelfKey): Promise<void> {
  if (!keys.value || !canRotateKey(keys.value, key) || busy.value) return;
  const accepted = await confirm({ title: t("selfKeys.rotateConfirm", { name: key.name }),
    description: t("selfKeys.rotateImpact"), confirmText: t("selfKeys.rotate") });
  if (!accepted) return;
  const started = secret.epoch();
  busy.value = true;
  try {
    const result = await rotateSelfKey(key.id, key.revision);
    if (!secret.accept(result, started)) return;
    await load();
  } catch {
    if (secret.epoch() !== started) return;
    toastController.warn(t("selfKeys.commandUncertain"));
    await load();
  } finally { busy.value = false; }
}

async function revoke(key: SelfKey): Promise<void> {
  if (busy.value) return;
  const accepted = await confirm({ title: t("selfKeys.revokeConfirm", { name: key.name }),
    description: t("selfKeys.revokeImpact"), confirmText: t("selfKeys.revoke") });
  if (!accepted) return;
  const started = secret.epoch();
  busy.value = true;
  try {
    await revokeSelfKey(key.id, key.revision);
    if (secret.epoch() !== started) return;
    toastController.success(t("selfKeys.revoked"));
    await load();
  } catch {
    if (secret.epoch() !== started) return;
    toastController.warn(t("selfKeys.commandUncertain"));
    await load();
  } finally { busy.value = false; }
}

async function copySecret(): Promise<void> {
  const value = issued.value?.api_key;
  if (!value) return;
  const started = secret.epoch();
  try {
    if (!navigator.clipboard?.writeText) throw new Error("clipboard unavailable");
    await navigator.clipboard.writeText(value);
    if (started === secret.epoch()) toastController.success(t("selfKeys.copied"));
  } catch {
    if (started === secret.epoch()) toastController.error(t("selfKeys.copyFailed"));
  }
}
function changePage(next: number): void { page.value = next; void load(); }
const stopScope = onAccountScopeChange(clearSensitive);
const initialRead=createInitialRead(load,()=>accountVerificationState().pending);
const stopVerification = onAccountVerificationChange((state) => {
  if (state.pending) {controller?.abort();controller=null;loading.value=false;secret.clear();createOpen.value=false;resetDraft();}
  else initialRead();
});
onMounted(initialRead);
onBeforeRouteLeave(() => { clearSensitive(); controller?.abort(); });
onBeforeUnmount(() => { stopScope(); stopVerification(); clearSensitive(); controller?.abort(); });
watch(createOpen, (open) => { if (!open) resetDraft(); });
</script>

<template>
  <CrudPageLayout data-self-keys :title="t('selfKeys.title')" :loading="loading" :error="error">
    <template #actions><Button variant="outline" :disabled="loading" @click="load"><Loader2 v-if="loading" class="animate-spin" /><RefreshCw v-else />{{t('common.refresh')}}</Button><Button variant="outline" :disabled="!keys || !canCreateKey(keys) || busy" @click="createOpen = true">{{ t("selfKeys.create") }}</Button></template>
    <template #error><SelfErrorNotice context="query" :reason="failureReason" :title="t('selfKeys.loadFailed')" retry-read @retry="load" /></template>
    <div v-if="keys" class="space-y-5">
      <div class="border-b border-gray-100 pb-4"><p class="text-sm font-medium text-gray-900">{{ t("selfKeys.capacity", { count: keys.total, max: keys.max_keys_per_user }) }}</p><p v-if="capacity === 'AT_LIMIT'" class="mt-1 text-xs text-gray-500">{{ t("selfKeys.atLimit") }}</p><p v-else-if="capacity === 'OVER_LIMIT'" class="mt-1 text-xs text-amber-700">{{ t("selfKeys.overLimit") }}</p></div>
      <p v-if="keys.total === 0" class="py-12 text-center text-sm text-gray-500">{{ t("selfKeys.empty") }}</p>
      <div v-for="key in keys.items" :key="key.id" class="flex flex-col gap-3 border-b border-gray-100 pb-4 sm:flex-row sm:items-center sm:justify-between">
        <div class="min-w-0 space-y-1"><div class="flex flex-wrap items-center gap-2"><p class="truncate text-sm font-medium text-gray-900">{{ key.name }}</p><Badge :variant="key.status === 'ACTIVE' ? 'secondary' : 'outline'">{{ t(`selfKeys.status.${key.status}`) }}</Badge></div><p class="font-mono text-xs text-gray-500">{{ key.key_prefix }}…{{ key.key_last4 }}</p><p v-if="key.description" class="text-xs text-gray-500">{{ key.description }}</p><p v-if="key.expires_at !== null" class="text-xs text-gray-500">{{ t("selfKeys.expiresAt") }}: {{ formatTimestamp(key.expires_at, locale) }}</p></div>
        <div class="flex shrink-0 flex-wrap gap-2"><Button variant="outline" size="sm" :disabled="busy || !canRotateKey(keys, key)" @click="rotate(key)">{{ t("selfKeys.rotate") }}</Button><Button variant="ghost" size="sm" class="text-red-600" :disabled="busy" @click="revoke(key)">{{ t("selfKeys.revoke") }}</Button></div>
      </div>
      <Pagination v-if="keys.total > PAGE_SIZE" v-slot="{ page: current }" :total="keys.total" :items-per-page="PAGE_SIZE" :page="page" :sibling-count="1" show-edges @update:page="changePage"><PaginationContent v-slot="{ items }"><PaginationFirst /><PaginationPrevious /><template v-for="(item, index) in items" :key="index"><PaginationItem v-if="item.type === 'page'" :value="item.value" :is-active="item.value === current">{{ item.value }}</PaginationItem><PaginationEllipsis v-else :index="index" /></template><PaginationNext /><PaginationLast /></PaginationContent></Pagination>
    </div>
    <template #modals>
      <Dialog :open="createOpen" @update:open="createOpen = $event"><DialogContent class="sm:max-w-lg"><DialogHeader><DialogTitle>{{ t("selfKeys.create") }}</DialogTitle></DialogHeader><form id="self-key-create" class="space-y-4" @submit.prevent="create"><div class="space-y-2"><Label for="self-key-name">{{ t("selfKeys.name") }}</Label><Input id="self-key-name" v-model="name" maxlength="120" required class="w-full" /></div><div class="space-y-2"><Label for="self-key-description">{{ t("selfKeys.description") }}</Label><Textarea id="self-key-description" v-model="description" maxlength="500" class="w-full" /></div><div class="space-y-2"><Label for="self-key-expiry">{{ t("selfKeys.expiresAt") }}</Label><Input id="self-key-expiry" v-model="expiresAt" type="datetime-local" class="w-full" /><p class="text-xs text-gray-500">{{ t("selfKeys.expiryHelp") }}</p></div><p v-if="formError" role="alert" class="text-sm text-red-700">{{ formError }}</p></form><DialogFooter><Button variant="ghost" :disabled="busy" @click="createOpen = false">{{ t("common.cancel") }}</Button><Button type="submit" form="self-key-create" :disabled="busy">{{ t("selfKeys.create") }}</Button></DialogFooter></DialogContent></Dialog>
      <Dialog :open="issued !== null" @update:open="(open) => { if (!open) secret.clear(); }"><DialogContent :show-close-button="false" @escape-key-down.prevent @pointer-down-outside.prevent @interact-outside.prevent><DialogHeader><DialogTitle>{{ t("selfKeys.secretTitle") }}</DialogTitle></DialogHeader><p class="text-sm text-gray-600">{{ t("selfKeys.secretOneTime") }}</p><Textarea v-if="issued" :model-value="issued.api_key" readonly autocomplete="off" spellcheck="false" class="font-mono" /><DialogFooter><Button variant="outline" @click="copySecret">{{ t("selfKeys.copy") }}</Button><Button @click="secret.clear()">{{ t("selfKeys.acknowledge") }}</Button></DialogFooter></DialogContent></Dialog>
    </template>
  </CrudPageLayout>
</template>
