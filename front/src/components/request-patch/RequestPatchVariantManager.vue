<template>
  <section class="space-y-4 rounded-xl border border-gray-200 bg-white p-4 sm:p-5">
    <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <div class="min-w-0">
        <h2 class="text-base font-semibold text-gray-900">{{ title }}</h2>
        <p class="mt-1 text-sm leading-5 text-gray-500">
          {{ t("requestPatchVariant.description") }}
        </p>
      </div>
      <Button variant="outline" size="sm" class="w-full sm:w-auto" :disabled="isLoading" @click="refresh">
        <Loader2 v-if="isLoading" class="mr-1.5 h-4 w-4 animate-spin" />
        {{ t("common.refresh") }}
      </Button>
    </div>

    <div v-if="isLoading && contractGroups.length === 0" class="flex items-center justify-center py-12 text-sm text-gray-500">
      <Loader2 class="mr-2 h-5 w-5 animate-spin" />
      {{ t("requestPatchVariant.manager.loading") }}
    </div>
    <div v-else-if="loadError" role="alert" class="rounded-lg border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-700">
      {{ loadError }}
    </div>
    <div v-else class="space-y-5">
      <article v-for="group in contractGroups" :key="group.contract" class="overflow-hidden rounded-lg border border-gray-200">
        <header class="flex flex-col gap-3 border-b border-gray-100 bg-gray-50/70 px-3.5 py-3 sm:flex-row sm:items-center sm:justify-between sm:px-4">
          <div class="min-w-0">
            <div class="flex flex-wrap items-center gap-1.5">
              <Badge variant="outline" class="font-mono text-[10px]">
                {{ t(`requestPatchVariant.contracts.${group.contract}`) }}
              </Badge>
              <Badge :variant="group.supported ? 'secondary' : 'outline'" class="font-mono text-[10px]">
                {{ t(group.supported ? "requestPatchVariant.states.contractSupported" : "requestPatchVariant.states.contractDormant") }}
              </Badge>
            </div>
            <p v-if="!group.supported" class="mt-1 text-xs leading-5 text-amber-700">
              {{ t("requestPatchVariant.states.contractDormantDescription") }}
            </p>
          </div>
          <Button size="sm" class="w-full sm:w-auto" @click="openCreate(group.contract, group.hasBase)">
            <Plus class="mr-1.5 h-4 w-4" />
            {{ t(group.hasBase ? "requestPatchVariant.actions.addSuffix" : "requestPatchVariant.actions.addVariant") }}
          </Button>
        </header>

        <div class="space-y-3 p-3 sm:p-4">
          <div
            v-for="scope in group.scopes"
            :key="`${group.contract}:${scope.suffix ?? 'base'}`"
            class="rounded-lg border border-gray-200 p-3.5 sm:p-4"
          >
            <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
              <div class="min-w-0">
                <div class="flex flex-wrap items-center gap-1.5">
                  <Badge variant="outline" class="font-mono text-[10px]">
                    {{ scope.suffix ?? t("requestPatchVariant.states.base") }}
                  </Badge>
                  <Badge v-if="scope.ownVariant" :variant="scope.ownVariant.variant.is_enabled ? 'secondary' : 'outline'" class="font-mono text-[10px]">
                    {{ t(scope.ownVariant.variant.is_enabled ? "requestPatchVariant.states.enabled" : "requestPatchVariant.states.tombstone") }}
                  </Badge>
                  <Badge v-if="scope.evaluation" :variant="scope.evaluation.executable ? 'secondary' : 'outline'" class="font-mono text-[10px]">
                    {{ t(scope.evaluation.executable ? "requestPatchVariant.states.executable" : "requestPatchVariant.states.notExecutable") }}
                  </Badge>
                </div>
                <p v-if="scope.evaluation?.failure_reason" class="mt-1 text-xs leading-5 text-red-700">
                  {{ scope.evaluation.failure_reason }}
                </p>
                <p v-else-if="scope.suffix && scope.evaluation && !scope.evaluation.exposed_in_models" class="mt-1 text-xs leading-5 text-amber-700">
                  {{ t("requestPatchVariant.states.reservedNotExposed") }}
                </p>
              </div>
              <div class="flex w-full flex-col gap-2 sm:w-auto sm:flex-row sm:justify-end">
                <Button variant="outline" size="sm" @click="openEditor(group.contract, scope.suffix, scope.ownVariant)">
                  {{ scope.ownVariant ? t("common.edit") : t("requestPatchVariant.actions.addModelRule") }}
                </Button>
                <Button v-if="scope.ownVariant && !scope.ownVariant.variant.is_enabled" variant="outline" size="sm" :disabled="busyIds.has(scope.ownVariant.variant.id)" @click="reenableVariant(scope.ownVariant)">{{ t("requestPatchVariant.actions.reenable") }}</Button>
                <Button
                  v-if="scope.ownVariant"
                  variant="ghost"
                  size="sm"
                  class="text-red-600"
                  :disabled="busyIds.has(scope.ownVariant.variant.id)"
                  @click="deleteVariant(scope.ownVariant)"
                >
                  {{ t("requestPatchVariant.actions.deleteConfiguration") }}
                </Button>
              </div>
            </div>

            <div v-if="scope.evaluation" class="mt-4 grid gap-3 lg:grid-cols-2">
              <div class="space-y-2 rounded-md border border-gray-100 bg-gray-50/60 p-3">
                <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">
                  {{ t("requestPatchVariant.explain.layers") }}
                </p>
                <div v-for="layer in scope.evaluation.layers" :key="`${layer.origin}:${layer.variant_id ?? 0}`" class="rounded-md border border-gray-200 bg-white px-2.5 py-2">
                  <div class="flex flex-wrap items-center gap-1.5">
                    <Badge variant="outline" class="font-mono text-[10px]">{{ t(`requestPatchVariant.origins.${layer.origin}`) }}</Badge>
                    <Badge :variant="layer.enabled ? 'secondary' : 'outline'" class="font-mono text-[10px]">{{ t(layer.enabled ? "requestPatchVariant.states.enabled" : "requestPatchVariant.states.disabled") }}</Badge>
                    <Badge :variant="layer.applicability === 'APPLICABLE' ? 'secondary' : 'outline'" class="font-mono text-[10px]">{{ t(`requestPatchVariant.applicability.${layer.applicability}`) }}</Badge>
                    <Badge variant="outline" class="font-mono text-[10px]">{{ t(`requestPatchVariant.status.${layer.status}`) }}</Badge>
                  </div>
                  <p v-if="layer.reason" class="mt-1 text-xs leading-5 text-gray-600">{{ layer.reason }}</p>
                  <p v-for="violation in layer.applicability_violations" :key="`${violation.rule_id}:${violation.target}`" class="mt-1 break-all font-mono text-[11px] text-red-700">
                    {{ t(`requestPatchVariant.violations.${violation.rule_id}`, { target: violation.target }) }}
                  </p>
                </div>
              </div>

              <div class="space-y-2 rounded-md border border-gray-100 bg-gray-50/60 p-3">
                <div class="flex items-center justify-between gap-2">
                  <p class="text-[11px] font-medium uppercase tracking-wide text-gray-500">{{ t("requestPatchVariant.explain.effective") }}</p>
                  <Badge :variant="scope.evaluation.has_conflicts ? 'destructive' : 'outline'" class="font-mono text-[10px]">
                    {{ scope.evaluation.effective_rules.length }}
                  </Badge>
                </div>
                <p v-if="scope.evaluation.has_conflicts" class="text-xs leading-5 text-red-700">
                  {{ t("requestPatchVariant.explain.conflictDescription", { count: scope.evaluation.conflicts.length }) }}
                </p>
                <div v-for="rule in scope.evaluation.effective_rules" :key="`${rule.source_version_id}:${rule.source_rule_ordinal}`" class="rounded-md border border-gray-200 bg-white px-2.5 py-2">
                  <p class="break-all font-mono text-xs text-gray-900">{{ rule.placement }} · {{ rule.operation }} · {{ rule.target }}</p>
                  <p class="mt-1 break-all font-mono text-[11px] text-gray-500">{{ formatRequestPatchValueForDisplay(rule.value_json) }}</p>
                </div>
              </div>
            </div>
          </div>
        </div>
      </article>
    </div>
  </section>

  <RequestPatchVariantEditor
    v-model:open="isEditorOpen"
    :provider-id="providerId"
    :request-contract="editingContract"
    :model-id="modelId"
    :initial-suffix="editingSuffix"
    :variant="editingVariant"
    :require-suffix="editingRequiresSuffix"
    :can-inherit-rules="canInheritEditingRules"
    :on-save="saveEditingVariant"
  />

