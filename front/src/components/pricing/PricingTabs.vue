<script setup lang="ts">
import { useRouter } from "vue-router";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
const props = defineProps<{ modelValue: "rate-cards" | "adjustments" }>();
const router = useRouter();
const navigate = (value: string | number) => {
  const target = String(value);
  if (target === props.modelValue) return;
  void router.push(target === "rate-cards" ? { name: "RateCard" } : { name: "PricingAdjustment" });
};
</script>
<template><Tabs :model-value="modelValue" @update:model-value="navigate"><TabsList class="w-full justify-start sm:w-auto"><TabsTrigger value="rate-cards">{{ $t("pricing.tabs.rateCards") }}</TabsTrigger><TabsTrigger value="adjustments">{{ $t("pricing.tabs.adjustments") }}</TabsTrigger></TabsList></Tabs></template>
