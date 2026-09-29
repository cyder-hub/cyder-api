<template>
  <Dialog :open="open" @update:open="handleOpenChange">
    <DialogContent class="flex max-h-[94dvh] flex-col overflow-hidden p-0 sm:max-w-4xl">
      <DialogHeader class="shrink-0 border-b border-gray-100 px-4 py-4 text-left sm:px-6">
        <DialogTitle>{{ $t("providerEditPage.diagnostics.advancedTitle", { name: model.public_name }) }}</DialogTitle>
        <DialogDescription>{{ phase === "config" ? $t("providerEditPage.diagnostics.advancedDescription") : $t("providerEditPage.diagnostics.resultsDescription") }}</DialogDescription>
      </DialogHeader>

      <div v-if="phase === 'config'" class="min-h-0 flex-1 space-y-5 overflow-y-auto px-4 py-4 sm:px-6">
        <section class="space-y-2">
          <Label>{{ $t("providerEditPage.diagnostics.apiCases") }}</Label>
          <p v-if="!visibleApis.length" class="text-sm text-gray-500">{{ $t("providerEditPage.diagnostics.noCompatibleApis") }}</p>
          <div v-for="api in visibleApis" :key="api.id" class="rounded-lg border border-gray-200 p-3">
            <label class="flex items-center gap-2 text-sm font-medium">
              <Checkbox :model-value="(selectedPairs[api.id]?.length ?? 0) > 0" @update:model-value="toggleApi(api, $event === true)" />
              <span class="font-mono">{{ api.id }}</span>
              <Badge v-if="disabledApis.includes(api.id)" variant="outline" class="ml-auto text-[10px]">{{ $t("providerEditPage.diagnostics.policyDisabled") }}</Badge>
            </label>
            <div class="mt-3 grid gap-2 sm:grid-cols-2">
              <label v-for="item in casesForApi(api)" :key="item.id" class="flex items-start gap-2 text-sm">
                <Checkbox :model-value="selectedPairs[api.id]?.includes(item.id) ?? false" @update:model-value="toggleCase(api.id, item.id, $event === true)" />
                <span class="min-w-0"><span class="block">{{ $t(`providerEditPage.diagnostics.case.${item.id}`) }}</span><span class="text-xs text-gray-500">{{ $t("providerEditPage.diagnostics.caseBudget", { requests: item.maxRequests, images: item.images }) }}</span></span>
              </label>
            </div>
          </div>
        </section>

        <div class="grid gap-4 sm:grid-cols-2">
          <div class="space-y-1.5">
            <Label>{{ $t("providerEditPage.diagnostics.credential") }}</Label>
            <Select :model-value="credentialId === null ? undefined : String(credentialId)" @update:model-value="credentialId = Number($event)">
              <SelectTrigger class="w-full"><SelectValue :placeholder="$t('providerEditPage.diagnostics.selectCredential')" /></SelectTrigger>
              <SelectContent><SelectItem v-for="credential in usableCredentials" :key="credential.id" :value="String(credential.id)">{{ credential.description || credential.key_prefix }} · {{ credential.key_prefix }}••••{{ credential.key_last4 }}</SelectItem></SelectContent>
            </Select>
          </div>
          <div v-if="hostCaseSelected" class="space-y-1.5">
            <Label>{{ $t("providerEditPage.diagnostics.hostModel") }}</Label>
            <Select :model-value="hostModelId === null ? undefined : String(hostModelId)" @update:model-value="hostModelId = Number($event)">
              <SelectTrigger class="w-full"><SelectValue :placeholder="$t('providerEditPage.diagnostics.selectHost')" /></SelectTrigger>
              <SelectContent><SelectItem v-for="host in hostModels" :key="host.id" :value="String(host.id)">{{ host.public_name }}</SelectItem></SelectContent>
            </Select>
          </div>
        </div>

        <div class="rounded-lg border border-gray-200 bg-gray-50 p-3 text-sm">
          <div v-if="previewLoading" class="flex items-center gap-2 text-gray-500"><Loader2 class="h-4 w-4 animate-spin" />{{ $t("providerEditPage.diagnostics.previewing") }}</div>
          <p v-else-if="previewError" class="text-red-600">{{ previewError }}</p>
          <template v-else-if="preview">
            <div class="flex flex-wrap gap-x-5 gap-y-1"><span>{{ $t("providerEditPage.diagnostics.maxRequests") }}: <strong>{{ preview.max_requests }}</strong></span><span>{{ $t("providerEditPage.diagnostics.images") }}: <strong>{{ preview.involved_images }}</strong></span></div>
            <p class="mt-2 text-xs text-gray-600">{{ $t("providerEditPage.diagnostics.consumer") }}: {{ preview.consumer.name }} · {{ preview.consumer.key_prefix }}••••{{ preview.consumer.key_last4 }}</p>
            <div v-for="group in previewGroups" :key="group.api" class="mt-3 border-t border-gray-200 pt-2">
              <p class="font-mono text-xs font-medium text-gray-900">{{ group.api }}</p>
              <div class="mt-1.5 flex flex-wrap gap-1.5">
                <span v-for="item in group.items" :key="item.case_id" class="rounded border border-gray-200 bg-white px-2 py-1 text-xs text-gray-700">
                  {{ $t(`providerEditPage.diagnostics.case.${item.case_id}`) }} · {{ $t("providerEditPage.diagnostics.caseBudget", { requests: item.max_requests, images: item.involved_images }) }}
                  <span v-if="!item.executable" class="text-amber-700"> · {{ exclusionLabel(item.exclusion_reason) }}</span>
                </span>
              </div>
            </div>
          </template>
          <p v-else class="text-gray-500">{{ $t("providerEditPage.diagnostics.completeSelections") }}</p>
        </div>
      </div>

      <div v-else class="min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-4 sm:px-6">
        <p v-if="previewError" class="rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-700">{{ previewError }}</p>
        <div class="grid gap-3 sm:grid-cols-3">
          <div class="rounded-lg border border-gray-200 p-3"><p class="text-xs text-gray-500">{{ $t("providerEditPage.diagnostics.progress") }}</p><p class="mt-1 font-semibold">{{ completedCount }} / {{ resultRows.length }}</p></div>
          <div class="rounded-lg border border-gray-200 p-3 sm:col-span-2"><p class="text-xs text-gray-500">{{ $t("providerEditPage.diagnostics.knownCostTotal") }}</p><p class="mt-1 font-mono text-sm">{{ costSummary }}</p></div>
        </div>
        <section v-for="group in groupedRows" :key="group.api" class="overflow-hidden rounded-lg border border-gray-200">
          <h3 class="border-b border-gray-200 bg-gray-50 px-3 py-2 font-mono text-sm font-semibold">{{ group.api }}</h3>
          <div class="divide-y divide-gray-100">
            <details v-for="row in group.rows" :key="row.id" class="group px-3 py-3">
              <summary class="grid cursor-pointer list-none grid-cols-[minmax(0,1fr)_auto] items-center gap-3 text-sm">
                <span class="truncate">{{ $t(`providerEditPage.diagnostics.case.${row.item.case_id}`) }}</span>
                <Badge :variant="row.status === 'SUCCEEDED' ? 'secondary' : 'outline'">{{ $t(`providerEditPage.diagnostics.execution.${row.status}`) }}</Badge>
              </summary>
              <div class="mt-3 grid gap-2 text-xs text-gray-600 sm:grid-cols-4">
                <span>{{ $t("providerEditPage.diagnostics.inputTokens") }}: {{ row.state?.result?.input_tokens ?? $t("common.notAvailable") }}</span>
                <span>{{ $t("providerEditPage.diagnostics.outputTokens") }}: {{ row.state?.result?.output_tokens ?? $t("common.notAvailable") }}</span>
                <span>{{ $t("providerEditPage.diagnostics.elapsed") }}: {{ row.state?.result ? `${row.state.result.elapsed_ms} ms` : $t("common.notAvailable") }}</span>
                <span>{{ $t("providerEditPage.diagnostics.cost") }}: {{ rowCost(row) }}</span>
              </div>
              <div v-if="row.state?.result" class="mt-2 grid gap-2 text-xs text-gray-600 sm:grid-cols-2">
                <span>{{ $t("providerEditPage.diagnostics.requestStatuses") }}: {{ row.state.result.request_statuses.join(", ") || $t("common.notAvailable") }}</span>
                <span>{{ $t("providerEditPage.diagnostics.assertionStatus") }}: {{ $t(`providerEditPage.diagnostics.assertion.${row.state.result.assertion_status}`) }}</span>
                <span>{{ $t("providerEditPage.diagnostics.persistenceStatuses") }}: {{ row.state.result.persistence_statuses.join(", ") || $t("common.notAvailable") }}</span>
                <span>{{ $t("providerEditPage.diagnostics.billingConfirmation") }}: {{ $t(row.state.result.billing_confirmed ? "providerEditPage.diagnostics.confirmed" : "providerEditPage.diagnostics.unconfirmed") }}</span>
              </div>
              <p v-if="row.item.exclusion_reason || row.state?.error || row.state?.result?.error" class="mt-2 break-words text-xs text-red-600">{{ row.item.exclusion_reason || row.state?.error || row.state?.result?.error }}</p>
              <div v-if="row.state?.result?.request_ids.length" class="mt-2 flex flex-wrap gap-2"><RouterLink v-for="requestId in row.state.result.request_ids" :key="requestId" class="text-xs text-blue-700 underline" :to="{ name: RouteName.Record, query: { request_id: requestId, record_tab: 'overview' } }">{{ requestId }}</RouterLink></div>
            </details>
          </div>
        </section>
      </div>

      <DialogFooter class="shrink-0 border-t border-gray-100 bg-white px-4 py-3 sm:px-6">
        <template v-if="phase === 'config'">
          <Button variant="ghost" @click="requestClose">{{ $t("common.cancel") }}</Button>
          <Button :disabled="!canStart" @click="startRun(true)">{{ $t("providerEditPage.diagnostics.start") }}</Button>
        </template>
        <template v-else-if="running">
          <Button variant="destructive" @click="cancelRun">{{ $t("providerEditPage.diagnostics.interrupt") }}</Button>
        </template>
        <template v-else>
          <Button variant="outline" @click="phase = 'config'">{{ $t("providerEditPage.diagnostics.backToConfig") }}</Button>
          <Button @click="startRun(false)">{{ $t("providerEditPage.diagnostics.rerun") }}</Button>
        </template>
      </DialogFooter>
    </DialogContent>
  </Dialog>
