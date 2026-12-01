<script setup lang="ts">
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectGroup, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
defineProps<{ id: string; label: string; value: string; allLabel: string; selectedLabel?: string; options: Array<{ value: string; label: string }>; disabled?: boolean }>();
defineEmits<{ change: [value: string] }>();
</script>
<template>
  <div class="flex min-w-0 flex-col gap-1">
    <Label :for="id" class="text-xs font-medium text-gray-500">{{ label }}</Label>
    <Select :model-value="value || 'ALL'" :disabled="disabled" @update:model-value="(next) => $emit('change', String(next) === 'ALL' ? '' : String(next))">
      <SelectTrigger :id="id" class="h-9 w-full bg-gray-50/50 text-sm">
        <SelectValue :placeholder="allLabel">{{ value ? selectedLabel ?? options.find(option => option.value === value)?.label ?? allLabel : allLabel }}</SelectValue>
      </SelectTrigger>
      <SelectContent>
        <SelectGroup>
          <SelectItem value="ALL">{{ allLabel }}</SelectItem>
          <SelectItem v-for="option in options" :key="option.value" :value="option.value">{{ option.label }}</SelectItem>
        </SelectGroup>
      </SelectContent>
    </Select>
  </div>
</template>