</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Loader2, Plus } from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { normalizeMutationError } from "@/composables/mutationErrors";
import * as requestPatchService from "@/services/requestPatch";
import { confirm, toastController } from "@/services/uiFeedback";
import type {
  ApiRequestContractId,
  ChannelType,
  RequestPatchEvaluation,
  RequestPatchVariantAggregate,
  RequestPatchVariantInput,
} from "@/services/types";
import { useChannelDefinitionStore } from "@/store/channelDefinitionStore";
import { currentAccountGeneration, onAccountScopeChange } from "@/services/accountScope";
import { normalizeError } from "@/utils/error";
import { buildRequestPatchVariantPayload, formatRequestPatchValueForDisplay, supportedPatchContracts, variantEditorStateFromAggregate } from "@/utils/requestPatch";
import RequestPatchVariantEditor from "./RequestPatchVariantEditor.vue";

const props = defineProps<{
  providerId: number;
  modelId?: number | null;
  channelType: ChannelType;
  title: string;
}>();

interface PatchScopeView {
  suffix: string | null;
  providerVariant: RequestPatchVariantAggregate | null;
  modelVariant: RequestPatchVariantAggregate | null;
  ownVariant: RequestPatchVariantAggregate | null;
  evaluation: RequestPatchEvaluation | null;
}

