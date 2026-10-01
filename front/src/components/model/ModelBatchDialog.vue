<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Loader2, RefreshCw } from "lucide-vue-next";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Button } from "@/components/ui/button";
import { Label } from "@/components/ui/label";
import { Badge } from "@/components/ui/badge";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import type { ModelBatchResponse, ModelBatchResult } from "@/services/types";
import { applyModelBatch, getModelSummaryList, previewModelBatch } from "@/services/models";
import { useCatalogStoreRefresh } from "@/composables/useCatalogStoreRefresh";
import { includesCost, requiresWallet } from "@/utils/accounting";
import { normalizeError } from "@/utils/error";
import { BATCH_SCENES, batchModelsFingerprint, buildBatchRequest, canAcceptBatch, defaultBatchDraft, mergeBatchResults, settledBatchIds, type BatchDraft, type BatchModel, type BatchSwitch } from "./modelBatchState";

const props=defineProps<{models:BatchModel[];contextKey:string}>();
const open=defineModel<boolean>("open",{required:true});
const emit=defineEmits<{refreshed:[]}>();
const { t }=useI18n();
const { refreshCatalogStores,providerStore }=useCatalogStoreRefresh();
const draft=ref<BatchDraft>(defaultBatchDraft());
const snapshot=ref<BatchModel[]>([]);
const preview=ref<ModelBatchResponse|null>(null);
const outcomes=ref<ModelBatchResult[]>([]);
const busy=ref<"load"|"preview"|"apply"|null>(null);
const error=ref<string|null>(null);
const needsReload=ref(false);
let serial=0;let controller:AbortController|null=null;
const context=computed(()=>JSON.stringify({key:props.contextKey,ids:props.models.map(model=>model.id)}));
const settled=computed(()=>settledBatchIds(outcomes.value));
const request=computed(()=>buildBatchRequest(snapshot.value,draft.value,settled.value));
const requestSignature=computed(()=>JSON.stringify(request.value));
const previewSignature=ref("");
const canPreview=computed(()=>!busy.value && !needsReload.value && !!request.value);
const canApply=computed(()=>canPreview.value && !!preview.value && previewSignature.value===requestSignature.value && preview.value.results.some(result=>result.status!=="FAILED"));
const fields=computed(()=>draft.value.kind==="MODEL_STATE" ? [{key:"enabled" as const,label:"is_enabled"},{key:"direct" as const,label:"direct_access_enabled"}] : [{key:"wallet" as const,label:"wallet_debit_enabled"},{key:"cost" as const,label:"cost_included"}]);
function invalidate():void {serial+=1;controller?.abort();controller=null;busy.value=null;}
function accepted(ticket:{serial:number;context:string}):boolean{return canAcceptBatch(serial,open.value,context.value,ticket);}
function begin(stage:"load"|"preview"|"apply") {invalidate();error.value=null;const ticket={serial,context:context.value};const abort=new AbortController();controller=abort;busy.value=stage;return {ticket,abort};}
async function readSaved(ticket:{serial:number;context:string},signal:AbortSignal):Promise<void> {
  const models=await getModelSummaryList(signal);if(!accepted(ticket))return;
  // Missing roots retain the selected revision so preview can report NOT_FOUND.
  snapshot.value=props.models.map(selected=>models.find(model=>model.id===selected.id)??selected);
  needsReload.value=false;
}
async function reload():Promise<void> {
  const {ticket,abort}=begin("load");preview.value=null;
  try {await readSaved(ticket,abort.signal);}
  catch(cause){if(accepted(ticket)){needsReload.value=true;error.value=normalizeError(cause,t("modelBatch.loadFailed")).message;}}
  finally{if(accepted(ticket)){busy.value=null;controller=null;}}
}
async function runPreview():Promise<void> {
  if(!canPreview.value || !request.value)return;
  const payload=request.value;const signature=requestSignature.value;const {ticket,abort}=begin("preview");preview.value=null;
  try {const result=await previewModelBatch(payload,abort.signal);if(accepted(ticket)&&signature===requestSignature.value){preview.value=result;previewSignature.value=signature;}}
  catch(cause){if(accepted(ticket))error.value=normalizeError(cause,t("modelBatch.previewFailed")).message;}
  finally{if(accepted(ticket)){busy.value=null;controller=null;}}
}
async function apply():Promise<void> {
  if(!canApply.value || !request.value)return;
  const payload=request.value;const {ticket,abort}=begin("apply");
  try {
    const response=await applyModelBatch(payload,abort.signal);if(!accepted(ticket))return;
    outcomes.value=mergeBatchResults(outcomes.value,response.results);preview.value=null;
    try {await readSaved(ticket,abort.signal);if(!accepted(ticket))return;await refreshCatalogStores();if(accepted(ticket))emit("refreshed");}
    catch {if(accepted(ticket)){needsReload.value=true;error.value=t("modelBatch.refreshFailed");}}
  } catch(cause) {
    if(!accepted(ticket))return;
    needsReload.value=true;preview.value=null;error.value=`${t("modelBatch.resultUnknown")} ${normalizeError(cause).message}`;
  } finally {if(accepted(ticket)){busy.value=null;controller=null;}}
}
function name(result:ModelBatchResult):string{return result.public_name??props.models.find(model=>model.id===result.model_id)?.public_name??t("modelBatch.removedModel");}
function provider(result:ModelBatchResult):string|undefined {const id=result.provider_id??props.models.find(model=>model.id===result.model_id)?.provider_id;return providerStore.providers.find(item=>item.id===id)?.name;}
function changes(result:ModelBatchResult):{field:string;before:boolean;after:boolean}[] {
  if(!result.before||!result.after||!request.value && !preview.value)return [];
  const previous=result.before;const next=result.after;
  if(draft.value.kind==="MODEL_STATE")return fields.value.filter(field=>draft.value[field.key]!=="KEEP").map(field=>({field:field.label,before:field.key==="enabled"?previous.is_enabled:previous.direct_access_enabled,after:field.key==="enabled"?next.is_enabled:next.direct_access_enabled}));
  if(!previous.profile||!next.profile)return [];
  return fields.value.filter(field=>draft.value[field.key]!=="KEEP").map(field=>({field:field.label,before:field.key==="wallet"?requiresWallet(previous.profile!.accounting_mode):includesCost(previous.profile!.accounting_mode),after:field.key==="wallet"?requiresWallet(next.profile!.accounting_mode):includesCost(next.profile!.accounting_mode)}));
}
watch(requestSignature,()=>{preview.value=null;previewSignature.value="";if(busy.value==="preview")invalidate();},{flush:"sync"});
watch(()=>batchModelsFingerprint(props.models),(value)=>{preview.value=null;if(value!==batchModelsFingerprint(snapshot.value)&&busy.value!=="apply"){needsReload.value=true;if(busy.value==="preview")invalidate();}},{flush:"sync"});
watch([open,context],()=>{
  invalidate();preview.value=null;previewSignature.value="";outcomes.value=[];snapshot.value=[];draft.value=defaultBatchDraft();error.value=null;needsReload.value=false;
  if(open.value)void reload();
},{immediate:true});
onBeforeUnmount(invalidate);
</script>

