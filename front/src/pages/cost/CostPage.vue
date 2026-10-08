<script setup lang="ts">
import {useI18n} from 'vue-i18n';
import PageHeader from '@/components/PageHeader.vue';
import CostAnalysisMaintenance from '@/components/CostAnalysisMaintenance.vue';
const {t}=useI18n();
</script>
<template><div class="app-page"><div class="app-page-shell space-y-6"><PageHeader :title="t('costPage.title')" /><CostAnalysisMaintenance /></div></div></template>
