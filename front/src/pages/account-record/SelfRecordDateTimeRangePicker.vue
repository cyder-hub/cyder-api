<script setup lang="ts">
import { computed, ref, shallowRef, watch } from "vue";
import { getLocalTimeZone, parseDate, today } from "@internationalized/date";
import {
  RangeCalendarCell,
  RangeCalendarCellTrigger,
  RangeCalendarGrid,
  RangeCalendarGridBody,
  RangeCalendarGridHead,
  RangeCalendarGridRow,
  RangeCalendarHeadCell,
  RangeCalendarHeader,
  RangeCalendarNext,
  RangeCalendarPrev,
  RangeCalendarRoot,
  useDateFormatter,
  type DateRange,
  type DateValue,
} from "reka-ui";
import { createYear, createYearRange, toDate } from "reka-ui/date";
import { CalendarDays, ChevronLeft, ChevronRight, X } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Tooltip, TooltipContent, TooltipTrigger } from "@/components/ui/tooltip";
import { useAppI18n } from "@/i18n";
import { recordDateTimeChange, recordDateTimePart, recordTimeBounds } from "./recordState";

defineOptions({ inheritAttrs: false });

const props = defineProps<{
  from: string;
  to: string;
  invalid?: boolean;
}>();
const emit = defineEmits<{
  apply: [from: string, to: string];
}>();

const { t, locale } = useAppI18n();
const formatter = computed(() => useDateFormatter(locale.value || "en"));
const open = ref(false);
const localFrom = ref(props.from);
const localTo = ref(props.to);

const HOURS = Array.from({ length: 24 }, (_, i) => String(i).padStart(2, "0"));
const MINUTES_SECONDS = Array.from({ length: 60 }, (_, i) => String(i).padStart(2, "0"));

type PresetKey = "last1h" | "last24h" | "today" | "last7d" | "last30d";
const PRESETS: PresetKey[] = ["last1h", "last24h", "today", "last7d", "last30d"];

const minDate = parseDate("1970-01-01");
const calendarPlaceholder = shallowRef<DateValue>(today(getLocalTimeZone()));

const yearRange = computed(() => {
  const anchor = calendarPlaceholder.value ?? today(getLocalTimeZone());
  return createYearRange({
    start: minDate,
    end: anchor.cycle("year", 10),
  });
});

function parseSafeDate(value: string): DateValue | undefined {
  if (!value) return undefined;
  try {
    return parseDate(recordDateTimePart(value, "date"));
  } catch {
    return undefined;
  }
}

const fromDate = computed(() => parseSafeDate(localFrom.value));
const toDateValue = computed(() => parseSafeDate(localTo.value));

const rangeModel = computed<DateRange>(() => ({
  start: fromDate.value,
  end: toDateValue.value,
}));

function syncCalendarPlaceholder(): void {
  const anchor = toDateValue.value ?? fromDate.value;
  calendarPlaceholder.value = anchor ?? today(getLocalTimeZone());
}

watch(open, (isOpen) => {
  if (isOpen) {
    localFrom.value = props.from;
    localTo.value = props.to;
    syncCalendarPlaceholder();
  }
});

watch(
  () => [props.from, props.to] as const,
  ([nextFrom, nextTo]) => {
    if (!open.value) {
      localFrom.value = nextFrom;
      localTo.value = nextTo;
    }
  },
);

const fromHour = computed(() => (fromDate.value ? recordDateTimePart(localFrom.value, "hour") : "00"));
const fromMinute = computed(() => (fromDate.value ? recordDateTimePart(localFrom.value, "minute") : "00"));
const fromSecond = computed(() => (fromDate.value ? recordDateTimePart(localFrom.value, "second") : "00"));

const toHour = computed(() => (toDateValue.value ? recordDateTimePart(localTo.value, "hour") : "23"));
const toMinute = computed(() => (toDateValue.value ? recordDateTimePart(localTo.value, "minute") : "59"));
const toSecond = computed(() => (toDateValue.value ? recordDateTimePart(localTo.value, "second") : "59"));

