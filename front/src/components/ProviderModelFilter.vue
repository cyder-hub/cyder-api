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

interface ProviderModelOption {
  value: string;
  label: string;
  providerId?: string;
  deleted?: boolean;
}

const props = defineProps<{
  providerId: string;
  modelId: string;
  providers: ProviderModelOption[];
  models: ProviderModelOption[];
  filterLabel?: string;
  allModelsLabel?: string;
  allProviderModelsLabel?: (provider: string) => string;
  deletedLabel?: string;
}>();
const emit = defineEmits<{
  select: [filters: { provider_id: string; model_id: string }];
}>();
const { t } = useI18n();

const allLabel = computed(() => props.allModelsLabel ?? t("recordPage.filter.allModels"));
const title = computed(() => props.filterLabel ?? t("recordPage.filter.modelIdLabel"));
const label = computed(() => {
  const model = props.models.find((item) => item.value === props.modelId);
  if (model) return model.label;
  const provider = props.providers.find((item) => item.value === props.providerId);
  return provider?.label ?? allLabel.value;
});
const modelsFor = (providerId: string) =>
  props.models.filter((model) => model.providerId === providerId);
const ungroupedModels = computed(() =>
  props.models.filter((model) =>
    !model.providerId || !props.providers.some((provider) => provider.value === model.providerId)),
);
const providerAllLabel = (provider: string) =>
  props.allProviderModelsLabel?.(provider)
  ?? t("recordPage.filter.allProviderModels", { provider });
const chooseProvider = (providerId: string) =>
  emit("select", { provider_id: providerId, model_id: "" });
const chooseModel = (modelId: string) =>
  emit("select", { provider_id: "", model_id: modelId });
</script>

<template>
  <label class="flex min-w-0 flex-col gap-1">
    <span class="text-xs font-medium text-muted-foreground">{{ title }}</span>
    <DropdownMenu>
      <DropdownMenuTrigger as-child>
        <Button variant="outline" class="h-9 w-full justify-between truncate px-3 font-normal">
          <span class="truncate">{{ label }}</span>
          <span class="text-xs text-muted-foreground">⌄</span>
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent class="max-h-80 w-72 max-w-[calc(100vw-1rem)] overflow-y-auto" align="start" :body-lock="false">
        <DropdownMenuItem @select="chooseProvider('')">{{ allLabel }}</DropdownMenuItem>
        <DropdownMenuSub v-for="provider in providers" :key="provider.value">
          <DropdownMenuSubTrigger @click="chooseProvider(provider.value)">
            <span class="truncate">{{ provider.label }}</span>
            <span v-if="provider.deleted && deletedLabel" class="ml-1 text-xs text-muted-foreground">{{ deletedLabel }}</span>
          </DropdownMenuSubTrigger>
          <DropdownMenuSubContent class="max-h-80 w-72 max-w-[calc(100vw-1rem)] overflow-y-auto">
            <DropdownMenuItem @select="chooseProvider(provider.value)">
              {{ providerAllLabel(provider.label) }}
            </DropdownMenuItem>
            <DropdownMenuItem
              v-for="model in modelsFor(provider.value)"
              :key="model.value"
              @select="chooseModel(model.value)"
            >
              <span class="truncate">{{ model.label }}</span>
              <span v-if="model.deleted && deletedLabel" class="ml-1 text-xs text-muted-foreground">{{ deletedLabel }}</span>
            </DropdownMenuItem>
          </DropdownMenuSubContent>
        </DropdownMenuSub>
        <DropdownMenuItem v-for="model in ungroupedModels" :key="`ungrouped-${model.value}`" @select="chooseModel(model.value)">
          <span class="truncate">{{ model.label }}</span>
          <span v-if="model.deleted && deletedLabel" class="ml-1 text-xs text-muted-foreground">{{ deletedLabel }}</span>
        </DropdownMenuItem>
      </DropdownMenuContent>
    </DropdownMenu>
  </label>
</template>