</template>

<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, onBeforeUnmount, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Loader2 } from "lucide-vue-next";
import { RouterLink } from "vue-router";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { planModelDiagnostics } from "@/services/modelDiagnostics";
import { confirm } from "@/services/uiFeedback";
import type { ChannelApiDefinition, ChannelApiId, ChannelCredentialForm, ModelDiagnosticPlan } from "@/services/types";
import type { LocalEditableModelItem, LocalProviderCredentialItem } from "../types";
import { availableDiagnosticCases, formatDiagnosticPicos } from "../composables/diagnosticViewModel";
import { diagnosticPlanItemId, type ModelDiagnosticsController } from "../composables/useModelDiagnostics";

const props = defineProps<{
  open: boolean;
  providerId: number;
  model: LocalEditableModelItem;
  apis: ChannelApiDefinition[];
  disabledApis: ChannelApiId[];
  credentialForm: ChannelCredentialForm;
  credentials: LocalProviderCredentialItem[];
  models: LocalEditableModelItem[];
  controller: ModelDiagnosticsController;
}>();
const emit = defineEmits<{ "update:open": [value: boolean] }>();
const { t: $t, te: $te } = useI18n();
const phase = ref<"config" | "results">("config");
const selectedPairs = ref<Record<string, string[]>>({});
const credentialId = ref<number | null>(null);
const hostModelId = ref<number | null>(null);
const preview = ref<ModelDiagnosticPlan | null>(null);
const prepared = ref<ModelDiagnosticPlan | null>(null);
const knownCostTotals = ref<Array<{ currency: string; amountPicos: string }>>([]);
const unknownCostCount = ref(0);
const previewLoading = ref(false);
const previewError = ref<string | null>(null);
const running = ref(false);
let previewController: AbortController | null = null;
let previewGeneration = 0;