const { t } = useI18n();
const definitionStore = useChannelDefinitionStore();
const providerVariants = ref<RequestPatchVariantAggregate[]>([]);
const modelVariants = ref<RequestPatchVariantAggregate[]>([]);
const evaluations = ref(new Map<string, RequestPatchEvaluation>());
const isLoading = ref(false);
const loadError = ref<string | null>(null);
const isEditorOpen = ref(false);
const editingContract = ref<ApiRequestContractId>("RESPONSES");
const editingSuffix = ref<string | null>(null);
const editingVariant = ref<RequestPatchVariantAggregate | null>(null);
const editingRequiresSuffix = ref(false);
const busyIds = ref(new Set<number>());

const definition = computed(() => definitionStore.byType.get(props.channelType));
const supportedContracts = computed(() => new Set<ApiRequestContractId>(supportedPatchContracts(definition.value)));
let readSerial = 0;
let readController: AbortController | null = null;
let disposed = false;
const scopeIdentity = () => `${currentAccountGeneration()}:${props.providerId}:${props.modelId ?? ""}:${props.channelType}`;
const canInheritEditingRules = computed(() => {
  const source = findVariant(providerVariants.value, editingContract.value, editingSuffix.value);
  return Boolean(props.modelId && editingSuffix.value && source?.variant.is_enabled && source.rules.length);
});

function evaluationKey(contract: ApiRequestContractId, suffix: string | null) {
  return `${contract}:${suffix ?? ""}`;
}

function findVariant(
  variants: RequestPatchVariantAggregate[],
  contract: ApiRequestContractId,
  suffix: string | null,
) {
  return variants.find(
    (item) => item.variant.request_contract === contract && item.variant.current_suffix === suffix,
  ) ?? null;
}

