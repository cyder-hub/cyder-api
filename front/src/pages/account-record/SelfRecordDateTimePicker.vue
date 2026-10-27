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

const props = defineProps<{ id: string; label: string; modelValue: string; invalid?: boolean }>();
const emit = defineEmits<{ "update:modelValue": [value: string] }>();
const { t, locale } = useAppI18n();
const open = ref(false);
const date = computed(() => { try { return parseDate(recordDateTimePart(props.modelValue, "date")); } catch { return undefined; } });
const placeholder = computed(() => date.value ?? today(getLocalTimeZone()));
function chooseDate(value: DateValue | undefined) {
  if (value) emit("update:modelValue", recordDateTimeChange(props.modelValue, "date", value.toString()));
}
</script>

<template>
  <Field :data-invalid="invalid" :data-record-datetime="id" class="gap-1">
    <FieldLabel :for="id" class="text-xs font-normal text-muted-foreground">{{ label }}</FieldLabel>
    <Popover v-model:open="open">
      <PopoverTrigger as-child>
        <Button :id="id" type="button" variant="outline" class="w-full min-w-0 justify-start gap-2 px-3 font-normal tabular-nums" :aria-invalid="invalid">
          <CalendarDays /><span class="truncate">{{ modelValue ? modelValue.replace('T', ' ').slice(0, 19) : t('selfRecords.chooseDate') }}</span>
        </Button>
      </PopoverTrigger>
      <PopoverContent align="start" class="w-auto max-w-[calc(100vw-2rem)] p-0" :collision-padding="12" :data-record-calendar="id">
        <Calendar :model-value="date" :default-placeholder="placeholder" :min-value="parseDate('1970-01-01')" :locale="locale" layout="month-and-year" @update:model-value="chooseDate($event as DateValue | undefined)" />
        <Field class="gap-2 border-t border-border p-3">
          <FieldLabel :for="`${id}-time`" class="text-xs">{{ t('selfRecords.timeOfDay') }}</FieldLabel>
          <Input :id="`${id}-time`" :model-value="modelValue.slice(11, 19) || '00:00:00'" :disabled="!date" placeholder="HH:mm:ss" maxlength="8" autocomplete="off" class="tabular-nums" :aria-invalid="invalid" data-record-time @update:model-value="emit('update:modelValue', recordDateTimeChange(modelValue, 'time', String($event)))" />
          <div class="flex justify-between gap-2">
            <Button type="button" variant="ghost" size="sm" :disabled="!modelValue" @click="emit('update:modelValue', ''); open = false">{{ t('common.clear') }}</Button>
            <Button type="button" variant="outline" size="sm" @click="open = false">{{ t('common.close') }}</Button>
          </div>
        </Field>
      </PopoverContent>
    </Popover>
  </Field>
</template>