const groupId = computed(() => `advanced:${props.model.id}`);
const usableCredentials = computed(() => props.credentials.filter((item) => item.is_enabled && item.credential_form === props.credentialForm));
const hostModels = computed(() => props.models
  .filter((item) => item.id !== null && item.is_enabled && item.capabilities.includes("CONVERSATION") && item.capabilities.includes("CONVERSATION_IMAGE_OUTPUT"))
  .map((item) => ({ id: item.id as number, public_name: item.public_name })));
const casesForApi = (api: ChannelApiDefinition) => availableDiagnosticCases(api, props.model.capabilities);
const visibleApis = computed(() => props.apis.filter((api) => casesForApi(api).length > 0));
const selectedApiCases = computed(() => visibleApis.value
  .map((api) => ({ api_id: api.id, case_ids: selectedPairs.value[api.id] ?? [] }))
  .filter((item) => item.case_ids.length > 0));
const hostCaseSelected = computed(() => selectedApiCases.value.some((item) => item.case_ids.includes("HOSTED_IMAGE_TOOL")));
const selection = () => ({
  entry_kind: "MODEL_ADVANCED" as const,
  model_id: props.model.id ?? undefined,
  provider_credential_id: credentialId.value ?? undefined,
  host_model_id: hostModelId.value ?? undefined,
  api_case_selections: selectedApiCases.value.map((item) => ({
    api_id: item.api_id,
    case_ids: [...item.case_ids],
  })),
});
const canPreview = computed(() => selectedApiCases.value.length > 0 && credentialId.value !== null && (!hostCaseSelected.value || hostModelId.value !== null));
const canStart = computed(() => canPreview.value && !previewLoading.value && !!preview.value && preview.value.max_requests > 0 && preview.value.items.some((item) => item.executable));

