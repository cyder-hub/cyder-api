<template>
  <section class="flex min-h-[20rem] flex-col overflow-hidden rounded-xl border border-gray-200 bg-white">
    <div v-if="loading" class="flex flex-1 items-center justify-center px-4 py-16">
      <Loader2 class="mr-2 h-5 w-5 animate-spin text-gray-400" />
      <span class="text-sm text-gray-500">{{ t("recordPage.loading") }}</span>
    </div>

    <div
      v-else-if="error && records.length === 0"
      class="flex flex-1 flex-col items-center justify-center px-4 py-14 text-center"
    >
      <CircleAlert class="h-6 w-6 text-red-500" />
      <p class="mt-3 text-sm font-medium text-gray-900">
        {{ t("recordPage.loadFailed") }}
      </p>
      <p class="mt-1 max-w-xl text-xs leading-5 text-gray-500">{{ error }}</p>
      <Button class="mt-4" variant="outline" @click="$emit('retry')">
        {{ t("common.retry") }}
      </Button>
    </div>

    <div
      v-else-if="records.length === 0"
      class="flex flex-1 items-center justify-center px-4 py-16 text-sm text-gray-500"
    >
      {{ t("recordPage.table.noRecordsMatch") }}
    </div>

    <template v-else>
      <div class="space-y-3 p-3 md:hidden">
        <article
          v-for="record in records"
          :key="record.identity.request_id"
          class="rounded-lg border border-gray-200 p-4"
        >
          <button
            type="button"
            class="block w-full text-left"
            @click="$emit('open', record.identity.request_id)"
          >
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0">
                <div class="flex min-w-0 flex-wrap items-center gap-1.5">
                  <p class="truncate text-sm font-semibold text-gray-900">{{ requestIdentity(record).fullName || t('recordPage.value.unavailable') }}</p>
                  <Badge variant="outline" :class="identityBadgeClass(requestIdentity(record).state)">{{ t(`recordPage.identity.states.${requestIdentity(record).state}`) }}</Badge>
                </div>
                <p class="mt-1 break-all font-mono text-[11px] leading-4 text-gray-500">
                  {{ record.identity.request_id }}
                </p>
              </div>
              <Badge :variant="getStatusBadgeVariant(record.outcome.status)">
                {{ record.outcome.status }}
              </Badge>
            </div>
            <dl class="mt-4 grid grid-cols-2 gap-x-4 gap-y-3">
              <MobileField :label="t('recordPage.table.target')" :value="target(record)" />
              <MobileField :label="t('recordPage.table.operation')" :value="record.request.operation" mono />
              <MobileField :label="t('recordPage.table.tokens')" :value="tokens(record)" mono />
              <MobileField :label="t('recordPage.table.duration')" :value="duration(record)" mono />
              <MobileField :label="t('recordPage.table.time')" :value="formatDate(record.timing.received_at)" />
            </dl>
          </button>
          <Button
            variant="outline"
            class="mt-4 w-full"
            @click="$emit('open', record.identity.request_id)"
          >
            {{ t("recordPage.table.viewDetails") }}
          </Button>
        </article>
      </div>

      <div class="hidden overflow-x-auto md:block">
        <Table>
          <TableHeader class="bg-gray-50/80">
            <TableRow>
              <TableHead>{{ t("recordPage.table.model") }}</TableHead>
              <TableHead>{{ t("recordPage.table.target") }}</TableHead>
              <TableHead>{{ t("recordPage.table.outcome") }}</TableHead>
              <TableHead>{{ t("recordPage.table.usage") }}</TableHead>
              <TableHead>{{ t("recordPage.table.duration") }}</TableHead>
              <TableHead>{{ t("recordPage.table.time") }}</TableHead>
              <TableHead class="text-right">{{ t("recordPage.table.details") }}</TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            <TableRow
              v-for="record in records"
              :key="record.identity.request_id"
              class="cursor-pointer hover:bg-gray-50"
              tabindex="0"
              @click="$emit('open', record.identity.request_id)"
              @keydown.enter="$emit('open', record.identity.request_id)"
            >
              <TableCell>
                <div class="max-w-[18rem]">
                  <div class="flex min-w-0 flex-wrap items-center gap-1.5">
                    <p class="truncate text-sm font-medium text-gray-900">{{ requestIdentity(record).fullName || t('recordPage.value.unavailable') }}</p>
                    <Badge variant="outline" :class="identityBadgeClass(requestIdentity(record).state)">{{ t(`recordPage.identity.states.${requestIdentity(record).state}`) }}</Badge>
                  </div>
                  <p class="mt-1 truncate font-mono text-[11px] text-gray-500">
                    {{ identityDetail(record) }}
                  </p>
                  <p class="mt-1 text-[11px] text-gray-500">
                    {{ record.identity.request_id }} · {{ record.request.operation }} · {{ record.request.downstream_protocol }}
                  </p>
                </div>
              </TableCell>
              <TableCell>
                <p class="text-sm text-gray-900">{{ target(record) }}</p>
                <p class="mt-1 font-mono text-[11px] text-gray-500">
                  {{ source(record) }}
                </p>
              </TableCell>
              <TableCell>
                <Badge :variant="getStatusBadgeVariant(record.outcome.status)">
                  {{ record.outcome.status }}
                </Badge>
                <p class="mt-1 font-mono text-[11px] text-gray-500">
                  {{ record.outcome.error_code || httpStatus(record) }}
                </p>
              </TableCell>
              <TableCell>
                <p class="font-mono text-xs font-medium text-gray-800">
                  {{ tokens(record) }}
                </p>
                <p
                  v-if="record.usage.fact_present"
                  class="mt-1 text-[10px] leading-4 text-gray-500"
                >
                  {{ usageStatus(record) }}
                </p>
              </TableCell>
              <TableCell class="font-mono text-xs text-gray-700">
                {{ duration(record) }}
              </TableCell>
              <TableCell class="whitespace-nowrap text-xs text-gray-500">
                {{ formatDate(record.timing.received_at) }}
              </TableCell>
              <TableCell class="text-right">
                <Button
                  variant="link"
                  size="sm"
                  @click.stop="$emit('open', record.identity.request_id)"
                >
                  {{ t("recordPage.table.view") }}
                </Button>
              </TableCell>
            </TableRow>
          </TableBody>
        </Table>
      </div>

      <div class="mt-auto flex flex-col gap-3 border-t border-gray-100 px-4 py-4 sm:flex-row sm:items-center sm:justify-between">
        <div>
          <p class="text-sm text-gray-600">
            {{ t("recordPage.cursor.loaded", { count: records.length }) }}
          </p>
          <p class="mt-1 text-xs text-gray-400">
            {{ t("recordPage.cursor.keysetHint") }}
          </p>
        </div>
        <Button
          v-if="nextCursor"
          variant="outline"
          :disabled="loadingMore"
          @click="$emit('continue')"
        >
          <Loader2 v-if="loadingMore" class="mr-2 h-4 w-4 animate-spin" />
          {{ t("recordPage.cursor.continue") }}
        </Button>
        <span v-else class="text-xs text-gray-500">
          {{ t("recordPage.cursor.end") }}
        </span>
      </div>

      <div
        v-if="error"
        class="flex items-center justify-between gap-3 border-t border-red-100 bg-red-50 px-4 py-3"
      >
        <p class="text-xs text-red-700">{{ error }}</p>
        <Button size="sm" variant="outline" @click="$emit('continue')">
          {{ t("common.retry") }}
        </Button>
      </div>
    </template>
  </section>
