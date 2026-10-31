<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useAppI18n } from "@/i18n";
import { Skeleton } from "@/components/ui/skeleton";
import TokenAmount from "@/components/TokenAmount.vue";
import HelpHint from "@/components/HelpHint.vue";
import AdminReadNotice from "@/components/AdminReadNotice.vue";
import AdminMoneyAmounts from "@/components/AdminMoneyAmounts.vue";
import DashboardFxRates from "./DashboardFxRates.vue";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getStatisticsContext, getStatisticsOverview, getStatisticsToday, getStatisticsLifetime } from "@/services/statistics";
import { getCurrentFxRates } from "@/services/fxRates";
import { beginPageMeasurement } from "@/services/performance";
import { createAdminHomeState } from "@/composables/adminHomeBlocks";
import { ADMIN_MONEY_METRICS } from "@/utils/adminStatisticsPresentation";
import { formatIntegerString, formatRequestCount } from "@/utils/exactAmounts";
import { statisticsTimestamp } from "@/pages/account-statistics/statisticsPresentation";
import { buildHomeMetrics } from "../composables/homePresentation";

const {t,locale}=useAppI18n();
const revision=ref(0),verification=ref(accountVerificationState());
const blocked=()=>document.visibilityState!=="visible"||verification.value.pending||verification.value.failed;
const controller=createAdminHomeState({context:getStatisticsContext,overview:getStatisticsOverview,fx:getCurrentFxRates,today:getStatisticsToday,lifetime:getStatisticsLifetime,
  generation:currentAccountGeneration,blocked,beginMeasurement:()=>beginPageMeasurement("DASHBOARD"),
},()=>{revision.value++;});
const state=computed(()=>{revision.value;return {...controller.state};});
const visible=computed(()=>!verification.value.pending&&!verification.value.failed);
const overview=computed(()=>visible.value?state.value.overview.data:null);
const fx=computed(()=>visible.value?state.value.fx.data:null);
const summaries=computed(()=>(["today","lifetime"] as const).map(kind=>{
  const block=state.value[kind],data=visible.value?block.data:null;
  return {kind,block,data,rows:data?buildHomeMetrics(data.summary,kind==="lifetime"):[]};
}));
const resources=["providers","models","logical_models","rate_cards","users","user_groups"] as const;
const integer=(value:string)=>formatIntegerString(value,locale.value)!;
const loading=(status:string)=>!visible.value||["idle","loading","interrupted"].includes(status);
const hint=(kind:"today"|"lifetime")=>{
  const context=state.value.context.data;
  return [t(`adminStatistics.home.${kind}Help`),...(context?[context.timezone,statisticsTimestamp(context.server_time_ms,context.timezone)]:[])].join(" · ");
};
function visibilityChanged(){if(document.visibilityState!=="visible")controller.pause();else controller.resume();}
const stopScope=onAccountScopeChange(()=>controller.clear());
const stopVerification=onAccountVerificationChange(value=>{verification.value=value;if(value.pending||value.failed)controller.pause();else controller.resume();});
onMounted(()=>{document.addEventListener("visibilitychange",visibilityChanged);controller.resume();});
onBeforeUnmount(()=>{document.removeEventListener("visibilitychange",visibilityChanged);stopScope();stopVerification();controller.pause();});
</script>
<template>
  <div class="flex min-w-0 flex-col gap-6" data-admin-home>
    <section class="min-w-0 border-b border-border pb-6" data-home-resources>
      <h2 class="text-base font-semibold">{{t('adminStatistics.home.overview')}}</h2>
      <AdminReadNotice v-if="visible&&state.overview.status==='failure'" :issue="state.overview.issue" @retry="controller.retry('overview')" />
      <dl class="mt-4 grid min-w-0 grid-cols-2 gap-x-6 gap-y-4 sm:grid-cols-3 xl:grid-cols-4">
        <div v-for="key in resources" :key="key" class="min-w-0">
          <dt class="text-xs text-muted-foreground">{{t(`adminStatistics.home.resources.${key}`)}}</dt>
          <dd class="mt-1 break-words text-xl font-semibold tabular-nums" :data-home-resource="key">
            <span v-if="overview">{{integer(overview.resources[key])}}</span><Skeleton v-else-if="loading(state.overview.status)" class="h-7 w-16" />
            <span v-if="overview&&key==='users'" class="ml-2 text-xs font-normal text-muted-foreground">{{t('adminStatistics.home.enabledUsers',{count:integer(overview.resources.enabled_users)})}}</span>
          </dd>
        </div>
        <DashboardFxRates :rates="fx" :loading="loading(state.fx.status)" :issue="visible?state.fx.issue:null" @retry="controller.retry('fx')" />
      </dl>
    </section>
    <AdminReadNotice v-if="visible&&state.context.status==='failure'" :issue="state.context.issue" @retry="controller.retry('context')" />
    <section v-for="section in summaries" :key="section.kind" class="min-w-0 border-b border-border pb-6 last:border-b-0" :data-admin-home-block="section.kind">
      <div class="flex items-center gap-1.5"><h2 class="text-base font-semibold">{{t(`adminStatistics.home.${section.kind}`)}}</h2><HelpHint :label="t(`adminStatistics.home.${section.kind}`)" :content="hint(section.kind)" /></div>
      <AdminReadNotice v-if="visible&&section.block.status==='failure'" :issue="section.block.issue" @retry="controller.retry(section.kind)" />
      <div v-if="loading(section.block.status)" class="mt-4 grid min-w-0 grid-cols-2 gap-4 sm:grid-cols-4"><Skeleton v-for="index in 4" :key="index" class="h-8 w-24" /></div>
      <template v-if="section.data">
        <dl class="mt-4 grid min-w-0 grid-cols-2 gap-x-5 gap-y-4 sm:grid-cols-3 xl:grid-cols-6">
          <div v-for="row in section.rows" :key="row.key" class="min-w-0" :data-home-metric="row.key">
            <dt class="flex items-center gap-1 text-xs text-muted-foreground">{{t(row.label)}}<HelpHint v-if="row.partial" :label="t('adminStatistics.knownQuantity')" :content="t('adminStatistics.knownQuantity')" class="size-4" /></dt>
            <dd class="mt-1 break-words text-base font-semibold tabular-nums"><TokenAmount v-if="row.tokens&&row.value!==null" :value="row.value" /><span v-else>{{row.value===null?t(row.textKey??'adminStatistics.unknown'):row.key==='requests'?formatRequestCount(row.value,locale):row.value}}</span></dd>
          </div>
        </dl>
        <dl class="mt-5 grid min-w-0 grid-cols-1 gap-x-6 gap-y-4 sm:grid-cols-3">
          <div v-for="metric in ADMIN_MONEY_METRICS" :key="metric" class="min-w-0" :data-home-money="metric"><dt class="text-xs text-muted-foreground">{{t(`adminStatistics.money.${metric}`)}}</dt><dd class="mt-1 text-base font-semibold"><AdminMoneyAmounts :amounts="section.data.summary.money[metric]" /></dd></div>
        </dl>
      </template>
    </section>
  </div>
</template>
