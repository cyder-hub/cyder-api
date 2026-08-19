<template>
  <Drawer
    :open="open"
    :direction="isDesktop ? 'right' : 'bottom'"
    @update:open="handleOpenChange"
  >
    <DrawerContent
      class="flex max-h-[calc(100dvh-0.5rem)] flex-col p-0 outline-none data-[vaul-drawer-direction=bottom]:max-h-[calc(100dvh-0.5rem)] data-[vaul-drawer-direction=right]:h-full"
    >
      <DrawerHeader class="border-b border-gray-100 px-4 py-4 text-left sm:px-6">
        <div class="flex items-start justify-between gap-3">
          <div class="min-w-0">
            <DrawerTitle class="text-base font-semibold text-gray-900 sm:text-lg">
              {{ t("recordPage.detail.title") }}
            </DrawerTitle>
            <p v-if="requestId" class="mt-1 truncate font-mono text-[11px] text-gray-500">
              {{ requestId }}
            </p>
          </div>
          <Badge v-if="record" :variant="getStatusBadgeVariant(record.outcome.status)">
            {{ record.outcome.status }}
          </Badge>
        </div>
      </DrawerHeader>

      <div class="min-h-0 flex-1 overflow-y-auto">
        <div v-if="loading" class="flex min-h-72 items-center justify-center px-4 py-16">
          <Loader2 class="mr-2 h-5 w-5 animate-spin text-gray-400" />
          <span class="text-sm text-gray-500">{{ t("recordPage.detail.loading") }}</span>
        </div>

        <div
          v-else-if="error"
          class="flex min-h-72 flex-col items-center justify-center px-6 py-16 text-center"
        >
          <CircleAlert class="h-7 w-7 text-red-500" />
          <h3 class="mt-3 text-sm font-semibold text-gray-900">
            {{ t("recordPage.detail.errorTitle") }}
          </h3>
          <p class="mt-1 max-w-lg text-xs leading-5 text-gray-500">{{ error }}</p>
          <Button class="mt-4" variant="outline" @click="$emit('retry')">
            <RotateCcw class="mr-2 h-4 w-4" />
            {{ t("common.retry") }}
          </Button>
        </div>

        <div v-else-if="record" class="divide-y divide-gray-100">
          <OverviewSection
            :title="t('recordPage.detail.sections.identity')"
            :fields="identityFields"
            @copy="copyValue"
          />
          <OverviewSection
            :title="t('recordPage.detail.sections.request')"
            :fields="requestFields"
            @copy="copyValue"
          />
          <OverviewSection
            :title="t('recordPage.detail.sections.target')"
            :fields="targetFields"
            :empty-reason="targetFields ? undefined : targetMissingReason"
            @copy="copyValue"
          />
          <OverviewSection
            :title="t('recordPage.detail.sections.upstream')"
            :fields="upstreamFields"
            :empty-reason="upstreamFields ? undefined : upstreamMissingReason"
            @copy="copyValue"
          />
          <OverviewSection
            :title="t('recordPage.detail.sections.outcome')"
            :fields="outcomeFields"
            :tone="record.outcome.status === 'ERROR' ? 'error' : 'default'"
            @copy="copyValue"
          />
          <OverviewSection
            :title="t('recordPage.detail.sections.timing')"
            :fields="timingFields"
            @copy="copyValue"
          />
          <OverviewSection
            :title="t('recordPage.detail.sections.usage')"
            :fields="usageFields"
            :empty-reason="usageFields ? undefined : t('recordPage.value.unavailable')"
            @copy="copyValue"
          />
          <OverviewSection
            :title="t('recordPage.detail.sections.cost')"
            :fields="costFields"
            :empty-reason="costFields ? undefined : t('recordPage.value.unavailable')"
            @copy="copyValue"
          />
        </div>

        <div v-else class="px-6 py-16 text-center text-sm text-gray-500">
          {{ t("recordPage.detail.noRecord") }}
        </div>
      </div>

      <DrawerFooter class="border-t border-gray-100 px-4 py-3 sm:flex-row sm:justify-end sm:px-6">
        <Button variant="secondary" class="w-full sm:w-auto" @click="requestClose">
          {{ t("common.close") }}
        </Button>
      </DrawerFooter>
    </DrawerContent>
  </Drawer>
</template>

