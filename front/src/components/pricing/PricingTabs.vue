<script setup lang="ts">
import { BadgeDollarSign, CalendarDays, SlidersHorizontal } from "lucide-vue-next";
import { RouteName } from "@/router/route-names";
import { useRouter } from "vue-router";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";

const props = defineProps<{ modelValue: "rate-cards" | "adjustments" | "schedules" }>();
const router = useRouter();
const navigate = (value: string | number) => {
  const target = String(value);
  if (target === props.modelValue) return;
  void router.push(
    target === "rate-cards"
      ? { name: RouteName.RateCard }
      : target === "schedules"
        ? { name: RouteName.PricingSchedule }
        : { name: RouteName.PricingAdjustment },
  );
};
</script>

<template>
  <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
    <Tabs :model-value="modelValue" @update:model-value="navigate">
      <TabsList class="h-auto w-full justify-start overflow-visible rounded-lg border border-gray-200/80 bg-gray-100/85 p-0.5 sm:w-auto sm:self-start">
        <TabsTrigger value="rate-cards" class="h-8 min-h-0 flex-1 gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium sm:h-7 sm:min-h-0 sm:flex-initial sm:px-3">
          <BadgeDollarSign class="hidden h-3.5 w-3.5 shrink-0 opacity-75 sm:inline-block" />
          <span>{{ $t("pricing.tabs.rateCards") }}</span>
        </TabsTrigger>
        <TabsTrigger value="schedules" class="h-8 min-h-0 flex-1 gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium sm:h-7 sm:min-h-0 sm:flex-initial sm:px-3">
          <CalendarDays class="hidden h-3.5 w-3.5 shrink-0 opacity-75 sm:inline-block" />
          <span>{{ $t("pricing.tabs.schedules") }}</span>
        </TabsTrigger>
        <TabsTrigger value="adjustments" class="h-8 min-h-0 flex-1 gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium sm:h-7 sm:min-h-0 sm:flex-initial sm:px-3">
          <SlidersHorizontal class="hidden h-3.5 w-3.5 shrink-0 opacity-75 sm:inline-block" />
          <span>{{ $t("pricing.tabs.adjustments") }}</span>
        </TabsTrigger>
      </TabsList>
    </Tabs>
    <div v-if="$slots.actions" class="flex shrink-0 flex-wrap items-center gap-2 sm:justify-end">
      <slot name="actions" />
    </div>
  </div>
</template>
