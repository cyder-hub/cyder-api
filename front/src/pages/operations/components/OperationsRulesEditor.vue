<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useMediaQuery } from "@vueuse/core";
import { Plus } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Switch } from "@/components/ui/switch";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Drawer, DrawerContent, DrawerFooter, DrawerHeader, DrawerTitle, DrawerDescription } from "@/components/ui/drawer";
import { getProviderCredentials } from "@/services/providers";
import { currentAccountGeneration, onAccountScopeChange } from "@/services/accountScope";
import type { ChannelDefinition, ProviderCredentialSummary, ProviderSummaryItem } from "@/services/types";
import { OPERATIONS_COST_GAPS, OPERATIONS_OWNERS, OPERATIONS_RULES, type OperationsRule, type OperationsRuleKind, type OperationsScope } from "@/services/types/operations";
import { defaultOperationsParameters, operationsParameterFields, operationsRuleKey, operationsScopeType, setOperationsParameter, validOperationsRule, retiredOperationsRule } from "../operationsRules";

const props = defineProps<{ providers: ProviderSummaryItem[]; definitions: ChannelDefinition[]; disabled: boolean; optionsFailed: boolean }>();
const rules = defineModel<OperationsRule[]>({ required: true });
const { t } = useI18n();
const desktop = useMediaQuery("(min-width: 640px)");
const open = ref(false), editing = ref<OperationsRule | null>(null), index = ref(-1), credentialProvider = ref("");
const credentials = ref<ProviderCredentialSummary[]>([]), credentialLoading = ref(false), credentialFailed = ref(false);
const knownCredentials = new Map<string, string>();
const generation = currentAccountGeneration(); let disposed = false, controller: AbortController | null = null;
const current = (request: AbortController) => !disposed && !request.signal.aborted && generation === currentAccountGeneration();
const apis = computed(() => {
  if (editing.value?.scope.type !== "SERVICE") return [];
  const id = editing.value.scope.provider_id, provider = props.providers.find(item => String(item.id) === id);
  return props.definitions.find(item => item.channel_type === provider?.channel_type)?.apis ?? [];
});
const operations = computed(() => editing.value?.scope.type === "SERVICE" ? apis.value.find(api => api.id === (editing.value!.scope as Extract<OperationsScope, { type: "SERVICE" }>).channel_api)?.operations ?? [] : []);
const fields = computed(() => editing.value ? operationsParameterFields(editing.value.parameters) : []);
const duplicate = computed(() => editing.value !== null && rules.value.some((rule, i) => i !== index.value && operationsRuleKey(rule) === operationsRuleKey(editing.value!)));
const canApply = computed(() => editing.value !== null && validOperationsRule(editing.value) && !duplicate.value && !props.disabled && !credentialLoading.value);
function scopeLabel(scope: OperationsScope): string {
  if (scope.type === "SERVICE") return `${props.providers.find(item => String(item.id) === scope.provider_id)?.name ?? t("operationsSettings.unavailableTarget")} · ${t(`operationsSettings.apiLabels.${scope.channel_api}`)} · ${t(`operationsSettings.operations.${scope.operation}`)} · ${t(`operationsSettings.modes.${scope.response_mode}`)}`;
  if (scope.type === "CREDENTIAL") return knownCredentials.get(scope.credential_id) ?? t("operationsSettings.savedCredential");
  return scope.type === "OWNER" ? t(`operationsSettings.owners.${scope.owner}`) : t(`operationsSettings.costGaps.${scope.category}`);
}
function setKind(value: unknown) {
  if (!editing.value || !OPERATIONS_RULES.includes(value as OperationsRuleKind)) return;
  const kind = value as OperationsRuleKind, type = operationsScopeType(kind);
  const scope: OperationsScope = type === "OWNER" ? { type, owner: "REQUEST_EVIDENCE_PERSISTENCE" } : type === "COST_GAP" ? { type, category: "MISSING_PRICE" } : type === "CREDENTIAL" ? { type, credential_id: "" } : { type: "SERVICE", provider_id: "", channel_api: "chat_completions", operation: "CONVERSATION", response_mode: "NON_STREAMING" };
  editing.value = { kind, scope, enabled: kind !== "SLOW_RESPONSE", parameters: defaultOperationsParameters(kind), repeat_interval_ms: 1800000 };
  credentials.value = []; credentialProvider.value = ""; controller?.abort(); credentialLoading.value = false;
}
function begin(at = -1) {
  if (props.disabled || (at < 0 && rules.value.length >= 500)) return;
  index.value = at; credentialProvider.value = ""; credentials.value = []; credentialFailed.value = false;
  editing.value = at >= 0 ? JSON.parse(JSON.stringify(rules.value[at])) : { kind: "OWNER_FAILURE", scope: { type: "OWNER", owner: "REQUEST_EVIDENCE_PERSISTENCE" }, enabled: true, parameters: defaultOperationsParameters("OWNER_FAILURE"), repeat_interval_ms: 1800000 };
  open.value = true;
}
function chooseProvider(value: unknown) {
  if (!editing.value || editing.value.scope.type !== "SERVICE") return;
  editing.value.scope.provider_id = String(value);
  const first = apis.value[0]; if (first) { editing.value.scope.channel_api = first.id; editing.value.scope.operation = first.operations[0] ?? "CONVERSATION"; }
}
function chooseApi(value: unknown) {
  if (!editing.value || editing.value.scope.type !== "SERVICE") return;
  const api = apis.value.find(item => item.id === value); if (!api) return;
  editing.value.scope.channel_api = api.id; editing.value.scope.operation = api.operations[0] ?? "CONVERSATION";
}
async function chooseCredentialProvider(value: unknown) {
  if (!editing.value || editing.value.scope.type !== "CREDENTIAL") return;
  controller?.abort(); const request = new AbortController(); controller = request;
  credentialProvider.value = String(value); editing.value.scope.credential_id = ""; credentials.value = []; credentialLoading.value = true; credentialFailed.value = false;
  try {
    const items = await getProviderCredentials(credentialProvider.value, request.signal); if (!current(request)) return;
    credentials.value = items;
    const provider = props.providers.find(item => String(item.id) === credentialProvider.value);
    for (const item of items) knownCredentials.set(String(item.id), `${provider?.name ?? t("operationsSettings.unavailableTarget")} · ${item.description || `${item.key_prefix}••••${item.key_last4}`}`);
  } catch { if (current(request)) credentialFailed.value = true; }
  finally { if (current(request)) credentialLoading.value = false; }
}
function value(field: string): string | number {
  const result = (editing.value?.parameters as unknown as Record<string, unknown>)?.[field]; return typeof result === "number" && Number.isFinite(result) ? result : "";
}
function parameter(field: string, value: string | number) { if (editing.value) editing.value.parameters = setOperationsParameter(editing.value.parameters, field, value); }
function apply() {
  if (!canApply.value || !editing.value) return;
  const rule = JSON.parse(JSON.stringify(editing.value)) as OperationsRule;
  if (index.value >= 0) rules.value.splice(index.value, 1, rule); else rules.value.push(rule);
  open.value = false; editing.value = null;
}
function close(value: boolean) { open.value = value; if (!value) { controller?.abort(); editing.value = null; credentials.value = []; credentialLoading.value = false; } }
function dispose() { disposed = true; close(false); knownCredentials.clear(); stopScope(); }
const activeOwners=OPERATIONS_OWNERS.filter(owner=>owner!=="METRICS_RECONCILIATION"&&owner!=="COST_ANALYSIS_RECONCILIATION");
const activeCostGaps=OPERATIONS_COST_GAPS.filter(gap=>gap!=="PENDING_PROJECTION");
const stopScope = onAccountScopeChange(dispose); onBeforeUnmount(dispose);
</script>

