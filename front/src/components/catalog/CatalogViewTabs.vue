<script setup lang="ts">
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
  <Tabs :model-value="modelValue" @update:model-value="navigate">
    <TabsList class="w-full justify-start sm:w-auto">
      <TabsTrigger value="providers">{{ $t("catalog.tabs.providers") }}</TabsTrigger>
      <TabsTrigger value="models">{{ $t("catalog.tabs.models") }}</TabsTrigger>
      <TabsTrigger value="logical">{{ $t("catalog.tabs.logical") }}</TabsTrigger>
    </TabsList>
  </Tabs>
</template>