const contractGroups = computed(() => {
  const contracts = new Set<ApiRequestContractId>(supportedContracts.value);
  for (const item of [...providerVariants.value, ...modelVariants.value]) {
    contracts.add(item.variant.request_contract);
  }
  return [...contracts].sort().map((contract) => {
    const suffixes = new Set<string | null>([null]);
    for (const item of [...providerVariants.value, ...modelVariants.value]) {
      if (item.variant.request_contract === contract) suffixes.add(item.variant.current_suffix);
    }
    const scopes: PatchScopeView[] = [...suffixes]
      .sort((left, right) => (left ?? "").localeCompare(right ?? ""))
      .map((suffix) => {
        const providerVariant = findVariant(providerVariants.value, contract, suffix);
        const modelVariant = findVariant(modelVariants.value, contract, suffix);
        return {
          suffix,
          providerVariant,
          modelVariant,
          ownVariant: props.modelId ? modelVariant : providerVariant,
          evaluation: evaluations.value.get(evaluationKey(contract, suffix)) ?? null,
        };
      });
    return {
      contract,
      supported: supportedContracts.value.has(contract),
      hasBase: scopes.some((scope) => scope.suffix === null && scope.ownVariant),
      scopes,
    };
  });
});

async function refresh() {
  const serial = ++readSerial, identity = scopeIdentity();
  const providerId = props.providerId, modelId = props.modelId;
  readController?.abort();
  const controller = new AbortController(); readController = controller;
  const current = () => !disposed && serial === readSerial && identity === scopeIdentity();
  isLoading.value = true; loadError.value = null;
  try {
    await definitionStore.fetchDefinitions();
    if (!current()) return;
    const [providerList, modelList] = await Promise.all([
      requestPatchService.listProviderRequestPatchVariants(providerId, controller.signal),
      modelId ? requestPatchService.listModelRequestPatchVariants(providerId, modelId, controller.signal) : Promise.resolve(null),
    ]);
    if (!current()) return;
    const providers = providerList.variants, models = modelList?.variants ?? [];
    const scopes = new Map<string, { contract: ApiRequestContractId; suffix: string | null }>();
    for (const contract of supportedContracts.value) scopes.set(evaluationKey(contract, null), { contract, suffix: null });
    for (const item of [...providers, ...models]) {
      const contract = item.variant.request_contract, suffix = item.variant.current_suffix;
      scopes.set(evaluationKey(contract, suffix), { contract, suffix });
    }
    const results = await Promise.all([...scopes.values()].map(async scope => {
      const response = modelId
        ? await requestPatchService.explainModelRequestPatchVariants(providerId, modelId, scope.contract, scope.suffix, controller.signal)
        : await requestPatchService.explainProviderRequestPatchVariants(providerId, scope.contract, scope.suffix, controller.signal);
      return [evaluationKey(scope.contract, scope.suffix), response.evaluation] as const;
    }));
    if (!current()) return;
    providerVariants.value = providers; modelVariants.value = models; evaluations.value = new Map(results);
  } catch (caught) {
    if (current()) loadError.value = normalizeError(caught, t("common.unknownError")).message;
  } finally {
    if (current()) { isLoading.value = false; readController = null; }
  }
}

function openCreate(contract: ApiRequestContractId, requireSuffix: boolean) {
  editingContract.value = contract;
  editingSuffix.value = null;
  editingVariant.value = null;
  editingRequiresSuffix.value = requireSuffix;
  isEditorOpen.value = true;
}

function openEditor(
  contract: ApiRequestContractId,
  suffix: string | null,
  variant: RequestPatchVariantAggregate | null,
) {
  editingContract.value = contract;
  editingSuffix.value = suffix;
  editingVariant.value = variant;
  editingRequiresSuffix.value = false;
  isEditorOpen.value = true;
}

async function commit(action: () => Promise<unknown>, successKey: string, identity: string) {
  try {
    await action();
    if (disposed || identity !== scopeIdentity()) return false;
    toastController.success(t(successKey));
  } catch (caught) {
    if (disposed || identity !== scopeIdentity()) return false;
    const error = normalizeMutationError(caught);
    if (!error.committedRuntimeFailure) throw caught;
    toastController.warn(t("requestPatchVariant.alert.committedTitle"), t("requestPatchVariant.alert.committedDescription"));
  }
  await refresh();
  return !disposed && identity === scopeIdentity();
}