const toggleApi = (api: ChannelApiDefinition, checked: boolean) => {
  const cases = casesForApi(api);
  const defaults = cases.filter((item) => item.defaultSelected).map((item) => item.id);
  selectedPairs.value = {
    ...selectedPairs.value,
    [api.id]: checked ? (defaults.length ? defaults : cases.slice(0, 1).map((item) => item.id)) : [],
  };
};
const toggleCase = (apiId: ChannelApiId, caseId: string, checked: boolean) => {
  const current = selectedPairs.value[apiId] ?? [];
  selectedPairs.value = {
    ...selectedPairs.value,
    [apiId]: checked ? [...new Set([...current, caseId])] : current.filter((item) => item !== caseId),
  };
};
const reset = () => {
  phase.value = "config";
  selectedPairs.value = Object.fromEntries(visibleApis.value.map((api) => [
    api.id,
    casesForApi(api).filter((item) => item.defaultSelected).map((item) => item.id),
  ]));
  const credentials = usableCredentials.value;
  credentialId.value = credentials.length === 1 ? credentials[0].id : null;
  const hosts = hostModels.value;
  hostModelId.value = hosts.length === 1 ? hosts[0].id as number : null;
  preview.value = null;
  prepared.value = null;
  knownCostTotals.value = [];
  unknownCostCount.value = 0;
  previewError.value = null;
};

const refreshPreview = async () => {
  previewController?.abort();
  const generation = ++previewGeneration;
  preview.value = null;
  previewLoading.value = false;
  previewError.value = null;
  if (!props.open || phase.value !== "config" || !canPreview.value) return;
  const controller = new AbortController();
  previewController = controller;
  previewLoading.value = true;
  try {
    const result = await planModelDiagnostics(props.providerId, { ...selection(), intent: "PREVIEW" }, controller.signal);
    if (generation === previewGeneration) preview.value = result;
  } catch (error) {
    if (!controller.signal.aborted && generation === previewGeneration) previewError.value = error instanceof Error ? error.message : $t("common.unknownError");
  } finally {
    if (generation === previewGeneration) previewLoading.value = false;
  }
};

