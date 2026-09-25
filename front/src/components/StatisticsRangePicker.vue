<script setup lang="ts">
import { computed } from "vue";
import { parseDate, today, type DateValue } from "@internationalized/date";
import { CalendarDays } from "lucide-vue-next";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Calendar } from "@/components/ui/calendar";
import { Input } from "@/components/ui/input";
import { NativeSelect, NativeSelectOption } from "@/components/ui/native-select";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import type { StatisticsCustomTime, StatisticsTimeSelection } from "@/composables/statisticsQueryState";
import type { StatisticsPreset, StatisticsRangeFieldError } from "@/services/types/statistics";

const props = defineProps<{
  applied: StatisticsTimeSelection;
  draft: StatisticsCustomTime;
  timezone: string;
  fieldErrors?: StatisticsRangeFieldError[];
  disabled?: boolean;
}>();
const emit = defineEmits<{
  preset: [preset: StatisticsPreset];
  draft: [patch: Partial<Omit<StatisticsCustomTime, "kind">>];
  apply: [];
}>();
const { t, locale } = useI18n();
const presets: StatisticsPreset[] = [
  "TODAY", "YESTERDAY", "THIS_WEEK", "LAST_SEVEN_DAYS", "LAST_THIRTY_DAYS",
  "THIS_MONTH", "LAST_MONTH",
];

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
  <section class="min-w-0 space-y-3" :aria-label="t('statisticsTime.title')">
    <div class="flex flex-wrap gap-1.5">
      <Button
        v-for="preset in presets"
        :key="preset"
        size="sm"
        :variant="applied.kind === 'PRESET' && applied.preset === preset ? 'default' : 'outline'"
        :disabled="disabled"
        @click="emit('preset', preset)"
      >
        {{ t(`statisticsTime.presets.${preset}`) }}
      </Button>
    </div>
    <div class="grid gap-3 rounded-lg border border-border p-3 sm:grid-cols-2">
      <p
        v-for="error in fieldErrors?.filter((item) => item.field !== 'start_local' && item.field !== 'end_local')"
        :key="`${error.field}-${error.reason}`"
        role="alert"
        class="text-xs text-red-700 sm:col-span-2"
      >
        {{ t(`statisticsTime.errors.${error.reason}`) }}
      </p>
      <div v-for="field in (['start', 'end'] as const)" :key="field" class="min-w-0 space-y-1.5">
        <span class="text-xs font-medium text-muted-foreground">{{ t(`statisticsTime.${field}`) }}</span>
        <div class="flex min-w-0 gap-2">
          <Popover>
            <PopoverTrigger as-child>
              <Button type="button" variant="outline" size="icon" :aria-label="t(`statisticsTime.pick${field === 'start' ? 'Start' : 'End'}`)" :disabled="disabled">
                <CalendarDays class="size-4" />
              </Button>
            </PopoverTrigger>
            <PopoverContent class="w-auto max-w-[calc(100vw-1rem)] overflow-auto p-0" align="start">
              <Calendar
                :model-value="field === 'start' ? startDate : endDate"
                :default-placeholder="placeholder"
                :locale="locale"
                layout="month-and-year"
                @update:model-value="chooseDate(field, $event as DateValue | undefined)"
              />
            </PopoverContent>
          </Popover>
          <Input
            :model-value="field === 'start' ? draft.start_local.slice(0, 10) : draft.end_local.slice(0, 10)"
            type="text"
            inputmode="numeric"
            placeholder="YYYY-MM-DD"
            :aria-label="t(`statisticsTime.${field}Date`)"
            :disabled="disabled"
            @update:model-value="emit('draft', field === 'start' ? { start_local: `${$event}T${timePart(draft.start_local)}`, start_offset_seconds: null } : { end_local: `${$event}T${timePart(draft.end_local)}`, end_offset_seconds: null })"
          />
          <Input
            :model-value="timePart(field === 'start' ? draft.start_local : draft.end_local)"
            type="time"
            step="1"
            class="w-32 shrink-0"
            :aria-label="t(`statisticsTime.${field}Time`)"
            :disabled="disabled"
            @update:model-value="chooseTime(field, String($event))"
          />
        </div>
        <p v-if="errorFor(`${field}_local` as 'start_local' | 'end_local')" role="alert" class="text-xs text-red-700">
          {{ t(`statisticsTime.errors.${errorFor(`${field}_local` as 'start_local' | 'end_local')!.reason}`) }}
        </p>
        <NativeSelect
          v-if="errorFor(`${field}_local` as 'start_local' | 'end_local')?.allowed_offsets_seconds"
          :model-value="field === 'start' ? draft.start_offset_seconds ?? '' : draft.end_offset_seconds ?? ''"
          :aria-label="t('statisticsTime.offset')"
          class="w-full"
          @update:model-value="chooseOffset(field, String($event))"
        >
          <NativeSelectOption value="" disabled>{{ t('statisticsTime.chooseOffset') }}</NativeSelectOption>
          <NativeSelectOption
            v-for="choice in errorFor(`${field}_local` as 'start_local' | 'end_local')!.allowed_offsets_seconds"
            :key="choice"
            :value="choice"
          >
            {{ offsetLabel(choice) }}
          </NativeSelectOption>
        </NativeSelect>
      </div>
      <div class="flex items-center justify-between gap-2 sm:col-span-2">
        <span class="text-xs text-muted-foreground">{{ timezone }}</span>
        <Button type="button" size="sm" :disabled="disabled || !draft.start_local || !draft.end_local" @click="emit('apply')">
          {{ t('statisticsTime.apply') }}
        </Button>
      </div>
    </div>
  </section>
</template>