</template>

<script setup lang="ts">
import { defineComponent, h } from "vue";
import { useI18n } from "vue-i18n";
import { CircleAlert, Loader2 } from "lucide-vue-next";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import type { RequestRecordListItem } from "@/services/types";
import {
  formatDate,
  formatMilliseconds,
  getStatusBadgeVariant,
} from "../composables/recordFormat";
import {
  requestListUsageDisplayState,
} from "../composables/usagePresentation";
import { presentRequestIdentity } from "../composables/requestIdentityPresentation";
import type { RequestIdentityState } from "../composables/requestIdentityPresentation";

defineProps<{
  records: RequestRecordListItem[];
  loading: boolean;
  loadingMore: boolean;
  error: string | null;
  nextCursor: string | null;
}>();

defineEmits<{
  open: [requestId: string];
  continue: [];
  retry: [];
}>();

const { t } = useI18n();
const requestIdentity = (record: RequestRecordListItem) =>
  presentRequestIdentity(record.requested_model, record.logical_model);
const identityDetail = (record: RequestRecordListItem) => {
  const identity = requestIdentity(record);
  const suffix = identity.suffix ? ` · +${identity.suffix}` : "";
  const logical = identity.logicalModel
    ? ` · #${identity.logicalModel.id} · v${identity.logicalModel.version_no}`
    : "";
  return `${identity.variant}${suffix}${logical}`;
};
const identityBadgeClass = (state: RequestIdentityState) => {
  if (state === "LOGICAL_CURRENT") return "border-emerald-200 bg-emerald-50 text-emerald-700";
  if (state === "LOGICAL_DELETED") return "border-amber-200 bg-amber-50 text-amber-700";
  if (state === "LOGICAL_UNRESOLVED") return "border-red-200 bg-red-50 text-red-700";
  return "border-gray-200 bg-gray-50 text-gray-600";
};
const target = (record: RequestRecordListItem) =>
  record.target
    ? `${record.target.model.public_name} · ${record.target.provider.name}`
    : t("recordPage.value.notFormed");