<template>
  <div class="space-y-4" data-notification-rules>
    <div class="flex flex-wrap items-center justify-between gap-3"><h2 class="text-base font-semibold">{{ t("operationsSettings.rulesTitle") }}</h2><Button id="notification-add-rule" variant="outline" :disabled="props.disabled || rules.length >= 500" @click="begin()"><Plus class="size-4" />{{ t("operationsSettings.addRule") }}</Button></div>
    <p v-if="!rules.length" class="text-sm text-muted-foreground">{{ t("operationsSettings.defaultRules") }}</p>
    <div v-for="(rule, i) in rules" :key="operationsRuleKey(rule)" class="flex flex-col gap-3 border-b border-border py-3 sm:flex-row sm:items-center sm:justify-between" :data-notification-rule="i">
      <div class="min-w-0"><p class="text-sm font-medium">{{ t(`operationsSettings.ruleKinds.${rule.kind}`) }}</p><p class="mt-1 break-words text-xs text-muted-foreground">{{ scopeLabel(rule.scope) }}</p></div>
      <div class="flex flex-wrap items-center gap-2"><Badge variant="secondary">{{ t(retiredOperationsRule(rule) ? "operationsSettings.retired" : rule.enabled ? "operationsSettings.enabled" : "operationsSettings.disabled") }}</Badge><Button variant="ghost" size="sm" :disabled="props.disabled || retiredOperationsRule(rule)" data-rule-edit @click="begin(i)">{{ t("common.edit") }}</Button><Button variant="ghost" size="sm" :disabled="props.disabled" data-rule-remove @click="rules.splice(i, 1)">{{ t("common.delete") }}</Button></div>
    </div>
    <Drawer :open="open" :direction="desktop ? 'right' : 'bottom'" @update:open="close">
      <DrawerContent class="max-h-[90dvh] sm:h-dvh sm:max-h-dvh sm:w-[32rem] sm:max-w-[90vw]">
        <DrawerHeader><DrawerTitle>{{ t("operationsSettings.editRule") }}</DrawerTitle><DrawerDescription>{{ t("operationsSettings.ruleDescription") }}</DrawerDescription></DrawerHeader>
        <div v-if="editing" class="min-h-0 flex-1 space-y-5 overflow-y-auto px-4 pb-5" data-notification-rule-editor>
          <div class="space-y-2"><Label for="notification-rule-kind">{{ t("operationsSettings.ruleKind") }}</Label><Select :model-value="editing.kind" @update:model-value="setKind"><SelectTrigger id="notification-rule-kind" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="kind in OPERATIONS_RULES" :key="kind" :value="kind">{{ t(`operationsSettings.ruleKinds.${kind}`) }}</SelectItem></SelectContent></Select></div>
          <div class="flex items-center justify-between rounded-lg border border-border p-3.5"><Label for="notification-rule-enabled">{{ t("operationsSettings.ruleEnabled") }}</Label><Switch id="notification-rule-enabled" v-model="editing.enabled" /></div>
          <template v-if="editing.scope.type === 'SERVICE' || editing.scope.type === 'CREDENTIAL'">
            <div class="space-y-2"><Label for="notification-rule-provider">{{ t("operationsSettings.provider") }}</Label><Select :model-value="editing.scope.type === 'SERVICE' ? editing.scope.provider_id : credentialProvider" :disabled="props.optionsFailed" @update:model-value="value => editing?.scope.type === 'SERVICE' ? chooseProvider(value) : chooseCredentialProvider(value)"><SelectTrigger id="notification-rule-provider" class="w-full"><SelectValue :placeholder="t('operationsSettings.chooseProvider')" /></SelectTrigger><SelectContent><SelectItem v-for="provider in props.providers" :key="provider.id" :value="String(provider.id)" :disabled="!Number.isSafeInteger(provider.id)">{{ provider.name }}</SelectItem></SelectContent></Select></div>
            <p v-if="props.optionsFailed" class="text-sm text-destructive">{{ t("operationsSettings.optionsFailed") }}</p>
          </template>
          <template v-if="editing.scope.type === 'SERVICE'">
            <div class="space-y-2"><Label for="notification-rule-api">{{ t("operationsSettings.channelApi") }}</Label><Select :model-value="editing.scope.channel_api" :disabled="!apis.length" @update:model-value="chooseApi"><SelectTrigger id="notification-rule-api" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="api in apis" :key="api.id" :value="api.id">{{ t(`operationsSettings.apiLabels.${api.id}`) }}</SelectItem></SelectContent></Select></div>
            <div class="space-y-2"><Label for="notification-rule-operation">{{ t("operationsSettings.operation") }}</Label><Select v-model="editing.scope.operation" :disabled="!operations.length"><SelectTrigger id="notification-rule-operation" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="operation in operations" :key="operation" :value="operation">{{ t(`operationsSettings.operations.${operation}`) }}</SelectItem></SelectContent></Select></div>
            <div class="space-y-2"><Label for="notification-rule-mode">{{ t("operationsSettings.responseMode") }}</Label><Select v-model="editing.scope.response_mode"><SelectTrigger id="notification-rule-mode" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="mode in ['NON_STREAMING', 'STREAMING', 'NOT_FORMED']" :key="mode" :value="mode">{{ t(`operationsSettings.modes.${mode}`) }}</SelectItem></SelectContent></Select></div>
          </template>
          <div v-if="editing.scope.type === 'CREDENTIAL'" class="space-y-2"><Label for="notification-rule-credential">{{ t("operationsSettings.credential") }}</Label><Select v-model="editing.scope.credential_id" :disabled="credentialLoading"><SelectTrigger id="notification-rule-credential" class="w-full"><SelectValue :placeholder="t('operationsSettings.chooseCredential')" /></SelectTrigger><SelectContent><SelectItem v-if="editing.scope.credential_id && !credentials.some(item => String(item.id) === (editing!.scope as Extract<OperationsScope, {type:'CREDENTIAL'}>).credential_id)" :value="editing.scope.credential_id">{{ t("operationsSettings.savedCredential") }}</SelectItem><SelectItem v-for="item in credentials" :key="item.id" :value="String(item.id)" :disabled="!Number.isSafeInteger(item.id)">{{ knownCredentials.get(String(item.id)) }}</SelectItem></SelectContent></Select><p v-if="credentialFailed" class="text-sm text-destructive">{{ t("operationsSettings.optionsFailed") }}</p></div>
          <div v-if="editing.scope.type === 'OWNER'" class="space-y-2"><Label for="notification-rule-owner">{{ t("operationsSettings.owner") }}</Label><Select v-model="editing.scope.owner"><SelectTrigger id="notification-rule-owner" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="owner in activeOwners" :key="owner" :value="owner">{{ t(`operationsSettings.owners.${owner}`) }}</SelectItem></SelectContent></Select></div>
          <div v-if="editing.scope.type === 'COST_GAP'" class="space-y-2"><Label for="notification-rule-gap">{{ t("operationsSettings.costGap") }}</Label><Select v-model="editing.scope.category"><SelectTrigger id="notification-rule-gap" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="gap in activeCostGaps" :key="gap" :value="gap">{{ t(`operationsSettings.costGaps.${gap}`) }}</SelectItem></SelectContent></Select></div>
          <div class="grid grid-cols-1 gap-4 sm:grid-cols-2"><div v-for="field in fields" :key="field.key" class="space-y-2"><Label :for="`notification-rule-${field.key}`">{{ t(`operationsSettings.parameters.${field.key}`) }}</Label><Input :id="`notification-rule-${field.key}`" type="number" :min="field.min" :max="field.max" step="1" :model-value="value(field.key)" :placeholder="field.optional ? t('operationsSettings.optionalThreshold') : undefined" @update:model-value="next => parameter(field.key, next)" /></div><div class="space-y-2"><Label for="notification-rule-repeat">{{ t("operationsSettings.repeatInterval") }}</Label><Input id="notification-rule-repeat" type="number" min="60000" max="86400000" step="1000" :model-value="editing.repeat_interval_ms" @update:model-value="value => editing && (editing.repeat_interval_ms = value === '' ? Number.NaN : Number(value))" /></div></div>
          <p v-if="!canApply" class="text-sm text-destructive" role="alert">{{ t(duplicate ? "operationsSettings.duplicateRule" : "operationsSettings.invalidRule") }}</p>
        </div>
        <DrawerFooter class="shrink-0 border-t border-border"><Button id="notification-rule-apply" :disabled="!canApply" @click="apply">{{ t("operationsSettings.applyRule") }}</Button><Button variant="ghost" @click="close(false)">{{ t("common.cancel") }}</Button></DrawerFooter>
      </DrawerContent>
    </Drawer>
  </div>
</template>
