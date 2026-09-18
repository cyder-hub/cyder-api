<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import { useMediaQuery } from "@vueuse/core";
import {
  AlertTriangle,
  CheckCircle2,
  CircleSlash2,
  Loader2,
  RefreshCcw,
} from "lucide-vue-next";

import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@/components/ui/collapsible";
import {
  Drawer,
  DrawerContent,
  DrawerDescription,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import { Label } from "@/components/ui/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { useAppI18n } from "@/i18n";
import type { AppI18nKey } from "@/i18n/typed";
import type {
  ApiKeyItem,
  AvailabilityCellConclusion,
  AvailabilityStageStatus,
  LogicalModelAvailabilityData,
} from "@/services/types";
import { formatTimestamp } from "@/utils/datetime";
import {
  AVAILABILITY_STAGE_LABELS,
  availabilityReasonPresentation,
  type AvailabilityTone,
} from "../composables/logicalAvailabilityPresentation";

const props = defineProps<{
  open: boolean;
  apiKeyId: number | null;
  apiKeys: ApiKeyItem[];
  apiKeysLoading: boolean;
  data: LogicalModelAvailabilityData | null;
  loading: boolean;
  stale: boolean;
  error: string | null;
}>();

const emit = defineEmits<{
  close: [];
  retry: [];
  selectApiKey: [apiKeyId: number | null];
}>();

const { t, locale } = useAppI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");
const selectedPublicName = ref("");
let focusFrame: number | null = null;

const selectedFamily = computed(() =>
  props.data?.public_names.find(
    (family) => family.public_name === selectedPublicName.value,
  ) ?? null,
);

const statusLabelKeys: Record<AvailabilityStageStatus, AppI18nKey> = {
  PASSED: "logicalModelPage.availability.status.PASSED",
  BLOCKED: "logicalModelPage.availability.status.BLOCKED",
  NOT_EVALUATED: "logicalModelPage.availability.status.NOT_EVALUATED",
  NOT_APPLICABLE: "logicalModelPage.availability.status.NOT_APPLICABLE",
};

const conclusionLabelKeys: Record<AvailabilityCellConclusion, AppI18nKey> = {
  EXECUTABLE: "logicalModelPage.availability.conclusion.EXECUTABLE",
  BLOCKED: "logicalModelPage.availability.conclusion.BLOCKED",
  NOT_APPLICABLE: "logicalModelPage.availability.conclusion.NOT_APPLICABLE",
};

watch(
  () => props.data?.public_names,
  (families) => {
    if (!families?.length) {
      selectedPublicName.value = "";
      return;
    }
    if (!families.some((family) => family.public_name === selectedPublicName.value)) {
      selectedPublicName.value = families[0].public_name;
    }
  },
  { immediate: true },
);

watch(
  () => props.open,
  async (open) => {
    if (focusFrame !== null) cancelAnimationFrame(focusFrame);
    focusFrame = null;
    if (!open) return;
    await nextTick();
    focusFrame = requestAnimationFrame(() => {
      document.getElementById("logical-availability-close")?.focus();
      focusFrame = null;
    });
  },
  { immediate: true },
);

onBeforeUnmount(() => {
  if (focusFrame !== null) cancelAnimationFrame(focusFrame);
});

function chooseApiKey(value: unknown): void {
  if (value === "NONE") {
    emit("selectApiKey", null);
    return;
  }
  const parsed = Number(value);
  if (Number.isSafeInteger(parsed) && parsed > 0) emit("selectApiKey", parsed);
}

function reasonLabel(reasonCode: string): string {
  const presentation = availabilityReasonPresentation(reasonCode);
  const label = t(presentation.labelKey);
  return presentation.known ? label : `${label} (${reasonCode})`;
}

function channelTypeLabel(channelType: string): string {
  return t(`providerEditPage.channel.types.${channelType}` as AppI18nKey);
}

function channelApiLabel(apiId: string): string {
  return t(`providerEditPage.channel.apis.${apiId}` as AppI18nKey);
}

function toneClass(tone: AvailabilityTone): string {
  return {
    positive: "border-emerald-200 bg-emerald-50 text-emerald-700",
    negative: "border-red-200 bg-red-50 text-red-700",
    warning: "border-amber-200 bg-amber-50 text-amber-700",
    neutral: "border-gray-200 bg-gray-50 text-gray-600",
  }[tone];
}

function conclusionClass(conclusion: AvailabilityCellConclusion): string {
  if (conclusion === "EXECUTABLE") {
    return "border-emerald-200 bg-emerald-50 text-emerald-700";
  }
  if (conclusion === "BLOCKED") return "border-red-200 bg-red-50 text-red-700";
  return "border-gray-200 bg-gray-50 text-gray-600";
}

function availabilityValue(value: boolean | null): string {
  if (value === null) return t("logicalModelPage.availability.values.notEvaluated");
  return value
    ? t("logicalModelPage.availability.values.available")
    : t("logicalModelPage.availability.values.unavailable");
}

function availabilityValueClass(value: boolean | null): string {
  if (value === null) return "text-gray-500";
  return value ? "text-emerald-700" : "text-red-700";
}
</script>

<template>
  <Drawer
    :open="open"
    :direction="isDesktop ? 'right' : 'bottom'"
    @update:open="(value) => !value && emit('close')"
  >
    <DrawerContent
      class="flex max-h-[92dvh] flex-col overflow-hidden border-gray-200 bg-white p-0 outline-none data-[vaul-drawer-direction=right]:h-full data-[vaul-drawer-direction=right]:max-h-full data-[vaul-drawer-direction=right]:w-[96vw] data-[vaul-drawer-direction=right]:max-w-3xl data-[vaul-drawer-direction=right]:rounded-none"
      aria-describedby="logical-availability-description"
    >
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 text-left sm:px-6">
        <div class="flex items-start justify-between gap-3">
          <div class="min-w-0">
            <DrawerTitle class="text-lg font-semibold text-gray-900">
              {{ t("logicalModelPage.availability.title") }}
            </DrawerTitle>
            <DrawerDescription id="logical-availability-description" class="mt-1 text-sm leading-5 text-gray-500">
              {{ t("logicalModelPage.availability.description") }}
            </DrawerDescription>
          </div>
          <Badge v-if="data" variant="outline" class="shrink-0 font-mono text-[11px]">
            {{ data.logical_model.name }}
          </Badge>
        </div>
      </DrawerHeader>

      <div class="min-h-0 flex-1 overflow-y-auto px-4 py-4 sm:px-6" :aria-busy="loading">
        <div v-if="loading && !data" class="flex min-h-56 items-center justify-center text-sm text-gray-500" role="status" aria-live="polite">
          <Loader2 class="mr-2 h-5 w-5 animate-spin" />
          {{ t("logicalModelPage.availability.loading") }}
        </div>

        <div v-else-if="error && !data" class="rounded-lg border border-red-200 bg-red-50 p-4 text-sm text-red-700" role="alert">
          <p>{{ t("logicalModelPage.availability.loadFailed") }}</p>
          <p class="mt-1 break-words text-xs">{{ error }}</p>
          <Button variant="outline" size="sm" class="mt-3" @click="emit('retry')">
            <RefreshCcw class="mr-1.5 h-4 w-4" />{{ t("common.retry") }}
          </Button>
        </div>

        <div v-else-if="data" class="space-y-4">
          <div v-if="stale" class="flex items-center rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-700" role="status" aria-live="polite">
            <Loader2 class="mr-2 h-4 w-4 animate-spin" />
            {{ t("logicalModelPage.availability.refreshing") }}
          </div>
          <div v-if="error" class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-xs text-red-700" role="alert">
            {{ t("logicalModelPage.availability.staleError") }} {{ error }}
          </div>

          <section class="rounded-xl border border-gray-200 p-4">
            <div class="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
              <div class="min-w-0">
                <h3 class="truncate font-mono text-sm font-semibold text-gray-900">{{ data.logical_model.name }}</h3>
                <p class="mt-1 text-xs text-gray-500">
                  {{ t(`modelKinds.${data.logical_model.model_kind}`) }} ·
                  {{ data.logical_model.is_enabled ? t("common.enabled") : t("common.disabled") }} ·
                  {{ t("logicalModelPage.availability.evaluatedAt", { value: formatTimestamp(data.evaluated_at, locale) }) }}
                </p>
              </div>
              <div class="w-full space-y-1.5 sm:w-72">
                <Label for="availability-api-key" class="text-xs text-gray-600">
                  {{ t("logicalModelPage.availability.apiKeySelector") }}
                </Label>
                <Select
                  :model-value="apiKeyId === null ? 'NONE' : String(apiKeyId)"
                  :disabled="apiKeysLoading"
                  @update:model-value="chooseApiKey"
                >
                  <SelectTrigger id="availability-api-key" class="w-full" :aria-label="t('logicalModelPage.availability.apiKeySelector')">
                    <SelectValue :placeholder="t('logicalModelPage.availability.noApiKey')" />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="NONE">{{ t("logicalModelPage.availability.noApiKey") }}</SelectItem>
                    <SelectItem v-for="apiKey in apiKeys" :key="apiKey.id" :value="String(apiKey.id)">
                      {{ apiKey.name }} · {{ apiKey.key_prefix }}••••{{ apiKey.key_last4 }}
                    </SelectItem>
                  </SelectContent>
                </Select>
              </div>
            </div>
          </section>

          <section class="grid grid-cols-1 gap-3 lg:grid-cols-2">
            <div class="rounded-xl border border-gray-200 p-4">
              <h3 class="text-sm font-semibold text-gray-900">{{ t("logicalModelPage.availability.targetTitle") }}</h3>
              <dl class="mt-3 space-y-2 text-xs">
                <div class="flex justify-between gap-4"><dt class="text-gray-500">{{ t("logicalModelPage.availability.provider") }}</dt><dd class="text-right text-gray-800">{{ data.target.provider?.name || t("common.notAvailable") }}</dd></div>
                <div class="flex justify-between gap-4"><dt class="text-gray-500">{{ t("logicalModelPage.availability.model") }}</dt><dd class="text-right text-gray-800">{{ data.target.model?.public_name || t("common.notAvailable") }}</dd></div>
                <div class="flex justify-between gap-4"><dt class="text-gray-500">{{ t("logicalModelPage.availability.targetState") }}</dt><dd class="text-right text-gray-800">{{ data.target.provider?.is_enabled && data.target.model?.is_enabled ? t("common.enabled") : t("common.disabled") }}</dd></div>
                <div class="flex justify-between gap-4"><dt class="text-gray-500">{{ t("logicalModelPage.availability.directAccess") }}</dt><dd class="text-right text-gray-800">{{ data.target.model?.direct_access_enabled ? t("common.enabled") : t("common.disabled") }}</dd></div>
              </dl>
            </div>

            <div class="rounded-xl border border-gray-200 p-4">
              <h3 class="text-sm font-semibold text-gray-900">{{ t("logicalModelPage.availability.apiKeyTitle") }}</h3>
              <p v-if="!data.api_key" class="mt-3 text-xs leading-5 text-gray-500">{{ t("logicalModelPage.availability.apiKeyNotEvaluated") }}</p>
              <dl v-else class="mt-3 space-y-2 text-xs">
                <div class="flex justify-between gap-4"><dt class="text-gray-500">{{ t("logicalModelPage.availability.apiKey") }}</dt><dd class="text-right text-gray-800">{{ data.api_key.name }}</dd></div>
                <div class="flex justify-between gap-4"><dt class="text-gray-500">{{ t("logicalModelPage.availability.keyState") }}</dt><dd class="font-mono text-right text-gray-800">{{ data.api_key.state }}</dd></div>
                <div class="flex justify-between gap-4"><dt class="text-gray-500">{{ t("logicalModelPage.availability.aclDecision") }}</dt><dd class="font-mono text-right text-gray-800">{{ data.api_key.acl.effect }} · {{ data.api_key.acl.origin }}</dd></div>
                <div class="flex justify-between gap-4"><dt class="text-gray-500">{{ t("logicalModelPage.availability.matchedRule") }}</dt><dd class="text-right text-gray-800">{{ data.api_key.acl.matched_rule?.scope || t("common.notAvailable") }}</dd></div>
              </dl>
            </div>
          </section>

          <section class="rounded-xl border border-gray-200 p-4">
            <div class="flex flex-col gap-3 sm:flex-row sm:items-end sm:justify-between">
              <div>
                <h3 class="text-sm font-semibold text-gray-900">{{ t("logicalModelPage.availability.familyTitle") }}</h3>
                <p class="mt-1 text-xs text-gray-500">{{ t("logicalModelPage.availability.familyDescription") }}</p>
              </div>
              <div v-if="data.public_names.length" class="w-full space-y-1.5 sm:w-72">
                <Label for="availability-public-name" class="text-xs text-gray-600">{{ t("logicalModelPage.availability.publicName") }}</Label>
                <Select v-model="selectedPublicName">
                  <SelectTrigger id="availability-public-name" class="w-full font-mono" :aria-label="t('logicalModelPage.availability.publicName')">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem v-for="family in data.public_names" :key="family.public_name" :value="family.public_name" class="font-mono">
                      {{ family.public_name }}
                    </SelectItem>
                  </SelectContent>
                </Select>
              </div>
            </div>

            <div v-if="!selectedFamily" class="mt-4 rounded-lg bg-gray-50 p-4 text-sm text-gray-500">
              {{ t("logicalModelPage.availability.empty") }}
            </div>

            <div v-else class="mt-4 space-y-3">
              <div class="rounded-lg bg-gray-50 px-3 py-2 text-xs text-gray-600">
                <span class="font-mono font-medium text-gray-900">{{ selectedFamily.public_name }}</span>
                · {{ selectedFamily.suffix ?? t("logicalModelPage.availability.baseName") }}
                · {{ t("logicalModelPage.availability.cellCount", { count: selectedFamily.cells.length }) }}
              </div>

              <article v-for="cell in selectedFamily.cells" :key="`${cell.key.downstream_protocol}:${cell.key.operation}`" class="rounded-xl border border-gray-200 p-4">
                <div class="flex flex-wrap items-start justify-between gap-2">
                  <div>
                    <h4 class="font-mono text-sm font-semibold text-gray-900">{{ cell.key.downstream_protocol }} · {{ cell.key.operation }}</h4>
                    <p v-if="cell.primary_blocker" class="mt-1 text-xs text-red-700">
                      {{ t("logicalModelPage.availability.primaryBlocker") }}:
                      {{ reasonLabel(cell.primary_blocker.reason_code) }}
                    </p>
                    <p v-else class="mt-1 text-xs text-emerald-700">{{ t("logicalModelPage.availability.noBlocker") }}</p>
                  </div>
                  <Badge variant="outline" :class="conclusionClass(cell.conclusion)">
                    {{ t(conclusionLabelKeys[cell.conclusion]) }}
                  </Badge>
                </div>

                <dl class="mt-3 grid grid-cols-2 gap-x-4 gap-y-2 rounded-lg bg-gray-50 p-3 text-xs sm:grid-cols-4">
                  <div><dt class="text-gray-500">{{ t("logicalModelPage.availability.flags.plan") }}</dt><dd class="mt-1 font-medium" :class="availabilityValueClass(cell.plan_executable)">{{ availabilityValue(cell.plan_executable) }}</dd></div>
                  <div><dt class="text-gray-500">{{ t("logicalModelPage.availability.flags.directory") }}</dt><dd class="mt-1 font-medium" :class="availabilityValueClass(cell.directory_visible)">{{ availabilityValue(cell.directory_visible) }}</dd></div>
                  <div><dt class="text-gray-500">{{ t("logicalModelPage.availability.flags.request") }}</dt><dd class="mt-1 font-medium" :class="availabilityValueClass(cell.request_usable)">{{ availabilityValue(cell.request_usable) }}</dd></div>
                  <div><dt class="text-gray-500">{{ t("logicalModelPage.availability.flags.requestDirectory") }}</dt><dd class="mt-1 font-medium" :class="availabilityValueClass(cell.request_directory_visible)">{{ availabilityValue(cell.request_directory_visible) }}</dd></div>
                </dl>

                <div v-if="cell.candidate_apis.length" class="mt-3">
                  <p class="text-xs text-gray-500">{{ t("logicalModelPage.availability.candidateApis") }}</p>
                  <div class="mt-1.5 flex flex-wrap gap-1.5">
                    <Badge v-for="api in cell.candidate_apis" :key="`${api.identity.channel_type}:${api.identity.api_id}`" variant="secondary" class="font-mono text-[11px]">
                      {{ channelTypeLabel(api.identity.channel_type) }} · {{ channelApiLabel(api.identity.api_id) }}
                    </Badge>
                  </div>
                </div>

                <Collapsible class="mt-3 border-t border-gray-100 pt-3">
                  <CollapsibleTrigger class="text-xs font-medium text-gray-700">
                    {{ t("logicalModelPage.availability.trace") }}
                  </CollapsibleTrigger>
                  <CollapsibleContent>
                    <ol class="mt-3 space-y-2" :aria-label="t('logicalModelPage.availability.trace')">
                      <li v-for="decision in cell.trace" :key="decision.stage" class="grid grid-cols-[1.25rem_minmax(0,1fr)] gap-2 text-xs">
                        <CheckCircle2 v-if="decision.status === 'PASSED'" class="mt-0.5 h-4 w-4 text-emerald-600" />
                        <AlertTriangle v-else-if="decision.status === 'BLOCKED'" class="mt-0.5 h-4 w-4 text-red-600" />
                        <CircleSlash2 v-else class="mt-0.5 h-4 w-4 text-gray-400" />
                        <div>
                          <div class="flex flex-wrap items-center gap-1.5">
                            <span class="font-medium text-gray-800">{{ t(AVAILABILITY_STAGE_LABELS[decision.stage]) }}</span>
                            <span class="rounded border px-1.5 py-0.5 font-mono text-[10px]" :class="toneClass(availabilityReasonPresentation(decision.reason_code).tone)">
                              {{ t(statusLabelKeys[decision.status]) }}
                            </span>
                          </div>
                          <p class="mt-0.5 text-gray-500">{{ reasonLabel(decision.reason_code) }}</p>
                        </div>
                      </li>
                    </ol>
                  </CollapsibleContent>
                </Collapsible>
              </article>
            </div>
          </section>
        </div>
      </div>

      <DrawerFooter class="border-t border-gray-100 px-4 py-3 sm:px-6">
        <Button id="logical-availability-close" variant="outline" @click="emit('close')">{{ t("common.close") }}</Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>
