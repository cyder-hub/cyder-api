<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { RouterLink } from "vue-router";
import { Copy, History } from "lucide-vue-next";
import { RouteName } from "@/router/route-names";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import TokenAmount from "@/components/TokenAmount.vue";
import HelpHint from "@/components/HelpHint.vue";
import SelfErrorNotice from "@/components/account/SelfErrorNotice.vue";
import SelfBalanceChanges from "./SelfBalanceChanges.vue";
import { useAppI18n } from "@/i18n";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange, onAccountVerificationChange } from "@/services/accountScope";
import { getSelfLifetime, getSelfOverview, getSelfToday } from "@/services/selfHome";
import { beginPageMeasurement } from "@/services/performance";
import { toastController } from "@/services/uiFeedback";
import { copyText } from "@/utils/clipboard";
import { formatAggregatePicoAmount, formatIntegerString, formatPicoAmountString, formatRequestCount } from "@/utils/exactAmounts";
import { personalCacheRatio, personalSuccessRate, personalTokenValue, personalWalletText } from "../personalStatisticsPresentation";
import { selfBaseUrls, type BaseKind } from "./homePresentation";
import { createSelfHomeState } from "./homeState";

const { t, locale } = useAppI18n();
const revision = ref(0), verification = ref(accountVerificationState());
const changesOpen = ref(false), baseKind = ref<BaseKind>("aggregate");
const readBlocked = () => document.visibilityState !== "visible" || verification.value.pending || verification.value.failed;
const controller = createSelfHomeState({ overview: getSelfOverview, today: getSelfToday, lifetime: getSelfLifetime,
  generation: currentAccountGeneration, blocked: readBlocked, beginMeasurement: () => beginPageMeasurement("SELF_HOME"),
}, () => { revision.value++; });
const state = computed(() => { revision.value; return { ...controller.state }; });
// Verification may retain the session while checking it. Hide every owned value meanwhile.
const visible = computed(() => !verification.value.pending && !verification.value.failed);
const overview = computed(() => visible.value ? state.value.overview.data : null);
const today = computed(() => visible.value ? state.value.today.data : null);
const lifetime = computed(() => visible.value ? state.value.lifetime.data : null);
const bases = computed(() => selfBaseUrls(overview.value?.browser_origin ?? null, typeof window === "undefined" ? "" : window.location.origin));
const selectedBase = computed(() => bases.value.find(base => base.kind === baseKind.value));
const integer = (value: number) => formatIntegerString(String(value), locale.value) ?? "/";
const requestCount = (value: string, complete: boolean) => complete ? formatRequestCount(value, locale.value) ?? "/" : t("selfHome.unknown");
const planText = computed(() => {
  const plan = overview.value?.credit_plan;
  if (!plan?.enabled) return t("selfHome.plan.none");
  return t(plan.mode === "FIXED_GRANT" ? "selfHome.plan.fixed" : "selfHome.plan.target", { interval: t(`selfCredit.intervals.${plan.interval}`), amount: formatPicoAmountString(plan.amount_picos) ?? "/", currency: t(overview.value?.currency === "CNY" ? "selfHome.plan.cny" : "selfHome.plan.usd") });
});
function homeTime(value: number, timezone?: string): string {
  try { return new Intl.DateTimeFormat(locale.value, { timeZone: timezone, dateStyle: "short", timeStyle: "short" }).format(new Date(value)); }
  catch { return "/"; }
}
const todayTokens = computed(() => today.value ? personalTokenValue(today.value.summary.total_tokens, today.value.summary.request_count, today.value.query_complete) : null);
const todayInput = computed(() => today.value ? personalTokenValue(today.value.input_tokens, today.value.summary.request_count, today.value.query_complete) : null);
const todayOutput = computed(() => today.value ? personalTokenValue(today.value.output_tokens, today.value.summary.request_count, today.value.query_complete) : null);
const successRate = computed(() => today.value ? personalSuccessRate(today.value.summary.success_count, today.value.summary.request_count, today.value.query_complete) : null);
const todayWallet = computed(() => today.value ? personalWalletText(today.value.summary.wallet, today.value.query_complete, t("selfHome.unknown")) : "/");
type UsageRow = { key: string; label: string; text?: string; tokenValue?: string | null; partial?: boolean };
const lifetimeRows = computed<UsageRow[]>(() => {
  const value = lifetime.value;
  if (!value) return (["requests", "totalTokens", "inputTokens", "outputTokens", "cacheRatio", "walletDebit"] as const).map(key => ({ key, label: t(`selfHome.${key}`) }));
  const token = (key: "totalTokens" | "inputTokens" | "outputTokens", source: typeof value.total_tokens | typeof value.input_tokens): UsageRow => {
    const result = personalTokenValue(source, value.request_count, value.query_complete);
    return { key, label: t(`selfHome.${key}`), tokenValue: result.value, partial: result.partial };
  };
  const ratio = personalCacheRatio(value.cache_ratio, value.query_complete);
  return [
    { key: "requests", label: t("selfHome.requests"), text: requestCount(value.request_count, value.query_complete) },
    token("totalTokens", value.total_tokens), token("inputTokens", value.input_tokens), token("outputTokens", value.output_tokens),
    ...(ratio === null ? [] : [{ key: "cacheRatio", label: t("selfHome.cacheRatio"), text: ratio }]),
    { key: "walletDebit", label: t("selfHome.walletDebit"), text: personalWalletText(value.wallet, value.query_complete, t("selfHome.unknown")) },
  ];
});
function visibilityChanged() { if (document.visibilityState !== "visible") controller.pause(); else controller.resume(); }
const stopScope = onAccountScopeChange(() => { controller.clear(); changesOpen.value = false; baseKind.value = "aggregate"; });
const stopVerification = onAccountVerificationChange(value => {
  verification.value = value;
  if (value.pending || value.failed) { controller.pause(); changesOpen.value = false; } else controller.resume();
});
onMounted(() => { document.addEventListener("visibilitychange", visibilityChanged); controller.resume(); });
onBeforeUnmount(() => { document.removeEventListener("visibilitychange", visibilityChanged); stopScope(); stopVerification(); controller.pause(); });
async function copyBase() {
  if (!selectedBase.value || !overview.value) return;
  const copied = await copyText(selectedBase.value.url);
  if (copied) toastController.success(t("selfHome.copied")); else toastController.error(t("selfHome.copyFailed"));
}
</script>

