<template>
  <RequestPatchVariantManager
    :provider-id="providerId"
    :model-id="modelId"
    :channel-type="channelType"
    :title="t('requestPatchVariant.modelTitle')"
  />
</template>

<script setup lang="ts">
import { useI18n } from "vue-i18n";
import RequestPatchVariantManager from "@/components/request-patch/RequestPatchVariantManager.vue";
import type { ChannelType } from "@/services/types";

defineProps<{
  providerId: number;
  modelId: number;
  channelType: ChannelType;
}>();

const { t } = useI18n();
</script>
