<template>
  <RequestPatchVariantManager
    :provider-id="providerId"
    :channel-type="channelType"
    :title="t('requestPatchVariant.providerTitle')"
  />
</template>

<script setup lang="ts">
import { useI18n } from "vue-i18n";
import RequestPatchVariantManager from "@/components/request-patch/RequestPatchVariantManager.vue";
import type { ChannelType } from "@/services/types";

defineProps<{
  providerId: number;
  channelType: ChannelType;
}>();

const { t } = useI18n();
</script>