<template>
  <div class="app-page" data-self-home><div class="app-page-shell">
    <div class="grid min-w-0 gap-6 lg:grid-cols-2 lg:gap-x-8" data-self-home-top>
      <section class="order-1 min-w-0 border-b border-gray-100 pb-6" data-self-overview>
        <h2 class="text-base font-semibold text-gray-900">{{ t('selfHome.account') }}</h2>
        <SelfErrorNotice v-if="visible && state.overview.status === 'failure'" context="query" :reason="state.overview.reason" :title="t('selfHome.loadFailed')" retry-read @retry="controller.retry('overview')" />
        <dl v-if="overview" class="mt-4 grid grid-cols-2 gap-x-6 gap-y-4 text-sm">
          <div class="col-span-2"><dt class="text-xs text-gray-500">{{ t('selfHome.balance') }}</dt><dd class="mt-1 text-2xl font-semibold tabular-nums" data-self-balance>{{ formatAggregatePicoAmount(overview.balance_picos, overview.currency) }}</dd></div>
          <div class="col-span-2"><dt class="text-xs text-gray-500">{{ t('selfHome.features.creditPlan') }}</dt>
            <dd class="mt-1 flex flex-wrap items-center gap-1 text-sm" data-self-plan><span>{{ planText }}</span>
              <HelpHint v-if="overview.credit_plan?.enabled && overview.credit_plan.cap_amount_picos !== null" :label="t('selfCredit.cap')" :content="`${t('selfCredit.cap')}: ${formatPicoAmountString(overview.credit_plan.cap_amount_picos, overview.currency)}`" class="size-5" />
              <Button variant="ghost" size="icon" class="size-7 shrink-0 text-gray-500" :aria-label="t('selfHome.plan.changes')" data-self-plan-history @click="changesOpen = true"><History class="size-4" /></Button>
            </dd>
            <dd v-if="overview.credit_plan?.enabled && overview.credit_plan.next_scheduled_at !== null" class="mt-1 text-xs text-gray-500" data-self-plan-next>{{ t('selfCredit.nextSchedule') }} · {{ homeTime(overview.credit_plan.next_scheduled_at, overview.credit_plan.timezone) }}</dd>
          </div>
          <div><dt class="flex items-center gap-1 text-xs text-gray-500">{{ t('selfHome.rpm') }}<HelpHint :label="t('selfHome.sharedLimits')" :content="t('selfHome.sharedLimitsHelp')" class="size-4" /></dt><dd class="mt-1 tabular-nums">{{ overview.rate_limit_rpm === null ? t('selfHome.unlimited') : integer(overview.rate_limit_rpm) }}</dd></div>
          <div><dt class="text-xs text-gray-500">{{ t('selfHome.concurrency') }}</dt><dd class="mt-1 tabular-nums">{{ overview.max_concurrent_requests === null ? t('selfHome.unlimited') : integer(overview.max_concurrent_requests) }}</dd></div>
        </dl>
        <div v-else class="mt-4 grid grid-cols-2 gap-x-6 gap-y-4" data-self-overview-loading><div v-for="index in 4" :key="index"><Skeleton v-if="!visible || state.overview.status === 'loading' || state.overview.status === 'idle' || state.overview.status === 'interrupted'" class="h-8 w-28" /><span v-else>/</span></div></div>
      </section>

      <section class="order-2 min-w-0 border-b border-gray-100 pb-6 lg:order-3 lg:col-span-2" data-self-today>
        <div class="flex items-center gap-1"><h2 class="text-base font-semibold text-gray-900">{{ t('selfHome.todaySummary') }}</h2><HelpHint :label="t('selfHome.todaySummary')" :content="today ? `${t('selfHome.todayHelp')} ${today.timezone}` : t('selfHome.todayHelp')" /></div>
        <SelfErrorNotice v-if="visible && state.today.status === 'failure'" context="query" :reason="state.today.reason" :title="t('selfHome.loadFailed')" retry-read @retry="controller.retry('today')" />
        <dl class="mt-4 grid grid-cols-2 gap-x-5 gap-y-4 sm:grid-cols-4">
          <div data-self-today-metric="requests"><dt class="text-xs text-gray-500">{{ t('selfHome.requests') }}</dt><dd class="mt-1 text-lg font-semibold tabular-nums"><span v-if="today">{{ requestCount(today.summary.request_count, today.query_complete) }}</span><Skeleton v-else-if="!visible || state.today.status !== 'failure'" class="h-6 w-20" /><span v-else>/</span></dd></div>
          <div class="min-w-0" data-self-today-metric="tokens"><dt class="text-xs text-gray-500">{{ t('selfHome.totalTokens') }}</dt><dd class="mt-1 text-lg font-semibold tabular-nums"><template v-if="todayTokens?.value !== null && todayTokens"><TokenAmount :value="todayTokens.value" /></template><span v-else-if="today">{{ t('selfHome.unknown') }}</span><Skeleton v-else-if="!visible || state.today.status !== 'failure'" class="h-6 w-20" /><span v-else>/</span></dd>
            <dd v-if="today" class="mt-1 flex flex-wrap gap-x-3 gap-y-1 text-xs text-gray-500"><span>{{ t('selfHome.inputTokens') }} <template v-if="todayInput?.value !== null && todayInput"><TokenAmount :value="todayInput.value" /></template><span v-else>{{ t('selfHome.unknown') }}</span></span><span>{{ t('selfHome.outputTokens') }} <template v-if="todayOutput?.value !== null && todayOutput"><TokenAmount :value="todayOutput.value" /></template><span v-else>{{ t('selfHome.unknown') }}</span></span></dd>
          </div>
          <div data-self-today-metric="wallet"><dt class="text-xs text-gray-500">{{ t('selfHome.walletDebit') }}</dt><dd class="mt-1 break-words text-lg font-semibold tabular-nums"><span v-if="today">{{ todayWallet }}</span><Skeleton v-else-if="!visible || state.today.status !== 'failure'" class="h-6 w-24" /><span v-else>/</span></dd></div>
          <div data-self-today-metric="success"><dt class="flex items-center gap-1 text-xs text-gray-500">{{ t('selfHome.successRate') }}<HelpHint :label="t('selfHome.successRate')" :content="t('selfHome.successHelp')" class="size-4" /></dt><dd class="mt-1 text-lg font-semibold tabular-nums"><span v-if="today">{{ successRate ?? t(today.query_complete ? 'selfHome.noRequests' : 'selfHome.unknown') }}</span><Skeleton v-else-if="!visible || state.today.status !== 'failure'" class="h-6 w-20" /><span v-else>/</span></dd></div>
        </dl>
      </section>

      <section class="order-3 min-w-0 border-b border-gray-100 pb-6 lg:order-2" data-self-bases>
        <h2 class="text-base font-semibold text-gray-900">{{ t('selfHome.accessResources') }}</h2>
        <dl v-if="overview" class="mt-4 grid grid-cols-2 gap-x-6 gap-y-4 text-sm">
          <div><dt class="flex items-center gap-1 text-xs text-gray-500">{{ t('selfHome.features.activeKeys') }}<HelpHint :label="t('selfHome.keys')" :content="t('selfHome.features.keyCapacity', { count: overview.key_status.total, max: overview.max_keys_per_user })" class="size-4" /></dt><dd class="mt-1 tabular-nums"><RouterLink :to="{ name: RouteName.SelfKeys }" class="underline-offset-4 hover:underline">{{ integer(overview.key_status.active) }} / {{ integer(overview.key_status.total) }}</RouterLink></dd>
            <dd v-if="overview.key_status.expiring > 0" class="mt-1 text-xs text-gray-500"><RouterLink :to="{ name: RouteName.SelfKeys }" class="hover:underline">{{ t('selfHome.features.expiringKeys', { count: overview.key_status.expiring }) }}</RouterLink><HelpHint v-if="overview.key_status.next_expires_at !== null" :label="t('selfHome.features.nextExpiry')" :content="homeTime(overview.key_status.next_expires_at)" class="ml-1 size-4" /></dd>
          </div>
          <div><dt class="text-xs text-gray-500">{{ t('selfHome.resources') }}</dt><dd class="mt-1 tabular-nums">{{ t('selfHome.availableModelCount', { models: overview.visible_model_count }) }}</dd></div>
        </dl>
        <div v-else class="mt-4 grid grid-cols-2 gap-6"><Skeleton v-for="index in 2" v-if="!visible || state.overview.status !== 'failure'" :key="index" class="h-10 w-24" /></div>
        <div class="mt-5 flex items-center gap-1"><label id="self-base-label" class="text-xs text-gray-500">{{ t('selfHome.baseUrl') }}</label><HelpHint :label="t('selfHome.baseUrl')" :content="t('selfHome.responsesNote')" class="size-4" /></div>
        <Select v-model="baseKind"><SelectTrigger class="mt-1 w-full sm:w-52" aria-labelledby="self-base-label" data-self-base-select><SelectValue /></SelectTrigger><SelectContent><SelectItem v-for="base in bases" :key="base.kind" :value="base.kind">{{ t(`selfHome.base.${base.kind}`) }}</SelectItem></SelectContent></Select>
        <div class="mt-2 flex min-w-0 items-start gap-2 rounded-md border border-gray-200 px-3 py-2"><code class="min-w-0 flex-1 break-all text-xs leading-7" data-self-base-url>{{ overview ? selectedBase?.url ?? '/' : '/' }}</code><Button variant="ghost" size="icon-sm" :disabled="!overview || !selectedBase" :aria-label="t('selfHome.copy')" :data-copy-base="baseKind" @click="copyBase"><Copy class="size-4" /></Button></div>
      </section>

      <section class="order-4 min-w-0 lg:col-span-2" data-self-lifetime>
        <div class="flex items-center gap-1"><h2 class="text-base font-semibold text-gray-900">{{ t('selfHome.lifetimeUsage') }}</h2><HelpHint :label="t('selfHome.lifetimeUsage')" :content="t('selfHome.retainedHistoryHelp')" /></div>
        <SelfErrorNotice v-if="visible && state.lifetime.status === 'failure'" context="query" :reason="state.lifetime.reason" :title="t('selfHome.loadFailed')" retry-read @retry="controller.retry('lifetime')" />
        <dl class="mt-4 grid grid-cols-2 gap-x-5 gap-y-4 sm:grid-cols-3 xl:grid-cols-6">
          <div v-for="row in lifetimeRows" :key="row.key" class="min-w-0" :data-self-lifetime-metric="row.key"><dt class="flex items-center gap-1 text-xs text-gray-500">{{ row.label }}<HelpHint v-if="row.key === 'cacheRatio'" :label="row.label" :content="t('selfHome.cacheRatioHelp')" class="size-4" /></dt><dd class="mt-1 break-words text-sm font-semibold tabular-nums"><Skeleton v-if="!lifetime && (!visible || state.lifetime.status !== 'failure')" class="h-5 w-20" /><template v-else-if="row.tokenValue !== undefined && row.tokenValue !== null"><TokenAmount :value="row.tokenValue" /></template><span v-else>{{ row.text ?? (lifetime ? t('selfHome.unknown') : '/') }}</span></dd></div>
        </dl>
      </section>
    </div>
    <SelfBalanceChanges v-model:open="changesOpen" :currency="overview?.currency" :read-queue="controller.queue" :parent="controller.parent()" />
  </div></div>
</template>