<script setup lang="ts">
import { computed, defineComponent, h, watch, type PropType } from "vue";
import { useI18n } from "vue-i18n";
import { useMediaQuery } from "@vueuse/core";
import { CircleAlert, Copy, Loader2, RotateCcw } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Drawer,
  DrawerContent,
  DrawerFooter,
  DrawerHeader,
  DrawerTitle,
} from "@/components/ui/drawer";
import type {
  ExecutionStage,
  RequestRecordDetail,
  UrlMetadata,
} from "@/services/types";
import { toastController } from "@/services/uiFeedback";
import { copyText } from "@/utils/clipboard";
import {
  formatDate,
  formatMilliseconds,
  formatPrice,
  getStatusBadgeVariant,
} from "../composables/recordFormat";
import { createRecordDrawerCloseGate } from "../composables/recordDrawer";

interface DetailField {
  label: string;
  value: string | number;
  mono?: boolean;
  copy?: string;
}

const props = defineProps<{
  open: boolean;
  requestId: string;
  loading: boolean;
  error: string | null;
  record: RequestRecordDetail | null;
}>();

const emit = defineEmits<{
  close: [];
  retry: [];
}>();

const { t } = useI18n();
const isDesktop = useMediaQuery("(min-width: 768px)");
const unavailable = () => t("recordPage.value.unavailable");
const value = (input: string | number | null | undefined) =>
  input == null || input === "" ? unavailable() : input;
const maskedKey = (prefix: string, last4: string) => `${prefix}••••${last4}`;
const urlValue = (url: UrlMetadata | null) => {
  if (!url) return unavailable();
  return url.truncated
    ? `${url.value} · ${t("recordPage.value.truncated", { bytes: url.original_bytes })}`
    : url.value;
};

const stages: ExecutionStage[] = [
  "receive",
  "authentication",
  "parse",
  "capability",
  "patch",
  "transform",
  "materialize",
  "governance",
  "connect",
  "upstream_response",
  "downstream_send",
];
const reached = (required: ExecutionStage) => {
  const terminal = props.record?.outcome.terminal_stage;
  return terminal != null && stages.indexOf(terminal) >= stages.indexOf(required);
};
const missingReason = (required: ExecutionStage) => {
  const record = props.record;
  if (record?.request.operation === "MODELS_LIST") {
    return t("recordPage.value.notApplicableOperation");
  }
  return reached(required)
    ? t("recordPage.value.notObserved")
    : t("recordPage.value.notFormedAtStage", {
        stage: record?.outcome.terminal_stage || "receive",
      });
};
const stageValue = (input: number | null, required: ExecutionStage) =>
  input == null ? missingReason(required) : formatMilliseconds(input);

const identityFields = computed<DetailField[]>(() => {
  const record = props.record;
  if (!record) return [];
  return [
    {
      label: t("recordPage.detail.fields.requestId"),
      value: record.identity.request_id,
      copy: record.identity.request_id,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.clientRequestId"),
      value: value(record.identity.client_request_id),
      copy: record.identity.client_request_id || undefined,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.apiKey"),
      value: `${record.identity.api_key.name} · #${record.identity.api_key.id}`,
    },
    {
      label: t("recordPage.detail.fields.apiKeyMask"),
      value: maskedKey(
        record.identity.api_key.key_prefix,
        record.identity.api_key.key_last4,
      ),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.clientIp"),
      value: value(record.identity.client_ip),
      mono: true,
    },
  ];
});

const requestFields = computed<DetailField[]>(() => {
  const record = props.record;
  if (!record) return [];
  const url = record.request.downstream_request_url;
  return [
    { label: t("recordPage.detail.fields.operation"), value: record.request.operation, mono: true },
    {
      label: t("recordPage.detail.fields.downstreamProtocol"),
      value: record.request.downstream_protocol,
      mono: true,
    },
    { label: t("recordPage.detail.fields.streamMode"), value: record.request.stream_mode, mono: true },
    { label: t("recordPage.detail.fields.method"), value: record.request.downstream_method, mono: true },
    {
      label: t("recordPage.detail.fields.requestUrl"),
      value: urlValue(url),
      copy: url?.value,
      mono: true,
    },
    { label: t("recordPage.detail.fields.requestedModel"), value: value(record.request.requested_model_name) },
    { label: t("recordPage.detail.fields.baseModel"), value: value(record.request.base_requested_model_name) },
    { label: t("recordPage.detail.fields.patchSuffix"), value: value(record.request.resolved_patch_suffix), mono: true },
  ];
});

