<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { useRouter } from "vue-router";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
const props = defineProps<{ modelValue: "rate-cards" | "adjustments" | "schedules" }>();
const router = useRouter();
const navigate = (value: string | number) => {
  const target = String(value);
  if (target === props.modelValue) return;
  void router.push(target === "rate-cards" ? { name: RouteName.RateCard } : target === "schedules" ? { name: RouteName.PricingSchedule } : { name: RouteName.PricingAdjustment });
};
</script>
<template><Tabs :model-value="modelValue" @update:model-value="navigate"><TabsList class="w-full justify-start overflow-x-auto sm:w-auto"><TabsTrigger value="rate-cards">{{ $t("pricing.tabs.rateCards") }}</TabsTrigger><TabsTrigger value="schedules">{{ $t("pricing.tabs.schedules") }}</TabsTrigger><TabsTrigger value="adjustments">{{ $t("pricing.tabs.adjustments") }}</TabsTrigger></TabsList></Tabs></template>
