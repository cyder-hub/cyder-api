<template>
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
      :title="t('recordPage.detail.sections.requestIdentity')"
      :fields="requestedIdentityFields"
      @copy="copyValue"
    />
    <section
      v-if="record.requested_model.namespace === 'LOGICAL'"
      class="px-4 py-4 sm:px-6"
      data-record-logical-context
    >
      <div class="rounded-lg border border-gray-200 bg-gray-50/70 p-3">
        <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
          <div class="min-w-0">
            <p class="text-xs font-medium text-gray-700">
              {{ t("recordPage.identity.currentLogicalTitle") }}
            </p>
            <p class="mt-1 break-words text-xs leading-5 text-gray-500">
              {{
                record.logical_model?.exists
                  ? t("recordPage.identity.currentLogicalHint")
                  : record.logical_model
                    ? t("recordPage.identity.deletedReadOnly")
                    : t("recordPage.identity.unresolvedReadOnly")
              }}
            </p>
          </div>
          <Button v-if="record.logical_model?.exists" as-child variant="outline" size="sm" class="w-full sm:w-auto">
            <RouterLink :to="buildLogicalAvailabilityLocation(record.logical_model.id)">
              <Boxes class="h-4 w-4" />
              {{ t("recordPage.identity.openLogical") }}
              <ExternalLink class="h-3.5 w-3.5" />
            </RouterLink>
          </Button>
        </div>
      </div>
    </section>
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
    <RecordUsagePanel
      :record="record"
      @open-diagnostics="$emit('open-diagnostics')"
    />
  </div>

  <div v-else class="px-6 py-16 text-center text-sm text-gray-500">
    {{ t("recordPage.detail.noRecord") }}
  </div>
</template>

<script setup lang="ts">
import { computed, defineComponent, h, type PropType } from "vue";
import { useI18n } from "vue-i18n";
import { Boxes, CircleAlert, Copy, ExternalLink, Loader2, RotateCcw } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import type {
  ExecutionStage,
  RequestRecordDetail,
} from "@/services/types";
import { toastController } from "@/services/uiFeedback";
import { copyText } from "@/utils/clipboard";
import {
  formatDate,
  formatMilliseconds,
} from "../composables/recordFormat";
import RecordUsagePanel from "./RecordUsagePanel.vue";
import { presentRequestIdentity } from "../composables/requestIdentityPresentation";
import { buildLogicalAvailabilityLocation } from "@/pages/logical-model/composables/logicalOperationsLinks";

interface DetailField {
  label: string;
  value: string | number;
  mono?: boolean;
  copy?: string;
}

const props = defineProps<{
  loading: boolean;
  error: string | null;
  record: RequestRecordDetail | null;
}>();

defineEmits<{
  retry: [];
  "open-diagnostics": [];
}>();

const { t } = useI18n();
const unavailable = () => t("recordPage.value.unavailable");
const value = (input: string | number | null | undefined) =>
  input == null || input === "" ? unavailable() : input;
const maskedKey = (prefix: string, last4: string) => `${prefix}••••${last4}`;
const requestTargetValue = (
  target: RequestRecordDetail["upstream"]["request_target"],
) => {
  if (!target) return unavailable();
  return target.truncated
    ? `${target.value} · ${t("recordPage.value.truncated", { bytes: target.original_bytes })}`
    : target.value;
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
      value: `${record.api_key.name} · #${record.api_key.id} · v${record.api_key.version_no}`,
    },
    {
      label: t("recordPage.detail.fields.apiKeyMask"),
      value: maskedKey(
        record.api_key.credential.key_prefix,
        record.api_key.credential.key_last4,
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
  return [
    {
      label: t("recordPage.detail.fields.operation"),
      value: record.request.operation,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.downstreamProtocol"),
      value: record.request.downstream_protocol,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.streamMode"),
      value: record.request.stream_mode,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.method"),
      value: record.request.method,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.requestUrl"),
      value: record.request.route_id,
      copy: record.request.route_id,
      mono: true,
    },
  ];
});

const requestedIdentityFields = computed<DetailField[]>(() => {
  const record = props.record;
  if (!record) return [];
  const identity = presentRequestIdentity(
    record.requested_model,
    record.logical_model,
  );
  const fields: DetailField[] = [
    {
      label: t("recordPage.detail.fields.identityState"),
      value: t(`recordPage.identity.states.${identity.state}`),
    },
    {
      label: t("recordPage.detail.fields.requestedNamespace"),
      value: record.requested_model.namespace,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.requestedVariant"),
      value: identity.variant,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.requestedModel"),
      value: value(identity.fullName),
      copy: identity.fullName || undefined,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.baseModel"),
      value: value(identity.baseName),
      copy: identity.baseName || undefined,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.patchSuffix"),
      value: value(identity.suffix),
      mono: true,
    },
  ];
  if (identity.logicalModel) {
    fields.push(
      {
        label: t("recordPage.detail.fields.logicalModel"),
        value: `${identity.logicalModel.public_name} · #${identity.logicalModel.id}`,
        mono: true,
      },
      {
        label: t("recordPage.detail.fields.logicalRevision"),
        value: `v${identity.logicalModel.version_no} · #${identity.logicalModel.version_id}`,
        mono: true,
      },
      {
        label: t("recordPage.detail.fields.logicalExists"),
        value: identity.logicalModel.exists
          ? t("recordPage.identity.current")
          : t("recordPage.identity.deletedSnapshot"),
      },
    );
  }
  return fields;
});