watch(() => props.open, (open) => { if (open) reset(); else previewController?.abort(); }, { immediate: true });
watch([() => props.open, selectedPairs, credentialId, hostModelId, phase], () => { void refreshPreview(); }, { deep: true, immediate: true });

const resultRows = computed(() => (prepared.value?.items ?? []).map((item) => {
  const id = diagnosticPlanItemId(item);
  const state = props.controller.itemStates.get(`${groupId.value}:${id}`);
  return { id, item, state, status: item.executable ? state?.status ?? "PENDING" : "NOT_APPLICABLE" };
}));
const groupedRows = computed(() => {
  const groups = new Map<string, typeof resultRows.value>();
  for (const row of resultRows.value) {
    const api = row.item.api.api_id;
    groups.set(api, [...(groups.get(api) ?? []), row]);
  }
  return [...groups].map(([api, rows]) => ({ api, rows }));
});
const previewGroups = computed(() => {
  const groups = new Map<string, ModelDiagnosticPlan["items"]>();
  for (const item of preview.value?.items ?? []) {
    const api = item.api.api_id;
    groups.set(api, [...(groups.get(api) ?? []), item]);
  }
  return [...groups].map(([api, items]) => ({ api, items }));
});
const exclusionLabel = (reason: string | undefined) => {
  if (!reason) return $t("providerEditPage.diagnostics.notApplicable");
  const key = `providerEditPage.diagnostics.exclusion.${reason}`;
  return $te(key) ? $t(key) : $t("providerEditPage.diagnostics.notApplicable");
};
const completedCount = computed(() => resultRows.value.filter((row) => !["PENDING", "RUNNING"].includes(row.status)).length);
const costSummary = computed(() => {
  const known = knownCostTotals.value.map((item) => formatDiagnosticPicos(item.amountPicos, item.currency)).join(" · ") || $t("common.notAvailable");
  return unknownCostCount.value ? `${known} · ${$t("providerEditPage.diagnostics.unknownCost", { count: unknownCostCount.value })}` : known;
});
const rowCost = (row: typeof resultRows.value[number]) => {
  const result = row.state?.result;
  if (!result) return $t("common.notAvailable");
  const known = result.known_costs.map((item) => formatDiagnosticPicos(item.amount_picos, item.currency)).join(" · ") || $t("common.notAvailable");
  return result.unknown_cost_request_count ? `${known} · ${$t("providerEditPage.diagnostics.unknownCost", { count: result.unknown_cost_request_count })}` : known;
};

const startRun = async (useDisplayedPreview: boolean) => {
  if (!canPreview.value || running.value || (useDisplayedPreview && !preview.value)) return;
  phase.value = "results";
  prepared.value = null;
  knownCostTotals.value = [];
  unknownCostCount.value = 0;
  previewError.value = null;
  running.value = true;
  try {
    const result = await props.controller.prepareAndStart(groupId.value, props.providerId, selection(), {
      preview: useDisplayedPreview ? preview.value ?? undefined : undefined,
      onPreview: (plan) => { preview.value = plan; },
      onPrepared: (plan) => { prepared.value = plan; },
    });
    knownCostTotals.value = result.summary.knownCostTotals;
    unknownCostCount.value = result.summary.unknownCostRequestCount;
  } catch (error) {
    if (!(error instanceof DOMException && error.name === "AbortError")) previewError.value = error instanceof Error ? error.message : $t("common.unknownError");
  } finally {
    running.value = false;
  }
};
const cancelRun = () => props.controller.cancel(groupId.value);
const confirmLeave = async (): Promise<boolean> => {
  if (running.value && !await confirm({ title: $t("providerEditPage.diagnostics.closeConfirmTitle"), description: $t("providerEditPage.diagnostics.closeConfirmDescription") })) return false;
  if (running.value) cancelRun();
  return true;
};
const requestClose = async () => {
  if (!await confirmLeave()) return;
  emit("update:open", false);
};
const handleOpenChange = (value: boolean) => { if (!value) void requestClose(); };
onBeforeUnmount(() => { previewController?.abort(); if (running.value) cancelRun(); });

defineExpose({ running, requestClose, confirmLeave });
</script>