const targetFields = computed<DetailField[] | null>(() => {
  const target = props.record?.target;
  if (!target) return null;
  const source = target.source;
  return [
    { label: t("recordPage.detail.fields.provider"), value: `${target.provider.name} · #${target.provider.id}` },
    { label: t("recordPage.detail.fields.providerKey"), value: target.provider.provider_key, mono: true },
    { label: t("recordPage.detail.fields.model"), value: `${target.model.name} · #${target.model.id}` },
    { label: t("recordPage.detail.fields.realModel"), value: target.model.real_model_name, mono: true },
    { label: t("recordPage.detail.fields.modelKind"), value: target.model.model_kind, mono: true },
    { label: t("recordPage.detail.fields.source"), value: source ? `#${source.id} · ${source.profile_type}` : unavailable(), mono: true },
    { label: t("recordPage.detail.fields.upstreamProtocol"), value: source?.upstream_protocol || unavailable(), mono: true },
    { label: t("recordPage.detail.fields.selectionReason"), value: value(source?.selection_reason), mono: true },
    {
      label: t("recordPage.detail.fields.sourceUrl"),
      value: urlValue(source?.base_url || null),
      copy: source?.base_url?.value,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.providerKeyId"),
      value: source?.provider_key ? `#${source.provider_key.id}` : unavailable(),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.providerKeyMask"),
      value: source?.provider_key
        ? maskedKey(source.provider_key.key_prefix, source.provider_key.key_last4)
        : unavailable(),
      mono: true,
    },
  ];
});
const targetMissingReason = computed(() => missingReason("materialize"));

const upstreamFields = computed<DetailField[] | null>(() => {
  const upstream = props.record?.upstream;
  if (!upstream) return null;
  return [
    { label: t("recordPage.detail.fields.method"), value: value(upstream.upstream_method), mono: true },
    {
      label: t("recordPage.detail.fields.requestUrl"),
      value: urlValue(upstream.upstream_request_url),
      copy: upstream.upstream_request_url?.value,
      mono: true,
    },
    { label: t("recordPage.detail.fields.httpStatus"), value: value(upstream.upstream_http_status), mono: true },
  ];
});
const upstreamMissingReason = computed(() => missingReason("connect"));

const outcomeFields = computed<DetailField[]>(() => {
  const outcome = props.record?.outcome;
  if (!outcome) return [];
  return [
    { label: t("recordPage.detail.fields.status"), value: outcome.status, mono: true },
    { label: t("recordPage.detail.fields.terminalStage"), value: outcome.terminal_stage, mono: true },
    { label: t("recordPage.detail.fields.visibility"), value: outcome.visibility, mono: true },
    { label: t("recordPage.detail.fields.errorCode"), value: value(outcome.error_code), mono: true },
    { label: t("recordPage.detail.fields.errorHttpStatus"), value: value(outcome.error_http_status), mono: true },
    { label: t("recordPage.detail.fields.timeoutPhase"), value: value(outcome.timeout_phase), mono: true },
    { label: t("recordPage.detail.fields.retryAfter"), value: value(outcome.retry_after_seconds), mono: true },
    { label: t("recordPage.detail.fields.errorSummary"), value: value(outcome.error_summary) },
  ];
});

const timingFields = computed<DetailField[]>(() => {
  const timing = props.record?.timing;
  if (!timing) return [];
  return [
    { label: t("recordPage.detail.fields.receivedAt"), value: formatDate(timing.received_at), mono: true },
    { label: t("recordPage.detail.fields.completedAt"), value: formatDate(timing.completed_at), mono: true },
    { label: t("recordPage.detail.fields.persistedAt"), value: formatDate(timing.persisted_at), mono: true },
    { label: t("recordPage.detail.fields.totalDuration"), value: formatMilliseconds(timing.total_duration_ms), mono: true },
    { label: t("recordPage.detail.fields.upstreamSent"), value: stageValue(timing.upstream_request_sent_after_ms, "connect"), mono: true },
    { label: t("recordPage.detail.fields.upstreamHeaders"), value: stageValue(timing.upstream_response_headers_after_ms, "upstream_response"), mono: true },
    { label: t("recordPage.detail.fields.upstreamFirstBody"), value: stageValue(timing.upstream_first_body_chunk_after_ms, "upstream_response"), mono: true },
    { label: t("recordPage.detail.fields.firstResponseBody"), value: stageValue(timing.first_response_body_after_ms, "downstream_send"), mono: true },
    { label: t("recordPage.detail.fields.firstToken"), value: stageValue(timing.first_token_after_ms, "downstream_send"), mono: true },
    { label: t("recordPage.detail.fields.maxIdle"), value: stageValue(timing.max_upstream_response_idle_ms, "upstream_response"), mono: true },
  ];
});