const targetFields = computed<DetailField[] | null>(() => {
  const target = props.record?.target;
  if (!target) return null;
  const source = target.source;
  return [
    {
      label: t("recordPage.detail.fields.provider"),
      value: `${target.provider.name} · #${target.provider.id}`,
    },
    {
      label: t("recordPage.detail.fields.providerKey"),
      value: target.provider.provider_key,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.model"),
      value: `${target.model.public_name} · #${target.model.id} · v${target.model.version_no}`,
    },
    {
      label: t("recordPage.detail.fields.realModel"),
      value: target.model.upstream_model_name,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.modelKind"),
      value: target.model.model_kind,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.source"),
      value: source ? `#${source.id} · ${source.profile_type}` : unavailable(),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.upstreamProtocol"),
      value: source?.upstream_protocol || unavailable(),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.selectionReason"),
      value: value(source?.selection_reason),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.providerCredentialId"),
      value: source?.provider_credential
        ? `#${source.provider_credential.id}`
        : unavailable(),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.providerCredentialMask"),
      value: source?.provider_credential
        ? maskedKey(
            source.provider_credential.key_prefix,
            source.provider_credential.key_last4,
          )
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
    {
      label: t("recordPage.detail.fields.method"),
      value: value(upstream.protocol),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.requestUrl"),
      value: requestTargetValue(upstream.request_target),
      copy: upstream.request_target?.value,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.httpStatus"),
      value: value(upstream.http_status),
      mono: true,
    },
  ];
});
const upstreamMissingReason = computed(() => missingReason("connect"));

const outcomeFields = computed<DetailField[]>(() => {
  const outcome = props.record?.outcome;
  if (!outcome) return [];
  return [
    {
      label: t("recordPage.detail.fields.status"),
      value: outcome.status,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.terminalStage"),
      value: outcome.terminal_stage,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.visibility"),
      value: outcome.visibility,
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.errorCode"),
      value: value(outcome.error_code),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.errorHttpStatus"),
      value: value(outcome.error_http_status),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.timeoutPhase"),
      value: value(outcome.timeout_phase),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.retryAfter"),
      value: value(outcome.retry_after_seconds),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.errorSummary"),
      value: value(outcome.error_summary),
    },
  ];
});

const timingFields = computed<DetailField[]>(() => {
  const timing = props.record?.timing;
  if (!timing) return [];
  return [
    {
      label: t("recordPage.detail.fields.receivedAt"),
      value: formatDate(timing.received_at),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.completedAt"),
      value: formatDate(timing.completed_at),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.persistedAt"),
      value: formatDate(timing.persisted_at),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.totalDuration"),
      value: formatMilliseconds(timing.total_duration_ms),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.upstreamSent"),
      value: stageValue(timing.upstream_request_sent_after_ms, "connect"),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.upstreamHeaders"),
      value: stageValue(
        timing.upstream_response_headers_after_ms,
        "upstream_response",
      ),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.upstreamFirstBody"),
      value: stageValue(
        timing.upstream_first_body_chunk_after_ms,
        "upstream_response",
      ),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.firstResponseBody"),
      value: stageValue(
        timing.first_response_body_after_ms,
        "downstream_send",
      ),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.firstToken"),
      value: stageValue(timing.first_token_after_ms, "downstream_send"),
      mono: true,
    },
    {
      label: t("recordPage.detail.fields.maxIdle"),
      value: stageValue(
        timing.max_upstream_response_idle_ms,
        "upstream_response",
      ),
      mono: true,
    },
  ];
});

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
  setup(sectionProps, { emit }) {
    return () =>
      h("section", { class: "px-4 py-5 sm:px-6" }, [
        h(
          "h3",
          { class: "text-sm font-semibold text-gray-900" },
          sectionProps.title,
        ),
        sectionProps.fields
          ? h(
              "dl",
              { class: "mt-3 divide-y divide-gray-100 border-y border-gray-100" },
              sectionProps.fields.map((detailField) =>
                h(
                  "div",
                  {
                    key: detailField.label,
                    class:
                      "grid gap-1 py-3 sm:grid-cols-[11rem_minmax(0,1fr)] sm:gap-4",
                  },
                  [
                    h(
                      "dt",
                      { class: "text-xs font-medium text-gray-500" },
                      detailField.label,
                    ),
                    h(
                      "dd",
                      {
                        class:
                          "flex min-w-0 items-start justify-between gap-2 text-sm text-gray-900",
                      },
                      [
                        h(
                          "span",
                          {
                            class: [
                              "min-w-0 break-words",
                              detailField.mono && "font-mono text-xs leading-5",
                              sectionProps.tone === "error" &&
                                detailField.label.toLowerCase().includes("error") &&
                                "text-red-700",
                            ],
                          },
                          String(detailField.value),
                        ),
                        detailField.copy
                          ? h(
                              Button,
                              {
                                variant: "ghost",
                                size: "icon",
                                class: "h-7 w-7 flex-none text-gray-500",
                                "aria-label": t("recordPage.detail.copy"),
                                onClick: () => emit("copy", detailField.copy),
                              },
                              () => h(Copy, { class: "h-3.5 w-3.5" }),
                            )
                          : null,
                      ],
                    ),
                  ],
                ),
              ),
            )
          : h(
              "p",
              {
                class:
                  "mt-3 rounded-md border border-dashed border-gray-200 bg-gray-50 px-3 py-3 text-xs leading-5 text-gray-500",
              },
              sectionProps.emptyReason,
            ),
      ]);
  },
});
</script>