<template>
  <Dialog v-model:open="open"><DialogContent class="sm:max-w-3xl" data-model-batch-dialog>
    <DialogHeader><DialogTitle>{{ t("modelBatch.title") }}</DialogTitle><DialogDescription>{{ t("modelBatch.scope",{count:props.models.length}) }}</DialogDescription></DialogHeader>
    <p v-if="busy==='load'" class="flex items-center gap-2 text-sm text-gray-600"><Loader2 class="size-4 animate-spin" />{{ t("common.loading") }}</p>
    <div class="grid grid-cols-1 gap-4 sm:grid-cols-2">
      <div class="space-y-1.5"><Label for="batch-kind">{{ t("modelBatch.kind") }}</Label><Select v-model="draft.kind" :disabled="!!busy"><SelectTrigger id="batch-kind" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="MODEL_STATE">{{ t("modelBatch.kinds.MODEL_STATE") }}</SelectItem><SelectItem value="ACCOUNTING">{{ t("modelBatch.kinds.ACCOUNTING") }}</SelectItem></SelectContent></Select></div>
      <div v-if="draft.kind==='ACCOUNTING'" class="space-y-1.5"><Label for="batch-scene">{{ t("modelBatch.scene") }}</Label><Select :model-value="draft.scene??undefined" :disabled="!!busy" @update:model-value="draft.scene=$event as BatchDraft['scene']"><SelectTrigger id="batch-scene" class="w-full"><SelectValue :placeholder="t('modelBatch.chooseScene')" /></SelectTrigger><SelectContent><SelectItem v-for="scene in BATCH_SCENES" :key="scene" :value="scene">{{ t(`modelCapabilities.items.${scene}.label`) }}</SelectItem></SelectContent></Select></div>
      <div v-for="field in fields" :key="field.key" class="space-y-1.5"><Label :for="`batch-${field.key}`">{{ t(`modelBatch.fields.${field.label}`) }}</Label><Select :model-value="draft[field.key]" :disabled="!!busy" @update:model-value="draft[field.key]=$event as BatchSwitch"><SelectTrigger :id="`batch-${field.key}`" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="value in ['KEEP','ON','OFF']" :key="value" :value="value">{{ t(`modelBatch.switches.${value}`) }}</SelectItem></SelectContent></Select></div>
    </div>
    <p v-if="draft.kind==='ACCOUNTING'" class="text-xs leading-5 text-gray-600">{{ t("modelBatch.accountingHint") }}</p>
    <p v-if="!request && !busy" class="text-xs text-gray-600">{{ t(outcomes.length&&settled.size===props.models.length?'modelBatch.allDone':'modelBatch.choosePatch') }}</p>
    <p v-if="needsReload" role="alert" class="text-sm text-gray-600">{{ t("modelBatch.contextChanged") }}</p>
    <p v-if="error" role="alert" class="text-sm text-red-700">{{ error }}</p>
    <section v-if="preview" class="space-y-3" aria-live="polite" data-model-batch-preview><h3 class="text-sm font-semibold">{{ t("modelBatch.previewTitle") }}</h3>
      <div v-for="result in preview.results" :key="result.model_id" class="space-y-2 border-b border-gray-200 pb-3"><div class="flex flex-wrap items-start justify-between gap-2"><div class="min-w-0"><p class="break-all text-sm font-medium">{{ name(result) }}</p><p v-if="provider(result)" class="text-xs text-gray-500">{{ provider(result) }}</p></div><Badge variant="outline">{{ t(`modelBatch.statuses.${result.status}`) }}</Badge></div><p v-if="result.reason" class="text-xs text-red-700">{{ t(`modelBatch.reasons.${result.reason}`) }}</p><dl v-else class="space-y-1 text-xs text-gray-600"><div v-for="change in changes(result)" :key="change.field" class="flex flex-wrap justify-between gap-2"><dt>{{ t(`modelBatch.fields.${change.field}`) }}</dt><dd>{{ t(change.before?'common.enabled':'common.disabled') }} → {{ t(change.after?'common.enabled':'common.disabled') }}</dd></div></dl></div>
    </section>
    <section v-if="outcomes.length" class="space-y-3" aria-live="polite" data-model-batch-results><h3 class="text-sm font-semibold">{{ t("modelBatch.resultsTitle") }}</h3><p class="text-xs text-gray-600">{{ t("modelBatch.retryHint") }}</p><div v-for="result in outcomes" :key="result.model_id" class="space-y-1 border-b border-gray-100 pb-2"><div class="flex flex-wrap justify-between gap-2"><span class="break-all text-sm">{{ name(result) }}</span><Badge variant="outline">{{ t(`modelBatch.statuses.${result.status}`) }}</Badge></div><p v-if="result.reason" :class="result.status==='FAILED'?'text-xs text-red-700':'text-xs text-gray-600'">{{ t(`modelBatch.reasons.${result.reason}`) }}</p></div></section>
    <DialogFooter class="sticky -bottom-4 flex-col border-t border-gray-100 bg-white pt-3 sm:-bottom-6 sm:flex-col"><p class="w-full text-xs leading-5 text-gray-600">{{ t("modelBatch.confirmHint") }}</p><div class="flex w-full flex-col gap-2 sm:flex-row sm:justify-end"><Button variant="outline" :disabled="!!busy" @click="reload"><RefreshCw class="size-4" />{{ t("modelBatch.reload") }}</Button><Button variant="outline" @click="open=false">{{ t("common.close") }}</Button><Button variant="outline" :disabled="!canPreview" @click="runPreview"><Loader2 v-if="busy==='preview'" class="size-4 animate-spin" />{{ t("modelBatch.preview") }}</Button><Button :disabled="!canApply" @click="apply"><Loader2 v-if="busy==='apply'" class="size-4 animate-spin" />{{ t("modelBatch.apply") }}</Button></div></DialogFooter>
  </DialogContent></Dialog>
</template>
