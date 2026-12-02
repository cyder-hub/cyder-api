<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { RouterLink } from "vue-router";
import { Check, Copy, History } from "lucide-vue-next";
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
const revision = ref(0);
const verification = ref(accountVerificationState());
const changesOpen = ref(false);
const baseKind = ref<BaseKind>("aggregate");
const copied = ref(false);
let copyResetTimer: ReturnType<typeof setTimeout> | undefined;

const readBlocked = () => document.visibilityState !== "visible" || verification.value.pending || verification.value.failed;
const controller = createSelfHomeState(
  {
    overview: getSelfOverview,
    today: getSelfToday,
    lifetime: getSelfLifetime,
    generation: currentAccountGeneration,
    blocked: readBlocked,
    beginMeasurement: () => beginPageMeasurement("SELF_HOME"),
  },
  () => {
    revision.value++;
  },
);
const state = computed(() => {
  revision.value;
  return { ...controller.state };
});
// Verification may retain the session while checking it. Hide every owned value meanwhile.
const visible = computed(() => !verification.value.pending && !verification.value.failed);
const overview = computed(() => (visible.value ? state.value.overview.data : null));
const today = computed(() => (visible.value ? state.value.today.data : null));
const lifetime = computed(() => (visible.value ? state.value.lifetime.data : null));
const overviewLoading = computed(() => !overview.value && (!visible.value || state.value.overview.status !== "failure"));
const todayLoading = computed(() => !today.value && (!visible.value || state.value.today.status !== "failure"));
const lifetimeLoading = computed(() => !lifetime.value && (!visible.value || state.value.lifetime.status !== "failure"));

const bases = computed(() => selfBaseUrls(overview.value?.browser_origin ?? null, typeof window === "undefined" ? "" : window.location.origin));
const selectedBase = computed(() => bases.value.find((base) => base.kind === baseKind.value));
const integer = (value: number) => formatIntegerString(String(value), locale.value) ?? "/";
const requestCount = (value: string, complete: boolean) => (complete ? formatRequestCount(value, locale.value) ?? "/" : t("selfHome.unknown"));
const planText = computed(() => {
  const plan = overview.value?.credit_plan;
  if (!plan?.enabled) return t("selfHome.plan.none");
  return t(plan.mode === "FIXED_GRANT" ? "selfHome.plan.fixed" : "selfHome.plan.target", {
    interval: t(`selfCredit.intervals.${plan.interval}`),
    amount: formatPicoAmountString(plan.amount_picos) ?? "/",
    currency: t(overview.value?.currency === "CNY" ? "selfHome.plan.cny" : "selfHome.plan.usd"),
  });
});

function homeTime(value: number, timezone?: string): string {
  try {
    return new Intl.DateTimeFormat(locale.value, { timeZone: timezone, dateStyle: "short", timeStyle: "short" }).format(new Date(value));
  } catch {
    return "/";
  }
}

const todayTokens = computed(() => (today.value ? personalTokenValue(today.value.summary.total_tokens, today.value.summary.request_count, today.value.query_complete) : null));
const todayInput = computed(() => (today.value ? personalTokenValue(today.value.input_tokens, today.value.summary.request_count, today.value.query_complete) : null));
const todayOutput = computed(() => (today.value ? personalTokenValue(today.value.output_tokens, today.value.summary.request_count, today.value.query_complete) : null));
const successRate = computed(() => (today.value ? personalSuccessRate(today.value.summary.success_count, today.value.summary.request_count, today.value.query_complete) : null));
const todayWallet = computed(() => (today.value ? personalWalletText(today.value.summary.wallet, today.value.query_complete, t("selfHome.unknown")) : "/"));

