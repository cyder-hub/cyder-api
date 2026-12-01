<script setup lang="ts">
import { Boxes, Cpu, Server } from "lucide-vue-next";
import { useRouter } from "vue-router";

import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { RouteName } from "@/router/route-names";

type CatalogView = "providers" | "models" | "logical";

const props = defineProps<{ modelValue: CatalogView }>();
const router = useRouter();

const routes: Record<CatalogView, RouteName> = {
  providers: RouteName.Provider,
  models: RouteName.Model,
  logical: RouteName.LogicalModel,
};

function navigate(value: string | number) {
  const target = String(value) as CatalogView;
  if (target === props.modelValue) return;
  void router.push({ name: routes[target] });
}
</script>

<template>
  <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
    <Tabs :model-value="modelValue" @update:model-value="navigate">
      <TabsList class="h-auto w-full justify-start overflow-visible rounded-lg border border-gray-200/80 bg-gray-100/85 p-0.5 sm:w-auto sm:self-start">
        <TabsTrigger value="providers" class="h-8 min-h-0 flex-1 gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium sm:h-7 sm:min-h-0 sm:flex-initial sm:px-3">
          <Server class="hidden h-3.5 w-3.5 shrink-0 opacity-75 sm:inline-block" />
          <span>{{ $t("catalog.tabs.providers") }}</span>
        </TabsTrigger>
        <TabsTrigger value="models" class="h-8 min-h-0 flex-1 gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium sm:h-7 sm:min-h-0 sm:flex-initial sm:px-3">
          <Cpu class="hidden h-3.5 w-3.5 shrink-0 opacity-75 sm:inline-block" />
          <span>{{ $t("catalog.tabs.models") }}</span>
        </TabsTrigger>
        <TabsTrigger value="logical" class="h-8 min-h-0 flex-1 gap-1.5 whitespace-nowrap rounded-md px-2.5 text-xs font-medium sm:h-7 sm:min-h-0 sm:flex-initial sm:px-3">
          <Boxes class="hidden h-3.5 w-3.5 shrink-0 opacity-75 sm:inline-block" />
          <span>{{ $t("catalog.tabs.logical") }}</span>
        </TabsTrigger>
      </TabsList>
    </Tabs>
    <div v-if="$slots.actions" class="flex shrink-0 flex-wrap items-center gap-2 sm:justify-end">
      <slot name="actions" />
    </div>
  </div>
</template>