const usageFields = computed<DetailField[] | null>(() => {
  const usage = props.record?.usage_summary;
  if (!usage) return null;
  return [
    { label: t("recordPage.detail.fields.totalInputTokens"), value: usage.total_input_tokens, mono: true },
    { label: t("recordPage.detail.fields.totalOutputTokens"), value: usage.total_output_tokens, mono: true },
    { label: t("recordPage.detail.fields.inputTextTokens"), value: usage.input_text_tokens, mono: true },
    { label: t("recordPage.detail.fields.outputTextTokens"), value: usage.output_text_tokens, mono: true },
    { label: t("recordPage.detail.fields.inputImageTokens"), value: usage.input_image_tokens, mono: true },
    { label: t("recordPage.detail.fields.outputImageTokens"), value: usage.output_image_tokens, mono: true },
    { label: t("recordPage.detail.fields.cacheReadTokens"), value: usage.cache_read_tokens, mono: true },
    { label: t("recordPage.detail.fields.cacheWriteTokens"), value: usage.cache_write_tokens, mono: true },
    { label: t("recordPage.detail.fields.reasoningTokens"), value: usage.reasoning_tokens, mono: true },
    { label: t("recordPage.detail.fields.totalTokens"), value: usage.total_tokens, mono: true },
  ];
});

const costFields = computed<DetailField[] | null>(() => {
  const cost = props.record?.cost_summary;
  if (!cost) return null;
  return [
    {
      label: t("recordPage.detail.fields.estimatedCost"),
      value: formatPrice(cost.estimated_cost_nanos, cost.estimated_cost_currency),
      mono: true,
    },
    { label: t("recordPage.detail.fields.currency"), value: cost.estimated_cost_currency, mono: true },
    { label: t("recordPage.detail.fields.catalogId"), value: `#${cost.cost_catalog_id}`, mono: true },
    { label: t("recordPage.detail.fields.catalogVersionId"), value: `#${cost.cost_catalog_version_id}`, mono: true },
  ];
});

const closeGate = createRecordDrawerCloseGate(() => emit("close"));
const requestClose = () => {
  if (props.open) closeGate.requestClose();
};
const handleOpenChange = (nextOpen: boolean) => {
  if (!nextOpen) requestClose();
};
watch(
  () => props.open,
  (open) => {
    if (open) closeGate.reset();
  },
);

const copyValue = async (content: string) => {
  if (await copyText(content)) {
    toastController.success(t("recordPage.detail.copySuccess"));
  } else {
    toastController.error(t("recordPage.detail.copyFailed"));
  }
};

const OverviewSection = defineComponent({
  props: {
    title: { type: String, required: true },
    fields: { type: Array as PropType<DetailField[] | null>, default: null },
    emptyReason: { type: String, default: "" },
    tone: { type: String as PropType<"default" | "error">, default: "default" },
  },
  emits: ["copy"],
  setup(sectionProps, { emit: sectionEmit }) {
    return () =>
      h("section", { class: "px-4 py-5 sm:px-6" }, [
        h("h3", { class: "text-sm font-semibold text-gray-900" }, sectionProps.title),
        sectionProps.fields
          ? h(
              "dl",
              { class: "mt-3 divide-y divide-gray-100 border-y border-gray-100" },
              sectionProps.fields.map((field) =>
                  h("div", { key: field.label, class: "grid gap-1 py-3 sm:grid-cols-[11rem_minmax(0,1fr)] sm:gap-4" }, [
                    h("dt", { class: "text-xs font-medium text-gray-500" }, field.label),
                    h("dd", { class: "flex min-w-0 items-start justify-between gap-2 text-sm text-gray-900" }, [
                      h(
                        "span",
                        {
                          class: [
                            "min-w-0 break-words",
                            field.mono && "font-mono text-xs leading-5",
                            sectionProps.tone === "error" && field.label.toLowerCase().includes("error") && "text-red-700",
                          ],
                        },
                        String(field.value),
                      ),
                      field.copy
                        ? h(
                            Button,
                            {
                              variant: "ghost",
                              size: "icon",
                              class: "h-7 w-7 flex-none text-gray-500",
                              "aria-label": t("recordPage.detail.copy"),
                              onClick: () => sectionEmit("copy", field.copy),
                            },
                            () => h(Copy, { class: "h-3.5 w-3.5" }),
                          )
                        : null,
                    ]),
                  ]),
                ),
            )
          : h(
              "p",
              { class: "mt-3 rounded-md border border-dashed border-gray-200 bg-gray-50 px-3 py-3 text-xs leading-5 text-gray-500" },
              sectionProps.emptyReason,
            ),
      ]);
  },
});
</script>
