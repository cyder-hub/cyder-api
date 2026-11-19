<script setup lang="ts">
import type { HTMLAttributes } from "vue";
import { ref, watch } from "vue";
import { PinInputRoot } from "reka-ui";
import { cn } from "@/utils/cn";

defineOptions({ inheritAttrs: false });

const props = withDefaults(
  defineProps<{
    modelValue?: string;
    maxlength: number;
    placeholder?: string;
    disabled?: boolean;
    class?: HTMLAttributes["class"];
  }>(),
  {
    modelValue: "",
    placeholder: "",
    disabled: false,
    class: "",
  },
);

const emit = defineEmits<{
  "update:modelValue": [value: string];
  complete: [value: string];
}>();

function toSlotValue(value: string): number[] {
  return Array.from(
    value.replace(/\D/g, "").slice(0, props.maxlength),
    (digit) => Number(digit),
  );
}

const slotValue = ref<number[]>(toSlotValue(props.modelValue));

function serializeSlots(value: number[]): string {
  let result = "";
  for (let index = 0; index < Math.min(value.length, props.maxlength); index += 1) {
    const digit = value[index];
    if (Number.isInteger(digit) && digit >= 0 && digit <= 9) {
      result += String(digit);
    }
  }
  return result;
}

function emitValue(value: number[]): void {
  slotValue.value = value.slice();
  emit("update:modelValue", serializeSlots(value));
}

function handleComplete(value: number[]): void {
  emit("complete", serializeSlots(value));
}

function handleAutofill(event: Event): void {
  const input = event.target;
  if (!(input instanceof HTMLInputElement) || input.dataset.otpIndex === undefined) return;
  const digits = input.value.replace(/\D/g, "");
  const index = Number(input.dataset.otpIndex);
  // Some password managers set the whole value and send only a plain input or change event.
  if (digits.length === props.maxlength) {
    event.stopPropagation();
    input.value = digits.charAt(index);
    emitValue(toSlotValue(digits));
  } else if (event.type === "change" && input.value !== String(slotValue.value[index] ?? "")) {
    input.dispatchEvent(new Event("input", { bubbles: true }));
  }
}

watch(
  () => [props.modelValue, props.maxlength] as const,
  ([value]) => {
    const external = value.replace(/\D/g, "").slice(0, props.maxlength);
    if (serializeSlots(slotValue.value) !== external) {
      slotValue.value = toSlotValue(external);
    }
  },
);
</script>

<template>
  <PinInputRoot
    v-bind="$attrs"
    :model-value="slotValue"
    type="number"
    :otp="true"
    :placeholder="placeholder"
    :disabled="disabled"
    :class="cn('flex items-center gap-2', props.class)"
    @input.capture="handleAutofill"
    @change.capture="handleAutofill"
    @update:model-value="emitValue"
    @complete="handleComplete"
  >
    <slot />
  </PinInputRoot>
</template>