const draftBounds = computed(() => recordTimeBounds(localFrom.value, localTo.value));
const draftInvalid = computed(() => Boolean((localFrom.value || localTo.value) && !draftBounds.value));
const hasApplied = computed(() => Boolean(props.from || props.to));

function formatLocalDateTime(date: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

function formatFull(value: string): string {
  return value ? value.replace("T", " ").slice(0, 19) : "";
}

function formatCompact(value: string, showYear: boolean): string {
  if (!value) return "";
  const full = value.replace("T", " ").slice(0, 16);
  return showYear ? full : full.slice(5);
}

const triggerSummary = computed(() => {
  if (!props.from && !props.to) return t("selfRecords.all");
  const currentYear = String(new Date().getFullYear());
  const fromYear = props.from.slice(0, 4);
  const toYear = props.to.slice(0, 4);
  const showYear =
    (Boolean(fromYear) && fromYear !== currentYear) ||
    (Boolean(toYear) && toYear !== currentYear) ||
    (Boolean(fromYear) && Boolean(toYear) && fromYear !== toYear);
  if (props.from && props.to) {
    return `${formatCompact(props.from, showYear)} → ${formatCompact(props.to, showYear)}`;
  }
  if (props.from) return `≥ ${formatCompact(props.from, showYear)}`;
  return `< ${formatCompact(props.to, showYear)}`;
});

const fullTooltipText = computed(() => {
  if (!props.from && !props.to) return "";
  const start = props.from ? formatFull(props.from) : t("selfRecords.anyTime");
  const end = props.to ? formatFull(props.to) : t("selfRecords.anyTime");
  return `${start} → ${end}`;
});

function onRangeUpdate(range: DateRange): void {
  if (range.start) {
    const startTime = localFrom.value ? localFrom.value.slice(11, 19) || "00:00:00" : "00:00:00";
    localFrom.value = `${range.start.toString()}T${startTime}`;
  } else {
    localFrom.value = "";
  }
  if (range.end) {
    const endTime = localTo.value ? localTo.value.slice(11, 19) || "23:59:59" : "23:59:59";
    localTo.value = `${range.end.toString()}T${endTime}`;
  } else {
    localTo.value = "";
  }
}

function onRangeStartUpdate(start: DateValue | undefined): void {
  if (!start) return;
  const startTime = localFrom.value ? localFrom.value.slice(11, 19) || "00:00:00" : "00:00:00";
  localFrom.value = `${start.toString()}T${startTime}`;
  localTo.value = "";
}

function ensureBoundDate(bound: "from" | "to"): string {
  if (bound === "from") {
    if (localFrom.value) return localFrom.value;
    const baseDate = toDateValue.value?.toString() ?? formatLocalDateTime(new Date()).slice(0, 10);
    localFrom.value = `${baseDate}T00:00:00`;
    return localFrom.value;
  }
  if (localTo.value) return localTo.value;
  const baseDate = fromDate.value?.toString() ?? formatLocalDateTime(new Date()).slice(0, 10);
  localTo.value = `${baseDate}T23:59:59`;
  return localTo.value;
}

function changeTimePart(bound: "from" | "to", part: "hour" | "minute" | "second", value: string): void {
  const base = ensureBoundDate(bound);
  const next = recordDateTimeChange(base, part, value);
  if (bound === "from") localFrom.value = next;
  else localTo.value = next;
}

function applyPreset(preset: PresetKey): void {
  const now = new Date();
  now.setMilliseconds(0);
  let start: Date;
  let end: Date;
  if (preset === "last1h") {
    start = new Date(now.getTime() - 60 * 60 * 1000);
    end = new Date(now.getTime() + 1000);
  } else if (preset === "last24h") {
    start = new Date(now.getTime() - 24 * 60 * 60 * 1000);
    end = new Date(now.getTime() + 1000);
  } else if (preset === "today") {
    start = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 0, 0, 0);
    end = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 23, 59, 59);
  } else if (preset === "last7d") {
    start = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 6, 0, 0, 0);
    end = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 23, 59, 59);
  } else {
    start = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 29, 0, 0, 0);
    end = new Date(now.getFullYear(), now.getMonth(), now.getDate(), 23, 59, 59);
  }
  const nextFrom = formatLocalDateTime(start);
  const nextTo = formatLocalDateTime(end);
  localFrom.value = nextFrom;
  localTo.value = nextTo;
  emit("apply", nextFrom, nextTo);
  open.value = false;
}