type UsageRow = { key: string; label: string; text?: string; tokenValue?: string | null; partial?: boolean };
const lifetimeRows = computed<UsageRow[]>(() => {
  const value = lifetime.value;
  if (!value) {
    return (["requests", "totalTokens", "inputTokens", "outputTokens", "cacheRatio", "walletDebit"] as const).map((key) => ({
      key,
      label: t(`selfHome.${key}`),
    }));
  }
  const token = (key: "totalTokens" | "inputTokens" | "outputTokens", source: typeof value.total_tokens | typeof value.input_tokens): UsageRow => {
    const result = personalTokenValue(source, value.request_count, value.query_complete);
    return { key, label: t(`selfHome.${key}`), tokenValue: result.value, partial: result.partial };
  };
  const ratio = personalCacheRatio(value.cache_ratio, value.query_complete);
  return [
    { key: "requests", label: t("selfHome.requests"), text: requestCount(value.request_count, value.query_complete) },
    token("totalTokens", value.total_tokens),
    token("inputTokens", value.input_tokens),
    token("outputTokens", value.output_tokens),
    ...(ratio === null ? [] : [{ key: "cacheRatio", label: t("selfHome.cacheRatio"), text: ratio }]),
    { key: "walletDebit", label: t("selfHome.walletDebit"), text: personalWalletText(value.wallet, value.query_complete, t("selfHome.unknown")) },
  ];
});

function visibilityChanged() {
  if (document.visibilityState !== "visible") controller.pause();
  else controller.resume();
}

const stopScope = onAccountScopeChange(() => { controller.clear(); changesOpen.value = false; baseKind.value = "aggregate"; copied.value = false; clearTimeout(copyResetTimer); });
const stopVerification = onAccountVerificationChange((value) => {
  verification.value = value;
  if (value.pending || value.failed) {
    controller.pause();
    changesOpen.value = false;
  } else {
    controller.resume();
  }
});

onMounted(() => {
  document.addEventListener("visibilitychange", visibilityChanged);
  controller.resume();
});
onBeforeUnmount(() => {
  document.removeEventListener("visibilitychange", visibilityChanged);
  clearTimeout(copyResetTimer);
  stopScope();
  stopVerification();
  controller.pause();
});

async function copyBase() {
  if (!selectedBase.value || !overview.value) return;
  const ok = await copyText(selectedBase.value.url);
  if (ok) {
    copied.value = true;
    clearTimeout(copyResetTimer);
    copyResetTimer = setTimeout(() => {
      copied.value = false;
    }, 1500);
    toastController.success(t("selfHome.copied"));
  } else {
    toastController.error(t("selfHome.copyFailed"));
  }
}
</script>

