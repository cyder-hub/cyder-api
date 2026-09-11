<script setup lang="ts">
import { ref } from "vue";
import { useI18n } from "vue-i18n";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import type { RequestDiagnosticTimeline, RequestRecordDetail } from "@/services/types";
import RecordPatchPanel from "./RecordPatchPanel.vue";
import RecordTimelinePanel from "./RecordTimelinePanel.vue";
import RecordTransformPanel from "./RecordTransformPanel.vue";

defineProps<{
  detailLoading: boolean;
  detailError: string | null;
  record: RequestRecordDetail | null;
  diagnosticsLoading: boolean;
  diagnosticsError: string | null;
  diagnostics: RequestDiagnosticTimeline | null;
}>();
defineEmits<{ retryDetail: []; retryDiagnostics: [] }>();
const { t } = useI18n();
const section = ref("timeline");
</script>

<template>
  <Tabs v-model="section" class="min-h-0">
    <div class="border-b border-border px-4 py-3 sm:px-6">
      <TabsList class="w-full justify-start sm:w-auto">
        <TabsTrigger value="timeline">{{ t("recordPage.detail.tabs.timeline") }}</TabsTrigger>
        <TabsTrigger value="patch">{{ t("recordPage.detail.tabs.patch") }}</TabsTrigger>
        <TabsTrigger value="transform">{{ t("recordPage.detail.tabs.transform") }}</TabsTrigger>
      </TabsList>
    </div>
    <TabsContent value="timeline">
      <RecordTimelinePanel
        :detail-loading="detailLoading"
        :detail-error="detailError"
        :record="record"
        :diagnostics-loading="diagnosticsLoading"
        :diagnostics-error="diagnosticsError"
        :diagnostics="diagnostics"
        @retry-detail="$emit('retryDetail')"
        @retry-diagnostics="$emit('retryDiagnostics')"
      />
    </TabsContent>
    <TabsContent value="patch">
      <RecordPatchPanel :loading="diagnosticsLoading" :error="diagnosticsError" :diagnostics="diagnostics" @retry="$emit('retryDiagnostics')" />
    </TabsContent>
    <TabsContent value="transform">
      <RecordTransformPanel :loading="diagnosticsLoading" :error="diagnosticsError" :diagnostics="diagnostics" @retry="$emit('retryDiagnostics')" />
    </TabsContent>
  </Tabs>
</template>
