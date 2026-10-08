<script setup lang="ts">
import { Collapsible, CollapsibleTrigger, CollapsibleContent } from "@/components/ui/collapsible";
import { ref } from "vue";
import ProviderRuntimeOverview from "@/components/ProviderRuntimeOverview.vue";
import { useI18n } from "vue-i18n";
import PageHeader from "@/components/PageHeader.vue";
import DashboardHomeOverview from "./components/DashboardHomeOverview.vue";

const { t } = useI18n();
const runtimeOpen=ref(window.location.hash==="#runtime");
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell space-y-6">
      <PageHeader :title="t('sidebar.dashboard')" />
      <DashboardHomeOverview />
      <Collapsible id="runtime" v-model:open="runtimeOpen" class="rounded-lg border border-border bg-background p-4">
        <CollapsibleTrigger class="text-sm font-semibold">{{ t('providerRuntimePage.title') }}</CollapsibleTrigger>
        <CollapsibleContent>
        <ProviderRuntimeOverview v-if="runtimeOpen" class="mt-4" />
      </CollapsibleContent>
      </Collapsible>
    </div>
  </div>
</template>
