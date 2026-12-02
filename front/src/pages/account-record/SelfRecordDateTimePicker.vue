<script setup lang="ts">
import { computed, ref } from "vue";
import { getLocalTimeZone, parseDate, today, type DateValue } from "@internationalized/date";
import { CalendarDays } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Calendar } from "@/components/ui/calendar";
import { Input } from "@/components/ui/input";
import { Field, FieldLabel } from "@/components/ui/field";
import { Popover, PopoverContent, PopoverTrigger } from "@/components/ui/popover";
import { useAppI18n } from "@/i18n";
import { recordDateTimeChange, recordDateTimePart } from "./recordState";

defineOptions({ inheritAttrs: false });

const props = defineProps<{ id: string; label: string; modelValue: string; invalid?: boolean }>();
const emit = defineEmits<{ "update:modelValue": [value: string] }>();
const { t, locale } = useAppI18n();
const open = ref(false);
const date = computed(() => {
  try {
    return parseDate(recordDateTimePart(props.modelValue, "date"));
  } catch {
    return undefined;
  }
});
const placeholder = computed(() => date.value ?? today(getLocalTimeZone()));
const displayValue = computed(() => (props.modelValue ? props.modelValue.replace("T", " ").slice(0, 19) : ""));

function chooseDate(value: DateValue | undefined) {
  if (value) emit("update:modelValue", recordDateTimeChange(props.modelValue, "date", value.toString()));
}
</script>

<template>
  <div :data-invalid="invalid" :data-record-datetime="id" class="min-w-0" v-bind="$attrs">
    <Popover v-model:open="open">
      <PopoverTrigger as-child>
        <Button
          :id="id"
          type="button"
          variant="outline"
          class="h-9 min-h-0 sm:h-9 sm:min-h-0 w-full min-w-0 overflow-hidden justify-start gap-1.5 px-2.5 font-normal shadow-none transition-colors hover:bg-gray-50"
          :class="[
            invalid
              ? 'border-red-300 bg-red-50/40 text-red-700 hover:bg-red-50/70'
              : modelValue
                ? 'border-gray-300 bg-gray-50/80 text-gray-900'
                : 'border-gray-200 bg-white text-gray-700',
          ]"
          :aria-invalid="invalid"
          :aria-label="`${label}: ${displayValue || t('selfRecords.chooseDate')}`"
        >
          <CalendarDays class="size-3.5 shrink-0 text-gray-400" aria-hidden="true" />
          <span class="shrink-0 text-xs text-gray-400">{{ label }}</span>
          <span
            class="min-w-0 truncate text-xs tabular-nums"
            :class="modelValue ? 'font-mono font-medium text-gray-900' : 'text-gray-400'"
          >
            {{ displayValue || t("selfRecords.chooseDate") }}
          </span>
        </Button>
      </PopoverTrigger>
      <PopoverContent
        align="start"
        class="w-auto max-w-[calc(100vw-2rem)] overflow-hidden rounded-lg border-gray-200/90 bg-white p-0 shadow-sm"
        :collision-padding="12"
        :data-record-calendar="id"
      >
        <Calendar
          :model-value="date"
          :default-placeholder="placeholder"
          :min-value="parseDate('1970-01-01')"
          :locale="locale"
          layout="month-and-year"
          @update:model-value="chooseDate($event as DateValue | undefined)"
        />
        <Field class="gap-2 border-t border-gray-100 bg-gray-50/60 p-3">
          <div class="flex items-center justify-between gap-3">
            <FieldLabel :for="`${id}-time`" class="shrink-0 text-xs font-medium text-gray-500">
              {{ t("selfRecords.timeOfDay") }}
            </FieldLabel>
            <Input
              :id="`${id}-time`"
              :model-value="modelValue.slice(11, 19) || '00:00:00'"
              :disabled="!date"
              placeholder="HH:mm:ss"
              maxlength="8"
              autocomplete="off"
              class="h-8 w-28 bg-white font-mono text-xs tabular-nums"
              :aria-invalid="invalid"
              data-record-time
              @update:model-value="emit('update:modelValue', recordDateTimeChange(modelValue, 'time', String($event)))"
            />
          </div>
          <div class="flex items-center justify-between gap-2 pt-1">
            <Button
              type="button"
              variant="ghost"
              size="sm"
              class="h-7 min-h-0 sm:h-7 sm:min-h-0 px-2 text-xs text-gray-500 hover:bg-gray-100 hover:text-gray-900"
              :disabled="!modelValue"
              @click="emit('update:modelValue', ''); open = false"
            >
              {{ t("common.clear") }}
            </Button>
            <Button
              type="button"
              variant="outline"
              size="sm"
              class="h-7 min-h-0 sm:h-7 sm:min-h-0 bg-white px-2.5 text-xs shadow-none"
              @click="open = false"
            >
              {{ t("common.close") }}
            </Button>
          </div>
        </Field>
      </PopoverContent>
    </Popover>
  </div>
</template>
