<script setup lang="ts">
import { computed } from "vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSub,
  DropdownMenuSubContent,
  DropdownMenuSubTrigger,
  DropdownMenuTrigger,
} from "@/components/ui/dropdown-menu";
import type { FilterOption } from "../types";

const props = defineProps<{
  providerId: string;
  modelId: string;
  providers: FilterOption[];
  models: FilterOption[];
}>();
const emit = defineEmits<{
  select: [filters: { provider_id: string; model_id: string }];
}>();
const { t } = useI18n();

const label = computed(() => {
  const model = props.models.find((item) => item.value === props.modelId);
  if (model) return model.label;
  const provider = props.providers.find((item) => item.value === props.providerId);
  return provider?.label ?? t("recordPage.filter.allModels");
});
const modelsFor = (providerId: string) =>
  props.models.filter((model) => model.providerId === providerId);
const chooseProvider = (providerId: string) =>
  emit("select", { provider_id: providerId, model_id: "" });
const chooseModel = (modelId: string) =>
  emit("select", { provider_id: "", model_id: modelId });
</script>

<template>
  <label class="flex min-w-0 flex-col gap-1">
    <span class="text-xs font-medium text-muted-foreground">{{ t("recordPage.filter.modelIdLabel") }}</span>
    <DropdownMenu>
      <DropdownMenuTrigger as-child>
        <Button variant="outline" class="h-9 w-full justify-between truncate px-3 font-normal">
          <span class="truncate">{{ label }}</span>
          <span class="text-xs text-muted-foreground">⌄</span>
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent class="w-72" align="start" :body-lock="false">
        <DropdownMenuItem @select="chooseProvider('')">
          {{ t("recordPage.filter.allModels") }}
        </DropdownMenuItem>
        <DropdownMenuSub v-for="provider in providers" :key="provider.value">
          <DropdownMenuSubTrigger @click="chooseProvider(provider.value)">
            <span class="truncate">{{ provider.label }}</span>
          </DropdownMenuSubTrigger>
          <DropdownMenuSubContent class="max-h-80 w-72 overflow-y-auto">
            <DropdownMenuItem @select="chooseProvider(provider.value)">
              {{ t("recordPage.filter.allProviderModels", { provider: provider.label }) }}
            </DropdownMenuItem>
            <DropdownMenuItem
              v-for="model in modelsFor(provider.value)"
              :key="model.value"
              @select="chooseModel(model.value)"
            >
              {{ model.label }}
            </DropdownMenuItem>
          </DropdownMenuSubContent>
        </DropdownMenuSub>
      </DropdownMenuContent>
    </DropdownMenu>
  </label>
</template>