const source = (record: RequestRecordListItem) =>
  record.target?.source
    ? `#${record.target.source.id} · ${record.target.source.profile_type}`
    : t("recordPage.value.notFormed");
const usageNumber = (quantity: number | null) =>
  quantity === null || !Number.isSafeInteger(quantity)
    ? t("recordPage.usage.states.UNSAFE_INTEGER")
    : new Intl.NumberFormat().format(quantity);
const tokens = (record: RequestRecordListItem) => {
  switch (requestListUsageDisplayState(record.usage)) {
    case "NO_FACT":
      return t("recordPage.usage.list.noFact");
    case "OBSERVED_TOTAL":
      return usageNumber(record.usage.observed_total_tokens);
    case "KNOWN_LOWER_BOUND":
      return t("recordPage.usage.list.knownLowerBound", {
        value: usageNumber(record.usage.known_token_lower_bound),
      });
    case "UNSAFE_INTEGER":
      return t("recordPage.usage.states.UNSAFE_INTEGER");
  }
};
const usageStatus = (record: RequestRecordListItem) => {
  const usage = record.usage;
  const states = [
    usage.completeness
      ? t(`recordPage.usage.status.${usage.completeness}`)
      : "",
    usage.finality ? t(`recordPage.usage.status.${usage.finality}`) : "",
    usage.token_usage_gap ? t("recordPage.usage.list.gap") : "",
  ];
  return states.filter(Boolean).join(" · ");
};
const duration = (record: RequestRecordListItem) =>
  formatMilliseconds(record.timing.total_duration_ms);
const httpStatus = (record: RequestRecordListItem) => {
  const status = record.outcome.upstream_http_status ?? record.outcome.error_http_status;
  return status == null ? record.outcome.terminal_stage : `HTTP ${status}`;
};

const MobileField = defineComponent({
  props: {
    label: { type: String, required: true },
    value: { type: [String, Number], required: true },
    mono: { type: Boolean, default: false },
  },
  setup(props) {
    return () =>
      h("div", { class: "min-w-0" }, [
        h(
          "dt",
          { class: "text-[11px] font-medium uppercase tracking-wide text-gray-500" },
          props.label,
        ),
        h(
          "dd",
          {
            class: [
              "mt-1 break-words text-sm text-gray-800",
              props.mono && "font-mono text-xs",
            ],
          },
          String(props.value),
        ),
      ]);
  },
});
</script>