function clearBound(bound: "from" | "to"): void {
  if (bound === "from") localFrom.value = "";
  else localTo.value = "";
}

function clearAll(): void {
  localFrom.value = "";
  localTo.value = "";
  emit("apply", "", "");
  open.value = false;
}

function commitRange(): void {
  if (draftInvalid.value) return;
  emit("apply", localFrom.value, localTo.value);
  open.value = false;
}
</script>

<template>
  <div :data-invalid="invalid" data-record-datetime-range class="min-w-0" v-bind="$attrs">
    <Tooltip :disabled="!hasApplied || open" :delay-duration="250">
      <TooltipTrigger as-child>
        <span class="inline-flex w-full min-w-0">
          <Popover v-model:open="open">
            <PopoverTrigger as-child>
              <Button
                id="self-record-time-range"
                type="button"
                variant="outline"
                class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-full min-w-0 overflow-hidden justify-start gap-1.5 px-2.5 font-normal shadow-none transition-colors hover:bg-gray-50"
                :class="[
                  invalid
                    ? 'border-red-300 bg-red-50/40 text-red-700 hover:bg-red-50/70'
                    : hasApplied
                      ? 'border-gray-300 bg-gray-50/80 text-gray-900'
                      : 'border-gray-200 bg-white text-gray-700',
                ]"
                :aria-invalid="invalid"
                :aria-label="`${t('selfRecords.timeRange')}: ${fullTooltipText || t('selfRecords.all')}`"
                data-self-record-time-trigger
              >
                <CalendarDays class="size-3.5 shrink-0 text-gray-400" aria-hidden="true" />
                <span v-if="!hasApplied" class="shrink-0 text-xs text-gray-400">
                  {{ t("selfRecords.timeRange") }}
                </span>
                <span
                  class="min-w-0 truncate text-xs tabular-nums"
                  :class="hasApplied ? 'font-mono font-medium text-gray-900' : 'text-gray-700'"
                >
                  {{ triggerSummary }}
                </span>
              </Button>
            </PopoverTrigger>

            <PopoverContent
              align="start"
              class="w-[21.5rem] max-w-[calc(100vw-1.5rem)] overflow-hidden rounded-xl border-gray-200/90 bg-white p-0 shadow-md"
              :collision-padding="12"
              data-record-time-popover
            >
              <!-- Compact 1-Row Quick Presets Strip -->
              <div class="grid grid-cols-5 gap-1 border-b border-gray-100 bg-gray-50/60 p-1.5">
                <Button
                  v-for="preset in PRESETS"
                  :key="preset"
                  type="button"
                  variant="ghost"
                  size="sm"
                  class="h-7 min-h-0 sm:h-7 sm:min-h-0 rounded-md px-1 text-[11px] font-medium text-gray-600 hover:bg-white hover:text-gray-900 hover:shadow-2xs"
                  :data-record-time-preset="preset"
                  @click="applyPreset(preset)"
                >
                  {{ t(`selfRecords.timePresets.${preset}`) }}
                </Button>
              </div>

              <!-- Range Calendar with Start/End Endpoints & Continuous Selection Band -->
              <RangeCalendarRoot
                v-slot="{ grid, weekDays, date }"
                v-model:placeholder="calendarPlaceholder"
                :model-value="rangeModel"
                :min-value="minDate"
                :locale="locale"
                class="p-3 pb-2.5"
                data-record-range-calendar
                @update:model-value="onRangeUpdate"
                @update:start-value="onRangeStartUpdate"
              >
                <RangeCalendarHeader class="relative flex items-center justify-between gap-2 pb-2.5">
                  <RangeCalendarPrev
                    class="inline-flex size-7 items-center justify-center rounded-md border border-gray-200 bg-white text-gray-600 transition-colors hover:bg-gray-50 hover:text-gray-900 disabled:pointer-events-none disabled:opacity-40"
                  >
                    <ChevronLeft class="size-4" />
                  </RangeCalendarPrev>

                  <div class="flex items-center gap-1.5">
                    <Select
                      :model-value="String(date.month)"
                      @update:model-value="value => { calendarPlaceholder = calendarPlaceholder.set({ month: Number(value) }); }"
                    >
                      <SelectTrigger
                        class="h-7 min-h-0 sm:h-7 sm:min-h-0 w-auto gap-1 rounded-md border-gray-200 bg-white px-2 text-xs font-medium text-gray-800 shadow-none"
                        :aria-label="formatter.custom(toDate(date), { month: 'long' })"
                      >
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent class="max-h-56 rounded-lg border-gray-200/90 bg-white shadow-sm">
                        <SelectGroup>
                          <SelectItem
                            v-for="month in createYear({ dateObj: date })"
                            :key="month.toString()"
                            :value="String(month.month)"
                          >
                            {{ formatter.custom(toDate(month), { month: "short" }) }}
                          </SelectItem>
                        </SelectGroup>
                      </SelectContent>
                    </Select>

                    <Select
                      :model-value="String(date.year)"
                      @update:model-value="value => { calendarPlaceholder = calendarPlaceholder.set({ year: Number(value) }); }"
                    >
                      <SelectTrigger
                        class="h-7 min-h-0 sm:h-7 sm:min-h-0 w-auto gap-1 rounded-md border-gray-200 bg-white px-2 text-xs font-medium text-gray-800 shadow-none tabular-nums"
                        :aria-label="formatter.custom(toDate(date), { year: 'numeric' })"
                      >
                        <SelectValue />
                      </SelectTrigger>
                      <SelectContent class="max-h-56 rounded-lg border-gray-200/90 bg-white shadow-sm">
                        <SelectGroup>
                          <SelectItem
                            v-for="year in yearRange"
                            :key="year.toString()"
                            :value="String(year.year)"
                            class="tabular-nums"
                          >
                            {{ formatter.custom(toDate(year), { year: "numeric" }) }}
                          </SelectItem>
                        </SelectGroup>
                      </SelectContent>
                    </Select>
                  </div>

                  <RangeCalendarNext
                    class="inline-flex size-7 items-center justify-center rounded-md border border-gray-200 bg-white text-gray-600 transition-colors hover:bg-gray-50 hover:text-gray-900 disabled:pointer-events-none disabled:opacity-40"
                  >
                    <ChevronRight class="size-4" />
                  </RangeCalendarNext>
                </RangeCalendarHeader>

                <RangeCalendarGrid
                  v-for="month in grid"
                  :key="month.value.toString()"
                  class="w-full border-collapse select-none"
                >
                  <RangeCalendarGridHead>
                    <RangeCalendarGridRow class="grid grid-cols-7">
                      <RangeCalendarHeadCell
                        v-for="day in weekDays"
                        :key="day"
                        class="py-1 text-center text-[11px] font-medium text-gray-400"
                      >
                        {{ day }}
                      </RangeCalendarHeadCell>
                    </RangeCalendarGridRow>
                  </RangeCalendarGridHead>

                  <RangeCalendarGridBody>
                    <RangeCalendarGridRow
                      v-for="(weekDates, rowIndex) in month.rows"
                      :key="`week-${rowIndex}`"
                      class="mt-1 grid grid-cols-7"
                    >
                      <RangeCalendarCell
                        v-for="weekDate in weekDates"
                        :key="weekDate.toString()"
                        :date="weekDate"
                        class="relative h-8 p-0 text-center focus-within:relative focus-within:z-20 [&:has([data-selected])]:bg-gray-100 [&:has([data-highlighted])]:bg-gray-100/70 [&:has([data-selected][data-outside-view])]:bg-transparent [&:has([data-highlighted][data-outside-view])]:bg-transparent first:[&:has([data-selected])]:rounded-l-md last:[&:has([data-selected])]:rounded-r-md [&:has([data-selection-start])]:rounded-l-md [&:has([data-selection-end])]:rounded-r-md [&:has([data-highlighted-start])]:rounded-l-md [&:has([data-highlighted-end])]:rounded-r-md"
                      >
                        <RangeCalendarCellTrigger
                          :day="weekDate"
                          :month="month.value"
                          class="relative inline-flex size-8 w-full cursor-pointer items-center justify-center rounded-md text-xs font-normal text-gray-800 tabular-nums transition-colors outline-none hover:bg-gray-200/70 focus-visible:ring-2 focus-visible:ring-gray-900/20 data-[today]:font-semibold data-[today]:not-[data-selection-start]:not-[data-selection-end]:ring-1 data-[today]:not-[data-selection-start]:not-[data-selection-end]:ring-inset data-[today]:not-[data-selection-start]:not-[data-selection-end]:ring-gray-300 data-[outside-view]:text-gray-300 data-[disabled]:pointer-events-none data-[disabled]:opacity-40 data-[selection-start]:bg-gray-900 data-[selection-start]:font-medium data-[selection-start]:text-white data-[selection-start]:hover:bg-gray-900 data-[selection-end]:bg-gray-900 data-[selection-end]:font-medium data-[selection-end]:text-white data-[selection-end]:hover:bg-gray-900"
                        />
                      </RangeCalendarCell>
                    </RangeCalendarGridRow>
                  </RangeCalendarGridBody>
                </RangeCalendarGrid>
              </RangeCalendarRoot>

              <!-- Borderless Hairline Start & End Time Rows -->
              <div class="space-y-1.5 border-t border-gray-100 px-3 py-2.5" data-record-time-selector>
                <!-- Start Row -->
                <div class="flex items-center justify-between gap-2">
                  <div class="flex min-w-0 items-center gap-2">
                    <span class="w-8 shrink-0 text-[11px] font-medium text-gray-400">
                      {{ t("selfRecords.startShort") }}
                    </span>
                    <span
                      class="truncate text-xs tabular-nums"
                      :class="fromDate ? 'font-mono font-medium text-gray-800' : 'text-gray-400'"
                      data-record-from-date
                    >
                      {{ fromDate ? fromDate.toString() : t("selfRecords.anyTime") }}
                    </span>
                  </div>
                  <div class="flex shrink-0 items-center gap-1">
                    <div class="inline-flex items-center rounded-md bg-gray-100/80 px-0.5 py-0.5">
                      <Select
                        :model-value="fromHour"
                        @update:model-value="changeTimePart('from', 'hour', String($event))"
                      >
                        <SelectTrigger
                          class="h-6 min-h-0 sm:h-6 sm:min-h-0 w-[2.6rem] gap-0.5 rounded border-0 bg-transparent px-1 font-mono text-xs text-gray-800 shadow-none tabular-nums hover:bg-white/80"
                          :aria-label="`${t('selfRecords.from')} ${t('selfRecords.hour')}`"
                          data-record-from-hour
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent class="max-h-48 rounded-lg border-gray-200/90 bg-white shadow-sm">
                          <SelectGroup>
                            <SelectItem v-for="h in HOURS" :key="h" :value="h" class="font-mono text-xs tabular-nums">
                              {{ h }}
                            </SelectItem>
                          </SelectGroup>
                        </SelectContent>
                      </Select>
                      <span class="font-mono text-[11px] text-gray-400" aria-hidden="true">:</span>
                      <Select
                        :model-value="fromMinute"
                        @update:model-value="changeTimePart('from', 'minute', String($event))"
                      >
                        <SelectTrigger
                          class="h-6 min-h-0 sm:h-6 sm:min-h-0 w-[2.6rem] gap-0.5 rounded border-0 bg-transparent px-1 font-mono text-xs text-gray-800 shadow-none tabular-nums hover:bg-white/80"
                          :aria-label="`${t('selfRecords.from')} ${t('selfRecords.minute')}`"
                          data-record-from-minute
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent class="max-h-48 rounded-lg border-gray-200/90 bg-white shadow-sm">
                          <SelectGroup>
                            <SelectItem v-for="m in MINUTES_SECONDS" :key="m" :value="m" class="font-mono text-xs tabular-nums">
                              {{ m }}
                            </SelectItem>
                          </SelectGroup>
                        </SelectContent>
                      </Select>
                      <span class="font-mono text-[11px] text-gray-400" aria-hidden="true">:</span>
                      <Select
                        :model-value="fromSecond"
                        @update:model-value="changeTimePart('from', 'second', String($event))"
                      >
                        <SelectTrigger
                          class="h-6 min-h-0 sm:h-6 sm:min-h-0 w-[2.6rem] gap-0.5 rounded border-0 bg-transparent px-1 font-mono text-xs text-gray-800 shadow-none tabular-nums hover:bg-white/80"
                          :aria-label="`${t('selfRecords.from')} ${t('selfRecords.second')}`"
                          data-record-from-second
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent class="max-h-48 rounded-lg border-gray-200/90 bg-white shadow-sm">
                          <SelectGroup>
                            <SelectItem v-for="s in MINUTES_SECONDS" :key="s" :value="s" class="font-mono text-xs tabular-nums">
                              {{ s }}
                            </SelectItem>
                          </SelectGroup>
                        </SelectContent>
                      </Select>
                    </div>
                    <button
                      type="button"
                      class="inline-flex size-5 items-center justify-center rounded text-gray-300 transition-colors hover:bg-gray-100 hover:text-gray-700"
                      :class="!localFrom && 'invisible pointer-events-none'"
                      :aria-label="`${t('common.clear')} ${t('selfRecords.from')}`"
                      @click="clearBound('from')"
                    >
                      <X class="size-3" />
                    </button>
                  </div>
                </div>

                <!-- End Row -->
                <div class="flex items-center justify-between gap-2">
                  <div class="flex min-w-0 items-center gap-2">
                    <span class="w-8 shrink-0 text-[11px] font-medium text-gray-400">
                      {{ t("selfRecords.endShort") }}
                    </span>
                    <span
                      class="truncate text-xs tabular-nums"
                      :class="toDateValue ? 'font-mono font-medium text-gray-800' : 'text-gray-400'"
                      data-record-to-date
                    >
                      {{ toDateValue ? toDateValue.toString() : t("selfRecords.anyTime") }}
                    </span>
                  </div>
                  <div class="flex shrink-0 items-center gap-1">
                    <div class="inline-flex items-center rounded-md bg-gray-100/80 px-0.5 py-0.5">
                      <Select
                        :model-value="toHour"
                        @update:model-value="changeTimePart('to', 'hour', String($event))"
                      >
                        <SelectTrigger
                          class="h-6 min-h-0 sm:h-6 sm:min-h-0 w-[2.6rem] gap-0.5 rounded border-0 bg-transparent px-1 font-mono text-xs text-gray-800 shadow-none tabular-nums hover:bg-white/80"
                          :aria-label="`${t('selfRecords.toExclusive')} ${t('selfRecords.hour')}`"
                          data-record-to-hour
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent class="max-h-48 rounded-lg border-gray-200/90 bg-white shadow-sm">
                          <SelectGroup>
                            <SelectItem v-for="h in HOURS" :key="h" :value="h" class="font-mono text-xs tabular-nums">
                              {{ h }}
                            </SelectItem>
                          </SelectGroup>
                        </SelectContent>
                      </Select>
                      <span class="font-mono text-[11px] text-gray-400" aria-hidden="true">:</span>
                      <Select
                        :model-value="toMinute"
                        @update:model-value="changeTimePart('to', 'minute', String($event))"
                      >
                        <SelectTrigger
                          class="h-6 min-h-0 sm:h-6 sm:min-h-0 w-[2.6rem] gap-0.5 rounded border-0 bg-transparent px-1 font-mono text-xs text-gray-800 shadow-none tabular-nums hover:bg-white/80"
                          :aria-label="`${t('selfRecords.toExclusive')} ${t('selfRecords.minute')}`"
                          data-record-to-minute
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent class="max-h-48 rounded-lg border-gray-200/90 bg-white shadow-sm">
                          <SelectGroup>
                            <SelectItem v-for="m in MINUTES_SECONDS" :key="m" :value="m" class="font-mono text-xs tabular-nums">
                              {{ m }}
                            </SelectItem>
                          </SelectGroup>
                        </SelectContent>
                      </Select>
                      <span class="font-mono text-[11px] text-gray-400" aria-hidden="true">:</span>
                      <Select
                        :model-value="toSecond"
                        @update:model-value="changeTimePart('to', 'second', String($event))"
                      >
                        <SelectTrigger
                          class="h-6 min-h-0 sm:h-6 sm:min-h-0 w-[2.6rem] gap-0.5 rounded border-0 bg-transparent px-1 font-mono text-xs text-gray-800 shadow-none tabular-nums hover:bg-white/80"
                          :aria-label="`${t('selfRecords.toExclusive')} ${t('selfRecords.second')}`"
                          data-record-to-second
                        >
                          <SelectValue />
                        </SelectTrigger>
                        <SelectContent class="max-h-48 rounded-lg border-gray-200/90 bg-white shadow-sm">
                          <SelectGroup>
                            <SelectItem v-for="s in MINUTES_SECONDS" :key="s" :value="s" class="font-mono text-xs tabular-nums">
                              {{ s }}
                            </SelectItem>
                          </SelectGroup>
                        </SelectContent>
                      </Select>
                    </div>
                    <button
                      type="button"
                      class="inline-flex size-5 items-center justify-center rounded text-gray-300 transition-colors hover:bg-gray-100 hover:text-gray-700"
                      :class="!localTo && 'invisible pointer-events-none'"
                      :aria-label="`${t('common.clear')} ${t('selfRecords.toExclusive')}`"
                      @click="clearBound('to')"
                    >
                      <X class="size-3" />
                    </button>
                  </div>
                </div>
              </div>

              <!-- Inline Validation Error -->
              <p
                v-if="draftInvalid"
                role="alert"
                class="border-t border-red-100 bg-red-50/70 px-3 py-1.5 text-[11px] text-red-700"
              >
                {{ t("selfRecords.invalidTime") }}
              </p>

              <!-- Flush Compact Footer -->
              <div class="flex items-center justify-between gap-2 border-t border-gray-100 bg-gray-50/40 px-3 py-2">
                <Button
                  type="button"
                  variant="ghost"
                  size="sm"
                  class="h-7 min-h-0 sm:h-7 sm:min-h-0 px-2 text-xs text-gray-500 hover:bg-gray-100 hover:text-gray-900"
                  :disabled="!localFrom && !localTo && !hasApplied"
                  data-record-time-clear
                  @click="clearAll"
                >
                  {{ t("common.clear") }}
                </Button>
                <div class="flex items-center gap-1.5">
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    class="h-7 min-h-0 sm:h-7 sm:min-h-0 px-2.5 text-xs text-gray-600 hover:bg-gray-100 hover:text-gray-900"
                    @click="open = false"
                  >
                    {{ t("common.cancel") }}
                  </Button>
                  <Button
                    type="button"
                    size="sm"
                    class="h-7 min-h-0 sm:h-7 sm:min-h-0 rounded-md bg-gray-900 px-3 text-xs font-medium text-white shadow-none hover:bg-gray-800"
                    :disabled="draftInvalid"
                    data-record-time-apply
                    @click="commitRange"
                  >
                    {{ t("selfRecords.apply") }}
                  </Button>
                </div>
              </div>
            </PopoverContent>
          </Popover>
        </span>
      </TooltipTrigger>
      <TooltipContent
        v-if="hasApplied"
        class="rounded-md bg-gray-900 px-2.5 py-1.5 font-mono text-xs text-white shadow-sm tabular-nums"
      >
        {{ fullTooltipText }}
      </TooltipContent>
    </Tooltip>
  </div>
</template>
