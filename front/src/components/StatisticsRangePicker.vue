<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { parseDate, today, type DateValue } from "@internationalized/date";
import { AlertCircle, CalendarDays } from "lucide-vue-next";
import { useI18n } from "vue-i18n";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Calendar } from "@/components/ui/calendar";
import { Input } from "@/components/ui/input";
import { Select, SelectTrigger, SelectValue, SelectContent, SelectGroup, SelectItem, SelectSeparator } from "@/components/ui/select";
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogFooter } from "@/components/ui/dialog";
import { Field, FieldGroup, FieldLabel } from "@/components/ui/field";
import HelpHint from "@/components/HelpHint.vue";
import { statisticsTimestamp } from "@/pages/account-statistics/statisticsPresentation";
import { ADMIN_STATISTICS_PRESETS } from "@/services/types/adminStatistics";
import type { AdminCustomTime, AdminTimeSelection, AdminPreset } from "@/services/types/adminStatistics";
import type { AdminReadIssue } from "@/composables/adminStatisticsRead";

const props = defineProps<{
  applied: AdminTimeSelection;
  draft: AdminCustomTime;
  timezone: string;
  anchor: number;
  fieldErrors?: AdminReadIssue["fields"];
  disabled?: boolean;
  range?: {start_ms:number;end_ms:number};
  applyCustom: () => Promise<boolean>;
}>();
const emit = defineEmits<{
  preset: [preset: AdminPreset];
  draft: [patch: Partial<Omit<AdminCustomTime, "kind">>];
}>();
const { t, locale } = useI18n();
const presets = ADMIN_STATISTICS_PRESETS;

const customOpen = ref(false);
const applying = ref(false);
const rejected = ref(false);
watch(() => props.disabled, value => { if (value) customOpen.value = false; });
const selection = computed(() => props.applied.kind === "PRESET" ? props.applied.preset : "CUSTOM");
function openCustom() {
  rejected.value = false;
  if (!props.draft.start_local && !props.draft.end_local) {
    const range=props.range ?? {start_ms:Math.max(0,props.anchor-3_600_000),end_ms:props.anchor};
    emit("draft",{start_local:statisticsTimestamp(range.start_ms,props.timezone).replace(" ","T"),end_local:statisticsTimestamp(range.end_ms,props.timezone).replace(" ","T")});
  }
  customOpen.value = true;
}
function select(value: unknown) {
  if (value === "CUSTOM") openCustom();
  else if (presets.includes(value as AdminPreset)) emit("preset", value as AdminPreset);
}
async function apply() {
  if (applying.value) return;
  applying.value = true;
  try { if (await props.applyCustom()) customOpen.value = false; else rejected.value = true; }
  finally { applying.value = false; }
}

function datePart(value: string): DateValue | undefined {
  if (!/^\d{4}-\d{2}-\d{2}/.test(value)) return undefined;
  try { return parseDate(value.slice(0, 10)); } catch { return undefined; }
}
const startDate = computed(() => datePart(props.draft.start_local));
const endDate = computed(() => datePart(props.draft.end_local));
const placeholder = computed(() => startDate.value ?? endDate.value ?? today(props.timezone || "UTC"));
const timePart = (value: string) => /^\d{4}-\d{2}-\d{2}T/.test(value) ? value.slice(11) : "00:00:00";
const errorFor = (field: "start_local" | "end_local") =>
  props.fieldErrors?.find((error) => error.field === field);

function chooseDate(field: "start" | "end", date: DateValue | undefined) {
  if (!date) return;
  const key = field === "start" ? "start_local" : "end_local";
  const offsetKey = field === "start" ? "start_offset_seconds" : "end_offset_seconds";
  emit("draft", { [key]: `${date.toString()}T${timePart(props.draft[key])}`, [offsetKey]: null });
}

function chooseTime(field: "start" | "end", value: string) {
  const key = field === "start" ? "start_local" : "end_local";
  const offsetKey = field === "start" ? "start_offset_seconds" : "end_offset_seconds";
  const date = props.draft[key].slice(0, 10);
  const time = /^\d{2}:\d{2}$/.test(value) ? `${value}:00` : value;
  emit("draft", { [key]: `${date}T${time}`, [offsetKey]: null });
}

function chooseOffset(field: "start" | "end", value: string | number) {
  emit("draft", field === "start"
    ? { start_offset_seconds: Number(value) }
    : { end_offset_seconds: Number(value) });
}

