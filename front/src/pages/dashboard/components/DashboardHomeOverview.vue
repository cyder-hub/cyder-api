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
const headlineKeys = new Set(["requests", "success", "total"]);
const summaries=computed(()=>(["today","lifetime"] as const).map(kind=>{
  const block=state.value[kind],data=visible.value?block.data:null;
  const rows=data?buildHomeMetrics(data.summary,kind==="lifetime"):[];
  return {
    kind,
    block,
    data,
    rows,
    headline: rows.filter(row => headlineKeys.has(row.key)),
    details: rows.filter(row => !headlineKeys.has(row.key)),
  };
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
    <!-- System Resources & FX Rate Overview -->
    <section class="min-w-0" data-home-resources>
      <div class="flex items-center justify-between gap-2">
        <h2 class="text-sm font-semibold tracking-tight text-gray-900">
          {{ t('adminStatistics.home.overview') }}
        </h2>
      </div>

      <AdminReadNotice
        v-if="visible && state.overview.status === 'failure'"
        :issue="state.overview.issue"
        class="mt-3"
        @retry="controller.retry('overview')"
      />

      <dl
        class="mt-3 grid min-w-0 grid-cols-2 gap-px overflow-hidden rounded-xl border border-gray-200/90 bg-gray-100 sm:grid-cols-3 lg:grid-cols-4"
      >
        <div
          v-for="key in resources"
          :key="key"
          class="min-w-0 bg-white px-4 py-3.5 sm:px-5 sm:py-4"
        >
          <dt class="text-xs font-medium text-gray-500">
            {{ t(`adminStatistics.home.resources.${key}`) }}
          </dt>
          <dd
            class="mt-1.5 flex min-h-8 flex-wrap items-baseline gap-x-2 gap-y-1 break-words text-2xl leading-8 font-semibold tracking-tight text-gray-900 tabular-nums"
            :data-home-resource="key"
          >
            <span v-if="overview">{{ integer(overview.resources[key]) }}</span>
            <Skeleton v-else-if="loading(state.overview.status)" class="h-7 w-16" />
            <span v-else class="text-gray-400">/</span>
            <span
              v-if="overview && key === 'users'"
              class="inline-flex items-center rounded-full border border-emerald-200/70 bg-emerald-50 px-2 py-0.5 text-[11px] leading-4 font-medium text-emerald-700"
            >
              {{ t('adminStatistics.home.enabledUsers', { count: integer(overview.resources.enabled_users) }) }}
            </span>
          </dd>
        </div>

        <DashboardFxRates
          :rates="fx"
          :loading="loading(state.fx.status)"
          :issue="visible ? state.fx.issue : null"
          @retry="controller.retry('fx')"
        />
      </dl>
    </section>

    <AdminReadNotice
      v-if="visible && state.context.status === 'failure'"
      :issue="state.context.issue"
      @retry="controller.retry('context')"
    />

    <!-- Today & Lifetime Operational Blocks -->
    <section
      v-for="section in summaries"
      :key="section.kind"
      class="min-w-0"
      :data-admin-home-block="section.kind"
    >
      <div class="flex items-center gap-1.5">
        <h2 class="text-sm font-semibold tracking-tight text-gray-900">
          {{ t(`adminStatistics.home.${section.kind}`) }}
        </h2>
        <HelpHint
          :label="t(`adminStatistics.home.${section.kind}`)"
          :content="hint(section.kind)"
        />
      </div>

      <AdminReadNotice
        v-if="visible && section.block.status === 'failure'"
        :issue="section.block.issue"
        class="mt-3"
        @retry="controller.retry(section.kind)"
      />

      <!-- Zero-Jump Card Skeleton -->
      <div
        v-if="loading(section.block.status)"
        class="mt-3 overflow-hidden rounded-xl border border-gray-200/90 bg-white"
      >
        <div
          class="grid gap-px bg-gray-100"
          :class="section.kind === 'today' ? 'grid-cols-2 sm:grid-cols-3' : 'grid-cols-2'"
        >
          <div
            v-for="index in (section.kind === 'today' ? 3 : 2)"
            :key="index"
            class="bg-white px-4 py-4 sm:px-5"
          >
            <Skeleton class="h-3.5 w-20" />
            <Skeleton class="mt-2 h-7 w-24" />
          </div>
        </div>
        <div class="grid grid-cols-1 gap-px border-t border-gray-100 bg-gray-100 sm:grid-cols-3">
          <div v-for="index in 3" :key="index" class="bg-gray-50/50 px-4 py-3.5 sm:px-5">
            <Skeleton class="h-3.5 w-16" />
            <Skeleton class="mt-2 h-5 w-28" />
          </div>
        </div>
        <div class="border-t border-gray-100 bg-white px-4 py-3 sm:px-5">
          <div class="grid grid-cols-2 gap-x-5 gap-y-2.5 sm:grid-cols-3 lg:grid-cols-6">
            <div v-for="index in (section.kind === 'today' ? 6 : 3)" :key="index" class="space-y-1.5">
              <Skeleton class="h-3 w-16" />
              <Skeleton class="h-4 w-14" />
            </div>
          </div>
        </div>
      </div>

      <!-- Loaded Summary Card -->
      <div
        v-else-if="section.data"
        class="mt-3 overflow-hidden rounded-xl border border-gray-200/90 bg-white"
      >
        <!-- Tier 1: Primary Headline KPIs -->
        <dl
          class="grid min-w-0 grid-cols-2 gap-px bg-gray-100"
          :class="section.headline.length >= 3 ? 'sm:grid-cols-3' : 'sm:grid-cols-2'"
        >
          <div
            v-for="(row, index) in section.headline"
            :key="row.key"
            class="min-w-0 bg-white px-4 py-4 sm:px-5"
            :class="section.headline.length === 3 && index === 2 && 'col-span-2 sm:col-span-1'"
            :data-home-metric="row.key"
          >
            <dt class="flex items-center gap-1 text-xs font-medium text-gray-500">
              <span>{{ t(row.label) }}</span>
              <HelpHint
                v-if="row.partial"
                :label="t('adminStatistics.knownQuantity')"
                :content="t('adminStatistics.knownQuantity')"
                class="size-4"
              />
            </dt>
            <dd class="mt-1.5 flex min-h-8 items-center break-words text-2xl leading-8 font-semibold tracking-tight text-gray-900 tabular-nums">
              <TokenAmount v-if="row.tokens && row.value !== null" :value="row.value" />
              <span v-else>{{
                row.value === null
                  ? t(row.textKey ?? 'adminStatistics.unknown')
                  : row.key === 'requests'
                    ? formatRequestCount(row.value, locale)
                    : row.value
              }}</span>
            </dd>
          </div>
        </dl>

        <!-- Tier 2: Money Breakdown (Pricing / Cost / Wallet) -->
        <dl class="grid min-w-0 grid-cols-1 gap-px border-t border-gray-100 bg-gray-100 sm:grid-cols-3">
          <div
            v-for="metric in ADMIN_MONEY_METRICS"
            :key="metric"
            class="min-w-0 bg-gray-50/50 px-4 py-3.5 sm:px-5"
            :data-home-money="metric"
          >
            <dt class="text-xs font-medium text-gray-500">
              {{ t(`adminStatistics.money.${metric}`) }}
            </dt>
            <dd class="mt-1 text-base font-semibold text-gray-900">
              <AdminMoneyAmounts :amounts="section.data.summary.money[metric]" />
            </dd>
          </div>
        </dl>

        <!-- Tier 3: Token & Cache Details Strip -->
        <dl
          v-if="section.details.length"
          class="grid min-w-0 grid-cols-2 gap-x-5 gap-y-3 border-t border-gray-100 bg-white px-4 py-3.5 sm:grid-cols-3 sm:px-5 lg:grid-cols-6"
        >
          <div
            v-for="row in section.details"
            :key="row.key"
            class="min-w-0"
            :data-home-metric="row.key"
          >
            <dt class="flex items-center gap-1 text-[11px] leading-4 text-gray-500">
              <span>{{ t(row.label) }}</span>
              <HelpHint
                v-if="row.partial"
                :label="t('adminStatistics.knownQuantity')"
                :content="t('adminStatistics.knownQuantity')"
                class="size-4"
              />
            </dt>
            <dd class="mt-0.5 break-words text-xs leading-5 font-semibold text-gray-900 tabular-nums">
              <TokenAmount v-if="row.tokens && row.value !== null" :value="row.value" />
              <span v-else>{{ row.value === null ? t(row.textKey ?? 'adminStatistics.unknown') : row.value }}</span>
            </dd>
          </div>
        </dl>
      </div>
    </section>
  </div>
</template>
