<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { parseDate, type DateValue } from "@internationalized/date";
import { CalendarDays } from "lucide-vue-next";
import { useAppI18n } from "@/i18n";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Calendar } from "@/components/ui/calendar";
import { Skeleton } from "@/components/ui/skeleton";
import { Select, SelectContent, SelectItem, SelectSeparator, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { SELF_STATISTICS_TIME_PRESETS, type SelfStatisticsResolvedTime, type SelfStatisticsTimeSelection } from "@/services/types/selfStatistics";
import { personalCustomDates } from "./statisticsQuery";
import { statisticsTimestamp } from "./statisticsPresentation";
import { createPersonalReadBlock } from "../personalRead";
import { currentAccountGeneration, onAccountScopeChange } from "@/services/accountScope";

const props = defineProps<{
  time: SelfStatisticsTimeSelection;
  resolved: SelfStatisticsResolvedTime | null;
  resolveToday: (signal: AbortSignal) => Promise<SelfStatisticsResolvedTime>;
  disabled?: boolean;
}>();
const emit = defineEmits<{ apply: [time: SelfStatisticsTimeSelection] }>();
const { t, locale } = useAppI18n();
const open = ref(false);
const start = ref("");
const end = ref("");
const attempted = ref(false);
const revision = ref(0);

const clock = createPersonalReadBlock<SelfStatisticsResolvedTime>(
  { generation: currentAccountGeneration, blocked: () => !open.value || Boolean(props.disabled) },
  () => {
    revision.value++;
  },
);
const clockState = computed(() => {
  revision.value;
  return { ...clock.state };
});
const selectionLabel = computed(() =>
  props.time.kind === "CUSTOM" ? `${props.time.start_date} – ${props.time.end_date}` : t(`selfStatistics.presets.${props.time.preset}`),
);
const serverToday = computed(() =>
  clockState.value.data ? statisticsTimestamp(clockState.value.data.as_of_ms, clockState.value.data.timezone).slice(0, 10) : "",
);
const valid = computed(() => {
  const value = personalCustomDates(start.value, end.value);
  return clockState.value.status === "success" && value && serverToday.value && end.value <= serverToday.value ? value : null;
});

function readToday() {
  clock.reset();
  return clock.read((signal) => props.resolveToday(signal));
}
function close() {
  open.value = false;
  clock.reset();
}
function visibilityChanged() {
  if (document.visibilityState !== "visible") close();
}
const stopScope = onAccountScopeChange(close);
onMounted(() => document.addEventListener("visibilitychange", visibilityChanged));
onBeforeUnmount(() => {
  close();
  stopScope();
  document.removeEventListener("visibilitychange", visibilityChanged);
});

function date(value: string) {
  try {
    return parseDate(value);
  } catch {
    return undefined;
  }
}
function openCustom() {
  if (!props.resolved) return;
  start.value =
    props.time.kind === "CUSTOM"
      ? props.time.start_date
      : statisticsTimestamp(props.resolved.current.start_ms, props.resolved.timezone).slice(0, 10);
  end.value =
    props.time.kind === "CUSTOM"
      ? props.time.end_date
      : statisticsTimestamp(Math.max(props.resolved.current.start_ms, props.resolved.current.end_ms - 1), props.resolved.timezone).slice(0, 10);
  attempted.value = false;
  open.value = true;
  void readToday();
}
function select(value: unknown) {
  if (value === "CUSTOM") openCustom();
  else if (SELF_STATISTICS_TIME_PRESETS.includes(value as (typeof SELF_STATISTICS_TIME_PRESETS)[number])) {
    emit("apply", { kind: "PRESET", preset: value as (typeof SELF_STATISTICS_TIME_PRESETS)[number] });
  }
}
function apply() {
  attempted.value = true;
  if (!valid.value) return;
  emit("apply", valid.value);
  close();
}
function chooseDate(field: "start" | "end", value: DateValue | undefined) {
  if (!value) return;
  if (field === "start") start.value = value.toString();
  else end.value = value.toString();
}
</script>

<template>
  <div class="flex min-w-0 items-center gap-1.5">
    <Select :model-value="time.kind === 'PRESET' ? time.preset : 'CUSTOM'" :disabled="disabled" @update:model-value="select">
      <SelectTrigger
        class="w-full transition-colors hover:bg-gray-50"
        :class="time.kind === 'CUSTOM' ? 'border-gray-300 bg-gray-50/80' : 'bg-white'"
        :aria-label="t('selfStatistics.period')"
        data-self-statistics-period
      >
        <span class="flex min-w-0 items-center gap-1.5">
          <CalendarDays class="size-3.5 shrink-0 text-gray-400" aria-hidden="true" />
          <SelectValue>
            <span :class="time.kind === 'CUSTOM' && 'text-xs font-medium tabular-nums'">{{ selectionLabel }}</span>
          </SelectValue>
        </span>
      </SelectTrigger>
      <SelectContent class="rounded-lg border-gray-200/90 bg-white p-1 shadow-sm">
        <SelectItem
          v-for="preset in SELF_STATISTICS_TIME_PRESETS"
          :key="preset"
          :value="preset"
          class="rounded-md text-xs sm:text-sm"
        >
          {{ t(`selfStatistics.presets.${preset}`) }}
        </SelectItem>
        <SelectSeparator class="my-1 bg-gray-100" />
        <SelectItem value="CUSTOM" :disabled="!resolved" class="rounded-md text-xs sm:text-sm">
          {{ t('selfStatistics.custom') }}
        </SelectItem>
      </SelectContent>
    </Select>

    <Button
      v-if="time.kind === 'CUSTOM'"
      variant="outline"
      size="icon"
      class="shrink-0 bg-white hover:bg-gray-50"
      :disabled="disabled || !resolved"
      :aria-label="t('selfStatistics.editDates')"
      @click="openCustom"
    >
      <CalendarDays class="size-4 text-gray-600" />
    </Button>

    <Dialog :open="open" @update:open="value => { if (!value) close(); }">
      <DialogContent
        class="flex max-h-[90dvh] flex-col gap-0 overflow-hidden border-gray-200/90 p-0 [padding-bottom:0] shadow-sm sm:max-w-2xl sm:gap-0 sm:p-0 sm:[padding-bottom:0]"
        data-self-custom-range
      >
        <DialogHeader class="border-b border-gray-100 px-5 py-4 pr-12 sm:px-6">
          <DialogTitle class="text-base font-semibold text-gray-900">{{ t('selfStatistics.custom') }}</DialogTitle>
          <DialogDescription class="mt-1 text-xs text-gray-500">{{ t('selfStatistics.customHelp') }}</DialogDescription>
        </DialogHeader>

        <div class="min-h-0 flex-1 overflow-y-auto px-5 py-5 sm:px-6">
          <SelfErrorNotice
            v-if="clockState.status === 'failure'"
            context="query"
            :reason="clockState.reason"
            :title="t('selfStatistics.timeFailed')"
            retry-read
            @retry="readToday"
          />

          <div v-else-if="clockState.status !== 'success'" role="status" class="grid gap-5 sm:grid-cols-2">
            <span class="sr-only">{{ t('common.loading') }}</span>
            <div v-for="index in 2" :key="index" class="min-w-0 space-y-2.5">
              <Skeleton class="h-4 w-20" />
              <Skeleton class="h-9 w-full rounded-md" />
              <Skeleton class="h-[17.5rem] w-full rounded-lg" />
            </div>
          </div>

          <div v-else class="grid min-w-0 gap-5 sm:grid-cols-2">
            <div v-for="field in (['start', 'end'] as const)" :key="field" class="min-w-0">
              <label :for="`self-${field}-date`" class="text-xs font-medium text-gray-700">
                {{ t(`selfStatistics.${field}Date`) }}
              </label>
              <Input
                :id="`self-${field}-date`"
                class="mt-1.5 h-9 bg-white font-mono text-xs"
                :model-value="field === 'start' ? start : end"
                placeholder="YYYY-MM-DD"
                inputmode="numeric"
                maxlength="10"
                :aria-invalid="attempted && !valid"
                @update:model-value="field === 'start' ? (start = String($event)) : (end = String($event))"
              />
              <div class="mt-2.5 flex justify-center rounded-lg border border-gray-100 bg-gray-50/40 p-1">
                <Calendar
                  :model-value="date(field === 'start' ? start : end)"
                  :default-placeholder="date(serverToday)"
                  :min-value="parseDate('1970-01-01')"
                  :max-value="date(serverToday)"
                  :locale="locale"
                  layout="month-and-year"
                  @update:model-value="chooseDate(field, $event as DateValue | undefined)"
                />
              </div>
            </div>
          </div>

          <p v-if="attempted && !valid" role="alert" class="mt-3 text-xs text-destructive">
            {{ t('selfStatistics.invalidDates') }}
          </p>
        </div>

        <DialogFooter class="flex-row flex-wrap items-center gap-2 border-t border-gray-100 bg-gray-50/50 px-5 py-3.5 sm:px-6">
          <Badge
            v-if="clockState.data?.timezone ?? resolved?.timezone"
            variant="secondary"
            class="mr-auto font-mono text-[11px] font-normal text-gray-600"
          >
            {{ clockState.data?.timezone ?? resolved?.timezone }}
          </Badge>
          <Button variant="ghost" size="sm" class="text-gray-600" @click="close">{{ t('common.cancel') }}</Button>
          <Button size="sm" :disabled="disabled || clockState.status !== 'success'" data-self-apply-dates @click="apply">
            {{ t('selfStatistics.apply') }}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  </div>
</template>
