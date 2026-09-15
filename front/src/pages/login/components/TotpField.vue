<template>
  <div class="space-y-2">
    <div class="flex items-center justify-between gap-3">
      <Label :for="inputId" class="block text-sm font-medium text-gray-700">
        {{ label }}
      </Label>
      <span
        aria-hidden="true"
        class="font-mono text-[11px] tabular-nums text-gray-400"
      >
        {{ model.length }}/{{ CODE_LENGTH }}
      </span>
    </div>

    <InputOTP
      v-model="model"
      :id="inputId"
      :maxlength="CODE_LENGTH"
      :placeholder="placeholder"
      :disabled="disabled"
      required
      :aria-label="label"
    >
      <InputOTPGroup class="w-full">
        <InputOTPSlot
          v-for="index in CODE_LENGTH"
          :key="index"
          :index="index - 1"
          :name="index === 1 ? 'totp' : undefined"
        />
      </InputOTPGroup>
    </InputOTP>
  </div>
</template>

<script setup lang="ts">
import { useId } from "vue";
import { InputOTP, InputOTPGroup, InputOTPSlot } from "@/components/ui/input-otp";
import { Label } from "@/components/ui/label";

const CODE_LENGTH = 6;

defineProps<{
  label: string;
  placeholder: string;
  disabled: boolean;
}>();

const model = defineModel<string>({ required: true });
const inputId = useId();
</script>