function offsetLabel(value: number): string {
  const sign = value < 0 ? "−" : "+";
  const absolute = Math.abs(value);
  return `UTC${sign}${String(Math.floor(absolute / 3_600)).padStart(2, "0")}:${String(Math.floor(absolute % 3_600 / 60)).padStart(2, "0")}`;
}
</script>

<template>
  <div class="flex min-w-0 flex-wrap items-center gap-1.5" :aria-label="t('statisticsTime.title')">
    <Select :model-value="selection" :disabled="disabled" @update:model-value="select">
      <SelectTrigger
        class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-44 rounded-lg border-gray-200 text-xs transition-colors hover:bg-gray-50 shadow-none"
        :class="applied.kind === 'CUSTOM' ? 'border-gray-300 bg-gray-50/80 font-medium text-gray-900' : 'bg-white'"
        :aria-label="t('statisticsTime.title')"
        data-statistics-time-select
      >
        <span class="flex min-w-0 items-center gap-1.5">
          <CalendarDays class="size-3.5 shrink-0 text-gray-400" aria-hidden="true" />
          <SelectValue />
        </span>
      </SelectTrigger>
      <SelectContent class="rounded-lg border-gray-200/90 bg-white p-1 shadow-sm">
        <SelectGroup>
          <SelectItem
            v-for="preset in presets"
            :key="preset"
            :value="preset"
            class="rounded-md text-xs sm:text-sm"
          >
            {{ t(`adminStatistics.presets.${preset}`) }}
          </SelectItem>
        </SelectGroup>
        <SelectSeparator class="my-1 bg-gray-100" />
        <SelectGroup>
          <SelectItem value="CUSTOM" class="rounded-md text-xs sm:text-sm">
            {{ t('statisticsTime.custom') }}
          </SelectItem>
        </SelectGroup>
      </SelectContent>
    </Select>

    <Button
      v-if="applied.kind !== 'PRESET'"
      type="button"
      variant="outline"
      size="icon"
      class="size-9 min-h-0 sm:size-9 sm:min-h-0 shrink-0 rounded-lg border-gray-200 bg-white text-gray-600 shadow-none hover:bg-gray-50 hover:text-gray-900"
      :aria-label="t('statisticsTime.editCustom')"
      :disabled="disabled"
      @click="openCustom"
    >
      <CalendarDays class="size-4" aria-hidden="true" />
    </Button>

    <span
      v-if="applied.kind === 'CUSTOM'"
      class="inline-flex min-w-0 items-center rounded-md border border-gray-200/80 bg-gray-50 px-2 py-1 font-mono text-[11px] break-words text-gray-600 tabular-nums"
      data-admin-custom-label
    >
      {{ applied.start_local.replace('T', ' ') }}
      <template v-if="applied.start_offset_seconds != null">{{ offsetLabel(applied.start_offset_seconds) }}</template>
      –
      {{ applied.end_local.replace('T', ' ') }}
      <template v-if="applied.end_offset_seconds != null">{{ offsetLabel(applied.end_offset_seconds) }}</template>
    </span>

    <HelpHint :label="t('statisticsTime.title')" :content="timezone" class="size-5" />

    <Dialog v-model:open="customOpen">
      <DialogContent
        class="flex max-h-[90dvh] flex-col gap-0 overflow-hidden border-gray-200/90 p-0 [padding-bottom:0] shadow-lg sm:max-w-2xl sm:gap-0 sm:p-0 sm:[padding-bottom:0]"
        data-statistics-custom-range
      >
        <DialogHeader class="border-b border-gray-100 px-5 py-4 pr-12 text-left sm:px-6">
          <DialogTitle class="text-base font-semibold text-gray-900">{{ t('statisticsTime.custom') }}</DialogTitle>
          <DialogDescription class="mt-1 text-xs text-gray-500">{{ t('adminStatistics.customHelp') }}</DialogDescription>
        </DialogHeader>

        <div class="min-h-0 flex-1 overflow-y-auto px-5 py-5 sm:px-6">
          <div
            v-if="rejected && !fieldErrors?.length"
            role="alert"
            class="mb-4 flex items-center gap-2 rounded-lg border border-red-200/80 bg-red-50/80 px-3 py-2 text-xs text-red-700"
          >
            <AlertCircle class="size-3.5 shrink-0 text-red-600" aria-hidden="true" />
            <span>{{ t('adminStatistics.invalidCustom') }}</span>
          </div>
          <div
            v-for="error in fieldErrors?.filter(item => item.field !== 'start_local' && item.field !== 'end_local')"
            :key="`${error.field}-${error.reason}`"
            role="alert"
            class="mb-4 flex items-center gap-2 rounded-lg border border-red-200/80 bg-red-50/80 px-3 py-2 text-xs text-red-700"
          >
            <AlertCircle class="size-3.5 shrink-0 text-red-600" aria-hidden="true" />
            <span>{{ t(`statisticsTime.errors.${error.reason}`) }}</span>
          </div>

          <FieldGroup class="grid gap-5 sm:grid-cols-2">
            <Field
              v-for="field in (['start', 'end'] as const)"
              :key="field"
              class="min-w-0 gap-2"
              :data-invalid="!!errorFor(`${field}_local`)"
            >
              <FieldLabel
                :for="`statistics-${field}-date`"
                class="text-xs font-medium text-gray-700"
              >{{ t(`statisticsTime.${field}`) }}</FieldLabel>
              <div class="flex min-w-0 gap-2">
                <Input
                  :id="`statistics-${field}-date`"
                  :model-value="field === 'start' ? draft.start_local.slice(0, 10) : draft.end_local.slice(0, 10)"
                  type="text"
                  inputmode="numeric"
                  placeholder="YYYY-MM-DD"
                  class="h-9 bg-white font-mono text-xs"
                  :aria-label="t(`statisticsTime.${field}Date`)"
                  :aria-invalid="!!errorFor(`${field}_local`)"
                  :disabled="disabled || applying"
                  @update:model-value="emit('draft', field === 'start' ? { start_local: `${$event}T${timePart(draft.start_local)}`, start_offset_seconds: null } : { end_local: `${$event}T${timePart(draft.end_local)}`, end_offset_seconds: null })"
                />
                <Input
                  :model-value="timePart(field === 'start' ? draft.start_local : draft.end_local)"
                  type="time"
                  step="1"
                  class="h-9 w-32 shrink-0 bg-white font-mono text-xs"
                  :aria-label="t(`statisticsTime.${field}Time`)"
                  :disabled="disabled || applying"
                  @update:model-value="chooseTime(field, String($event))"
                />
              </div>
              <div class="flex justify-center rounded-lg border border-gray-100 bg-gray-50/40 p-1">
                <Calendar
                  :model-value="field === 'start' ? startDate : endDate"
                  :default-placeholder="placeholder"
                  :locale="locale"
                  layout="month-and-year"
                  :disabled="disabled || applying"
                  class="mx-auto"
                  @update:model-value="chooseDate(field, $event as DateValue | undefined)"
                />
              </div>
              <p v-if="errorFor(`${field}_local`)" role="alert" class="text-xs text-red-600">
                {{ t(`statisticsTime.errors.${errorFor(`${field}_local`)!.reason}`) }}
              </p>
              <Select
                v-if="errorFor(`${field}_local`)?.allowed_offsets_seconds"
                :model-value="String(field === 'start' ? draft.start_offset_seconds ?? '' : draft.end_offset_seconds ?? '')"
                :disabled="applying"
                @update:model-value="chooseOffset(field, String($event))"
              >
                <SelectTrigger class="h-9 w-full bg-white text-xs" :aria-label="t('statisticsTime.offset')">
                  <SelectValue :placeholder="t('statisticsTime.chooseOffset')" />
                </SelectTrigger>
                <SelectContent>
                  <SelectGroup>
                    <SelectItem
                      v-for="choice in errorFor(`${field}_local`)!.allowed_offsets_seconds"
                      :key="choice"
                      :value="String(choice)"
                    >{{ offsetLabel(choice) }}</SelectItem>
                  </SelectGroup>
                </SelectContent>
              </Select>
            </Field>
          </FieldGroup>
        </div>

        <DialogFooter class="flex-row flex-wrap items-center gap-2 border-t border-gray-100 bg-gray-50/60 px-5 py-3.5 sm:px-6">
          <Badge variant="secondary" class="mr-auto font-mono text-[11px] font-normal text-gray-600">
            {{ timezone }}
          </Badge>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            class="h-9 min-h-0 sm:h-9 sm:min-h-0 px-3 text-xs text-gray-600 hover:bg-gray-100 hover:text-gray-900"
            :disabled="applying"
            @click="customOpen = false"
          >{{ t('common.cancel') }}</Button>
          <Button
            type="button"
            size="sm"
            class="h-9 min-h-0 sm:h-9 sm:min-h-0 rounded-lg bg-gray-900 px-4 text-xs font-medium text-white shadow-none hover:bg-gray-800"
            :disabled="disabled || applying || !draft.start_local || !draft.end_local"
            @click="apply"
          >{{ t('statisticsTime.apply') }}</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  </div>
</template>