async function saveEditingVariant(payload: RequestPatchVariantInput) {
  const providerId = props.providerId, modelId = props.modelId, variantId = editingVariant.value?.variant.id;
  const identity = scopeIdentity();
  return commit(() => modelId
    ? variantId ? requestPatchService.replaceModelRequestPatchVariant(providerId, modelId, variantId, payload) : requestPatchService.createModelRequestPatchVariant(providerId, modelId, payload)
    : variantId ? requestPatchService.replaceProviderRequestPatchVariant(providerId, variantId, payload) : requestPatchService.createProviderRequestPatchVariant(providerId, payload),
    variantId ? "requestPatchVariant.alert.updated" : "requestPatchVariant.alert.created", identity);
}

async function reenableVariant(aggregate: RequestPatchVariantAggregate) {
  const id = aggregate.variant.id;
  if (busyIds.value.has(id)) return;
  const source = findVariant(providerVariants.value, aggregate.variant.request_contract, aggregate.variant.current_suffix);
  const state = variantEditorStateFromAggregate(aggregate); state.enabled = true;
  const built = buildRequestPatchVariantPayload(state, Boolean(source?.variant.is_enabled && source.rules.length));
  if (!built.payload || built.error) { toastController.error(t(`requestPatchVariant.errors.${built.error ?? "invalid"}`)); return; }
  busyIds.value = new Set(busyIds.value).add(id);
  const identity = scopeIdentity(), providerId = props.providerId, modelId = props.modelId, payload = built.payload;
  try {
    await commit(() => modelId
      ? requestPatchService.replaceModelRequestPatchVariant(providerId, modelId, id, payload)
      : requestPatchService.replaceProviderRequestPatchVariant(providerId, id, payload), "requestPatchVariant.alert.reenabled", identity);
  } catch (caught) {
    if (identity === scopeIdentity()) toastController.error(normalizeMutationError(caught, t("common.unknownError")).message);
  } finally {
    if (identity === scopeIdentity()) { const next = new Set(busyIds.value); next.delete(id); busyIds.value = next; }
  }
}

async function deleteVariant(aggregate: RequestPatchVariantAggregate) {
  const id = aggregate.variant.id;
  if (busyIds.value.has(id)) return;
  busyIds.value = new Set(busyIds.value).add(id);
  const identity = scopeIdentity(), providerId = props.providerId, modelId = props.modelId;
  try {
    if (!await confirm({ title: t("requestPatchVariant.actions.deleteConfiguration"), description: t(modelId ? "requestPatchVariant.deleteModelDescription" : "requestPatchVariant.deleteDescription"), confirmText: t("common.delete") })) return;
    if (disposed || identity !== scopeIdentity()) return;
    await commit(() => modelId
      ? requestPatchService.deleteModelRequestPatchVariant(providerId, modelId, id)
      : requestPatchService.deleteProviderRequestPatchVariant(providerId, id), "requestPatchVariant.alert.deleted", identity);
  } catch (caught) {
    if (identity === scopeIdentity()) toastController.error(normalizeMutationError(caught, t("common.unknownError")).message);
  } finally {
    if (identity === scopeIdentity()) { const next = new Set(busyIds.value); next.delete(id); busyIds.value = next; }
  }
}

function resetScope() {
  ++readSerial; readController?.abort(); readController = null;
  isEditorOpen.value = false; editingVariant.value = null; busyIds.value = new Set();
  providerVariants.value = []; modelVariants.value = []; evaluations.value = new Map();
  isLoading.value = false; loadError.value = null;
}
const unsubscribe = onAccountScopeChange(resetScope);
onBeforeUnmount(() => { disposed = true; resetScope(); unsubscribe(); });

watch(
  () => [props.providerId, props.modelId, props.channelType],
  () => { resetScope(); void refresh(); },
);
onMounted(() => void refresh());
</script>
