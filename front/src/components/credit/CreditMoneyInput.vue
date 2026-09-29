<script setup lang="ts">
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import type { AccountCurrency } from "@/services/types";

defineProps<{
  id: string;
  label: string;
  currency: AccountCurrency;
  required?: boolean;
  disabled?: boolean;
}>();

const model = defineModel<string>({ required: true });
</script>

<template>
  <div class="space-y-1.5">
    <Label :for="id" class="text-gray-700">
      {{ label }}
      <span v-if="required" class="ml-0.5 text-red-500">*</span>
    </Label>
    <div class="relative">
      <Input
        :id="id"
        v-model="model"
        inputmode="decimal"
        autocomplete="off"
        :disabled="disabled"
        class="pr-14 font-mono"
      />
      <span class="pointer-events-none absolute inset-y-0 right-3 flex items-center text-xs font-medium text-gray-400">
        {{ currency }}
      </span>
    </div>
    <p class="text-xs leading-5 text-gray-500">
      {{ $t("creditAccount.moneyHelp") }}
    </p>
  </div>
</template>