<template>
  <div class="app-page" data-self-home>
    <div class="app-page-shell">
      <div class="grid min-w-0 gap-y-7 lg:grid-cols-12 lg:gap-x-10" data-self-home-top>
        <!-- Account & Credit -->
        <section
          class="order-1 min-w-0 border-b border-gray-100 pb-7 lg:col-span-6 lg:border-b-0 lg:pb-0"
          data-self-overview
        >
          <div class="flex min-h-8 items-center justify-between gap-3">
            <h2 class="text-sm font-semibold tracking-tight text-gray-900">{{ t('selfHome.account') }}</h2>
            <Button
              v-if="overview"
              variant="ghost"
              size="sm"
              class="-mr-2 h-8 gap-1.5 px-2.5 text-xs font-medium text-gray-500 hover:bg-gray-100/80 hover:text-gray-900"
              :aria-label="t('selfHome.plan.changes')"
              data-self-plan-history
              @click="changesOpen = true"
            >
              <History class="size-3.5" />
              <span>{{ t('selfHome.plan.changes') }}</span>
            </Button>
            <Skeleton v-else-if="overviewLoading" class="h-7 w-24 rounded-md" />
          </div>

          <SelfErrorNotice
            v-if="visible && state.overview.status === 'failure'"
            context="query"
            :reason="state.overview.reason"
            :title="t('selfHome.loadFailed')"
            retry-read
            class="mt-4"
            @retry="controller.retry('overview')"
          />

          <dl class="mt-4">
            <dt class="text-xs font-medium leading-4 text-gray-500">{{ t('selfHome.balance') }}</dt>
            <dd
              class="mt-1.5 flex min-h-9 items-center text-3xl leading-9 font-semibold tracking-tight text-gray-900 tabular-nums sm:text-[2rem]"
              data-self-balance
            >
              <template v-if="overview">{{ formatAggregatePicoAmount(overview.balance_picos, overview.currency) }}</template>
              <Skeleton v-else-if="overviewLoading" class="h-8 w-44" />
              <span v-else class="text-gray-400">/</span>
            </dd>
          </dl>

          <dl class="mt-5 grid grid-cols-2 gap-x-6 gap-y-4 border-t border-gray-100 pt-4 text-sm">
            <div class="col-span-2 min-w-0">
              <dt class="text-xs leading-4 text-gray-500">{{ t('selfHome.features.creditPlan') }}</dt>
              <dd
                class="mt-1 flex min-h-5 flex-wrap items-center gap-1.5 text-sm leading-5 font-medium"
                :class="overview?.credit_plan?.enabled ? 'text-gray-900' : 'text-gray-500'"
                data-self-plan
              >
                <template v-if="overview">
                  <span>{{ planText }}</span>
                  <HelpHint
                    v-if="overview.credit_plan?.enabled && overview.credit_plan.cap_amount_picos !== null"
                    :label="t('selfCredit.cap')"
                    :content="`${t('selfCredit.cap')}: ${formatPicoAmountString(overview.credit_plan.cap_amount_picos, overview.currency)}`"
                    class="size-4"
                  />
                </template>
                <Skeleton v-else-if="overviewLoading" class="h-4 w-36" />
                <span v-else class="text-gray-400">/</span>
              </dd>
              <dd
                v-if="overview?.credit_plan?.enabled && overview.credit_plan.next_scheduled_at !== null"
                class="mt-1 text-xs leading-4 text-gray-500 tabular-nums"
                data-self-plan-next
              >
                {{ t('selfCredit.nextSchedule') }} · {{ homeTime(overview.credit_plan.next_scheduled_at, overview.credit_plan.timezone) }}
              </dd>
            </div>

            <div class="min-w-0">
              <dt class="flex min-h-4 items-center gap-1 text-xs leading-4 text-gray-500">
                <span>{{ t('selfHome.rpm') }}</span>
                <HelpHint :label="t('selfHome.sharedLimits')" :content="t('selfHome.sharedLimitsHelp')" class="size-4" />
              </dt>
              <dd class="mt-1 flex min-h-5 items-center text-sm leading-5 font-semibold text-gray-900 tabular-nums">
                <template v-if="overview">{{ overview.rate_limit_rpm === null ? t('selfHome.unlimited') : integer(overview.rate_limit_rpm) }}</template>
                <Skeleton v-else-if="overviewLoading" class="h-4 w-20" />
                <span v-else class="text-gray-400">/</span>
              </dd>
            </div>

            <div class="min-w-0">
              <dt class="flex min-h-4 items-center text-xs leading-4 text-gray-500">{{ t('selfHome.concurrency') }}</dt>
              <dd class="mt-1 flex min-h-5 items-center text-sm leading-5 font-semibold text-gray-900 tabular-nums">
                <template v-if="overview">{{ overview.max_concurrent_requests === null ? t('selfHome.unlimited') : integer(overview.max_concurrent_requests) }}</template>
                <Skeleton v-else-if="overviewLoading" class="h-4 w-20" />
                <span v-else class="text-gray-400">/</span>
              </dd>
            </div>
          </dl>
        </section>

        <!-- Unified Usage Area: Primary Today + Compact Retained Strip -->
        <div
          class="order-2 min-w-0 lg:order-3 lg:col-span-12 lg:border-t lg:border-gray-100 lg:pt-7"
          data-self-usage-group
        >
          <section class="min-w-0" data-self-today>
            <div class="flex items-center gap-1.5">
              <h2 class="text-sm font-semibold tracking-tight text-gray-900">{{ t('selfHome.todaySummary') }}</h2>
              <HelpHint
                :label="t('selfHome.todaySummary')"
                :content="today ? `${t('selfHome.todayHelp')}\n${today.timezone}` : t('selfHome.todayHelp')"
              />
            </div>

            <SelfErrorNotice
              v-if="visible && state.today.status === 'failure'"
              context="query"
              :reason="state.today.reason"
              :title="t('selfHome.loadFailed')"
              retry-read
              class="mt-4"
              @retry="controller.retry('today')"
            />

            <dl class="mt-4 grid min-w-0 grid-cols-2 gap-x-6 gap-y-5 sm:grid-cols-4 sm:gap-x-0 sm:divide-x sm:divide-gray-100">
              <div class="min-w-0 sm:pr-6" data-self-today-metric="requests">
                <dt class="text-xs font-medium leading-4 text-gray-500">{{ t('selfHome.requests') }}</dt>
                <dd class="mt-1.5 flex min-h-8 items-center text-2xl leading-8 font-semibold tracking-tight text-gray-900 tabular-nums">
                  <span v-if="today">{{ requestCount(today.summary.request_count, today.query_complete) }}</span>
                  <Skeleton v-else-if="todayLoading" class="h-7 w-20" />
                  <span v-else class="text-gray-400">/</span>
                </dd>
              </div>

              <div class="min-w-0 sm:px-6" data-self-today-metric="tokens">
                <dt class="text-xs font-medium leading-4 text-gray-500">{{ t('selfHome.totalTokens') }}</dt>
                <dd class="mt-1.5 flex min-h-8 items-center text-2xl leading-8 font-semibold tracking-tight text-gray-900 tabular-nums">
                  <template v-if="todayTokens?.value !== null && todayTokens">
                    <TokenAmount :value="todayTokens.value" />
                  </template>
                  <span v-else-if="today">{{ t('selfHome.unknown') }}</span>
                  <Skeleton v-else-if="todayLoading" class="h-7 w-24" />
                  <span v-else class="text-gray-400">/</span>
                </dd>
                <dd
                  v-if="today || todayLoading"
                  class="mt-1.5 flex min-h-4 flex-wrap items-center gap-x-3 gap-y-0.5 text-xs leading-4 text-gray-500 tabular-nums"
                >
                  <template v-if="today">
                    <span>
                      {{ t('selfHome.inputTokens') }}
                      <template v-if="todayInput?.value !== null && todayInput">
                        <TokenAmount :value="todayInput.value" class="font-medium text-gray-700" />
                      </template>
                      <span v-else>{{ t('selfHome.unknown') }}</span>
                    </span>
                    <span>
                      {{ t('selfHome.outputTokens') }}
                      <template v-if="todayOutput?.value !== null && todayOutput">
                        <TokenAmount :value="todayOutput.value" class="font-medium text-gray-700" />
                      </template>
                      <span v-else>{{ t('selfHome.unknown') }}</span>
                    </span>
                  </template>
                  <Skeleton v-else class="h-3.5 w-36" />
                </dd>
              </div>

              <div class="min-w-0 sm:px-6" data-self-today-metric="wallet">
                <dt class="text-xs font-medium leading-4 text-gray-500">{{ t('selfHome.walletDebit') }}</dt>
                <dd class="mt-1.5 flex min-h-8 items-center break-words text-2xl leading-8 font-semibold tracking-tight text-gray-900 tabular-nums">
                  <span v-if="today">{{ todayWallet }}</span>
                  <Skeleton v-else-if="todayLoading" class="h-7 w-24" />
                  <span v-else class="text-gray-400">/</span>
                </dd>
              </div>

              <div class="min-w-0 sm:pl-6" data-self-today-metric="success">
                <dt class="flex min-h-4 items-center gap-1 text-xs font-medium leading-4 text-gray-500">
                  <span>{{ t('selfHome.successRate') }}</span>
                  <HelpHint :label="t('selfHome.successRate')" :content="t('selfHome.successHelp')" class="size-4" />
                </dt>
                <dd class="mt-1.5 flex min-h-8 items-center text-2xl leading-8 font-semibold tracking-tight text-gray-900 tabular-nums">
                  <span v-if="today">{{ successRate ?? t(today.query_complete ? 'selfHome.noRequests' : 'selfHome.unknown') }}</span>
                  <Skeleton v-else-if="todayLoading" class="h-7 w-20" />
                  <span v-else class="text-gray-400">/</span>
                </dd>
              </div>
            </dl>
          </section>

          <section
            class="mt-5 min-w-0 rounded-lg border border-gray-100 bg-gray-50/70 px-4 py-3.5 sm:px-5"
            data-self-lifetime
          >
            <div class="flex items-center gap-1">
              <h2 class="text-xs font-medium text-gray-500">{{ t('selfHome.lifetimeUsage') }}</h2>
              <HelpHint :label="t('selfHome.lifetimeUsage')" :content="t('selfHome.retainedHistoryHelp')" class="size-4" />
            </div>

            <SelfErrorNotice
              v-if="visible && state.lifetime.status === 'failure'"
              context="query"
              :reason="state.lifetime.reason"
              :title="t('selfHome.loadFailed')"
              retry-read
              class="mt-3"
              @retry="controller.retry('lifetime')"
            />

            <dl class="mt-3 grid min-w-0 grid-cols-2 gap-x-5 gap-y-3 sm:grid-cols-3 xl:grid-cols-6">
              <div
                v-for="row in lifetimeRows"
                :key="row.key"
                class="min-w-0"
                :data-self-lifetime-metric="row.key"
              >
                <dt class="flex min-h-4 items-center gap-1 text-[11px] leading-4 text-gray-500">
                  <span>{{ row.label }}</span>
                  <HelpHint
                    v-if="row.key === 'cacheRatio'"
                    :label="row.label"
                    :content="t('selfHome.cacheRatioHelp')"
                    class="size-4"
                  />
                </dt>
                <dd class="mt-0.5 flex min-h-5 items-center break-words text-sm leading-5 font-semibold text-gray-800 tabular-nums">
                  <Skeleton v-if="lifetimeLoading" class="h-4 w-16" />
                  <template v-else-if="row.tokenValue !== undefined && row.tokenValue !== null">
                    <TokenAmount :value="row.tokenValue" />
                  </template>
                  <span v-else>{{ row.text ?? (lifetime ? t('selfHome.unknown') : '/') }}</span>
                </dd>
              </div>
            </dl>
          </section>
        </div>

        <!-- Access & Resources -->
        <section
          class="order-3 min-w-0 border-t border-gray-100 pt-7 lg:order-2 lg:col-span-6 lg:border-t-0 lg:border-l lg:border-gray-100 lg:pt-0 lg:pl-10"
          data-self-bases
        >
          <div class="flex min-h-8 items-center">
            <h2 class="text-sm font-semibold tracking-tight text-gray-900">{{ t('selfHome.accessResources') }}</h2>
          </div>

          <dl class="mt-4 grid grid-cols-2 gap-x-6 gap-y-4">
            <div class="min-w-0">
              <dt class="flex min-h-4 items-center gap-1 text-xs font-medium leading-4 text-gray-500">
                <span>{{ t('selfHome.features.activeKeys') }}</span>
                <HelpHint
                  v-if="overview"
                  :label="t('selfHome.keys')"
                  :content="t('selfHome.features.keyCapacity', { count: overview.key_status.total, max: overview.max_keys_per_user })"
                  class="size-4"
                />
              </dt>
              <dd class="mt-1.5 flex min-h-7 items-center text-xl leading-7 font-semibold tracking-tight text-gray-900 tabular-nums">
                <RouterLink
                  v-if="overview"
                  :to="{ name: RouteName.SelfKeys }"
                  class="underline-offset-4 transition-colors hover:text-gray-600 hover:underline"
                >
                  {{ integer(overview.key_status.active) }}
                  <span class="mx-0.5 text-sm font-normal text-gray-400">/</span>
                  <span class="text-sm font-normal text-gray-500">{{ integer(overview.key_status.total) }}</span>
                </RouterLink>
                <Skeleton v-else-if="overviewLoading" class="h-6 w-16" />
                <span v-else class="text-gray-400">/</span>
              </dd>
              <dd v-if="overview && overview.key_status.expiring > 0" class="mt-1 flex items-center gap-1 text-xs leading-4 text-amber-700">
                <RouterLink :to="{ name: RouteName.SelfKeys }" class="hover:underline">
                  {{ t('selfHome.features.expiringKeys', { count: overview.key_status.expiring }) }}
                </RouterLink>
                <HelpHint
                  v-if="overview.key_status.next_expires_at !== null"
                  :label="t('selfHome.features.nextExpiry')"
                  :content="homeTime(overview.key_status.next_expires_at)"
                  class="size-4"
                />
              </dd>
            </div>

            <div class="min-w-0">
              <dt class="flex min-h-4 items-center text-xs font-medium leading-4 text-gray-500">{{ t('selfHome.resources') }}</dt>
              <dd class="mt-1.5 flex min-h-7 items-center text-xl leading-7 font-semibold tracking-tight text-gray-900 tabular-nums">
                <template v-if="overview">{{ t('selfHome.availableModelCount', { models: overview.visible_model_count }) }}</template>
                <Skeleton v-else-if="overviewLoading" class="h-6 w-32" />
                <span v-else class="text-gray-400">/</span>
              </dd>
            </div>
          </dl>

          <div class="mt-5 border-t border-gray-100 pt-4">
            <div class="flex items-center gap-1">
              <label id="self-base-label" class="text-xs font-medium text-gray-500">{{ t('selfHome.baseUrl') }}</label>
              <HelpHint :label="t('selfHome.baseUrl')" :content="t('selfHome.responsesNote')" class="size-4" />
            </div>

            <div class="mt-2 flex min-w-0 flex-col gap-2 sm:flex-row sm:items-stretch">
              <Select v-model="baseKind">
                <SelectTrigger
                  class="w-full shrink-0 bg-white transition-colors hover:bg-gray-50 sm:w-44"
                  aria-labelledby="self-base-label"
                  data-self-base-select
                >
                  <SelectValue />
                </SelectTrigger>
                <SelectContent class="rounded-lg border-gray-200/90 bg-white p-1 shadow-sm">
                  <SelectItem
                    v-for="base in bases"
                    :key="base.kind"
                    :value="base.kind"
                    class="rounded-md text-xs sm:text-sm"
                  >
                    {{ t(`selfHome.base.${base.kind}`) }}
                  </SelectItem>
                </SelectContent>
              </Select>

              <div class="flex min-h-10 min-w-0 flex-1 items-center gap-2 rounded-md border border-gray-200 bg-gray-50/70 px-3 py-1 sm:min-h-9">
                <code
                  class="flex min-w-0 flex-1 items-center break-all font-mono text-xs leading-5 text-gray-800"
                  data-self-base-url
                >
                  <template v-if="overview">{{ selectedBase?.url ?? '/' }}</template>
                  <Skeleton v-else-if="overviewLoading" class="h-4 w-48" />
                  <template v-else>/</template>
                </code>
                <Button
                  variant="ghost"
                  size="icon-sm"
                  class="size-7 shrink-0 text-gray-500 hover:bg-gray-200/60 hover:text-gray-900"
                  :disabled="!overview || !selectedBase"
                  :aria-label="t('selfHome.copy')"
                  :data-copy-base="baseKind"
                  @click="copyBase"
                >
                  <Check v-if="copied" class="size-3.5 text-emerald-600" />
                  <Copy v-else class="size-3.5" />
                </Button>
              </div>
            </div>
          </div>
        </section>
      </div>

      <SelfBalanceChanges
        v-model:open="changesOpen"
        :currency="overview?.currency"
        :read-queue="controller.queue"
        :parent="controller.parent()"
      />
    </div>
  </div>
</template>
