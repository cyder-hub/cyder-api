<template>
  <div class="flex flex-col gap-2" :class="centered ? 'items-center text-center' : 'items-start'">
    <Label :id="labelId" :for="inputId">{{ label }}</Label>
    <InputOTP v-model="model" :maxlength="6" :disabled="disabled" placeholder="·" role="group" :aria-labelledby="labelId">
      <InputOTPGroup>
        <InputOTPSlot
          v-for="index in 6"
          :key="index"
          :index="index - 1"
          :id="index === 1 ? inputId : undefined"
          :name="index === 1 ? 'totp' : undefined"
          :autocomplete="index === 1 ? 'one-time-code' : 'off'"
          :aria-label="$t('ui.otp.digit', { index, total: 6 })"
          :class="{ 'ml-1': index === 4 }"
          maxlength="6"
          required
        />
      </InputOTPGroup>
    </InputOTP>
  </div>
</template>

<script setup lang="ts">
import { useId } from "vue";
import { InputOTP, InputOTPGroup, InputOTPSlot } from "@/components/ui/input-otp";
import { Label } from "@/components/ui/label";

defineProps<{ label: string; disabled: boolean; centered?: boolean }>();
const model = defineModel<string>({ required: true });
const inputId = useId();
const labelId = inputId + "-label";
</script>
