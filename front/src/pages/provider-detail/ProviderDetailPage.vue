<script setup lang="ts">
import { nextTick, computed, onBeforeUnmount, watch } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute } from "vue-router";
import { ArrowLeft, Copy, ExternalLink, Pencil, RefreshCw, ScrollText, WalletCards } from "lucide-vue-next";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import SectionHeader from "@/components/SectionHeader.vue";
import HelpHint from "@/components/HelpHint.vue";
import { Button } from "@/components/ui/button";
import { Badge } from "@/components/ui/badge";
import { Pagination, PaginationContent, PaginationNext, PaginationPrevious } from "@/components/ui/pagination";
import { Skeleton } from "@/components/ui/skeleton";
import { RouteName } from "@/router/route-names";
import { mayEnterManagementRoute } from "@/router/management-permissions";
import { useAuthStore } from "@/store/authStore";
import { useChannelDefinitionStore } from "@/store/channelDefinitionStore";
import { useLogicalModelStore } from "@/store/logicalModelStore";
import { useProviderBalanceStore } from "@/store/providerBalanceStore";
import ProviderAllowanceDetails from "@/pages/provider/components/ProviderAllowanceDetails.vue";
import { allowanceAvailabilityKey, allowanceErrorKey, supportsAllowanceQuery } from "@/pages/provider/composables/providerAllowancePresentation";
import { formatTimestamp } from "@/utils/datetime";
import { copyText } from "@/utils/clipboard";
import { toastController } from "@/services/uiFeedback";
import ProviderDetailModels from "./components/ProviderDetailModels.vue";
import ProviderDetailPatches from "./components/ProviderDetailPatches.vue";
import { useProviderDiagnostics } from "@/pages/provider-edit/composables/useProviderDiagnostics";
import DiagnosticStatusButton from "@/pages/provider-edit/components/DiagnosticStatusButton.vue";
import ProviderQuickDiagnosticDialog from "@/pages/provider-edit/components/ProviderQuickDiagnosticDialog.vue";
import ProviderDiagnosticDialog from "@/pages/provider-edit/components/ProviderDiagnosticDialog.vue";
import { createProviderDetailState, providerDetailId, PROVIDER_MODEL_PAGE_SIZE } from "./composables/providerDetailState";

import { providerDetailAnchor } from "./composables/providerNavigation";

const { t, locale } = useI18n();
const route = useRoute(), auth = useAuthStore(), definitions = useChannelDefinitionStore(), logical = useLogicalModelStore(), balances = useProviderBalanceStore();
const state = createProviderDetailState();
const { detail, loading, error, modelPage, modelPages, shownModels } = state;
const id = computed(() => providerDetailId(route.params.id));
const item = computed(() => id.value === null ? null : balances.resultFor(id.value));
const attempt = computed(() => id.value === null ? null : balances.attemptsByProviderId[id.value]);
const queryError = computed(() => attempt.value?.stale === 'QUERY_FAILED' && item.value?.status !== 'FAILED' ? attempt.value.error : null);
const summary = computed(() => detail.value ? { ...detail.value.provider, balance_query_available: detail.value.balance_query_available } : null);
const allowanceSupported = computed(() => !!summary.value && supportsAllowanceQuery(summary.value));
const definition = computed(() => detail.value ? definitions.byType.get(detail.value.provider.channel_type) : undefined);
const targets = computed(() => detail.value ? { ...detail.value.provider, models: detail.value.models, provider_credentials: detail.value.provider_credentials } : null);
const { diagnostics, channelDefinition, advancedOpen, advancedModel, openAdvanced,
  modelDiagnosticStates, credentialDiagnosticStates, modelDiagnosticsBusy, credentialDiagnosticsBusy,
  quickDialogOpen, quickDialogLoading, quickDialogError, quickPreview,
  referenceModelId, hostModelId, referenceModelOptions, hostModelOptions,
  quickNeedsReferenceModel, quickNeedsHostModel, quickDialogLabel,
  openModelQuick, openCredentialQuick, openAllModels, openAllCredentials, startQuickDiagnostic,
} = useProviderDiagnostics(targets, { onSettled: balances.markStale });
const baseRows = computed(() => {
  if (!detail.value) return [];
  const provider = detail.value.provider, config = provider.channel_config.config;
  const rows: Array<{ key: string; value: string; mono?: boolean }> = [
    { key: 'providerDetail.name', value: provider.name },
    { key: 'providerDetail.businessKey', value: provider.provider_key, mono: true },
    { key: 'providerDetail.channel', value: t(`providerEditPage.channel.types.${provider.channel_type}`) },
    { key: 'providerDetail.status', value: t(provider.is_enabled ? 'common.enabled' : 'common.disabled') },
    { key: 'providerDetail.credentialSelection', value: t(provider.credential_selection_mode === 'QUEUE' ? 'providerDetail.queue' : 'providerDetail.random') },
    { key: 'providerDetail.proxy', value: t(config.use_proxy ? 'common.enabled' : 'common.disabled') },
  ];
  if ('project' in config) rows.push({ key: 'providerDetail.project', value: config.project, mono: true }, { key: 'providerDetail.location', value: config.location, mono: true });
  else {
    rows.push({ key: 'providerDetail.address', value: ('base_url' in config ? config.base_url : config.base_url_override ?? definition.value?.default_base_url) ?? t('common.notAvailable'), mono: true });
    if ('base_url_override' in config) rows.push({ key: 'providerDetail.addressOverride', value: config.base_url_override ?? t('providerDetail.defaultAddress'), mono: Boolean(config.base_url_override) });
  }
  rows.push({ key: 'providerDetail.defaultApi', value: config.generation_api_policy.default_api, mono: true }, { key: 'providerDetail.disabledApis', value: config.generation_api_policy.disabled_apis.join(', ') || t('providerDetail.none'), mono: config.generation_api_policy.disabled_apis.length > 0 });
  if (provider.channel_config.channel_type === 'OPENCODE_GO') rows.push({ key: 'providerDetail.fixedSession', value: provider.channel_config.config.options?.fixed_session_id ?? t('providerDetail.unset'), mono: Boolean(provider.channel_config.config.options?.fixed_session_id) });
  if (provider.channel_config.channel_type === 'OPENROUTER') rows.push({ key: 'providerEditPage.channel.options.enforceParameterSupport', value: t(provider.channel_config.config.options?.enforce_parameter_support ? 'common.enabled' : 'common.disabled') });
  return rows;
});

async function copyProviderKey() {
  if (!detail.value) return;
  const copied = await copyText(detail.value.provider.provider_key);
  if (copied) toastController.success(t("providerDetail.copiedKey"));
}

function jumpToSection(sectionId: string) {
  document.getElementById(sectionId)?.scrollIntoView({ behavior: "smooth", block: "start" });
}

function load() {
  if (!mayEnterManagementRoute(auth.subject, true, RouteName.ProviderDetail)) { state.reset(); return; }
  void state.load(id.value);
  void definitions.fetchDefinitions().catch(() => undefined);
  void logical.fetchList().catch(() => undefined);
}
watch(() => `${route.params.id}:${auth.subject?.user_id}:${auth.subject?.role}:${auth.subject?.is_enabled}`, (_value, previous) => {
  const previousId = previous ? providerDetailId(previous.split(':')[0]) : null;
  if (previousId !== null) balances.cancelScope(previousId);
  load();
}, { immediate: true, flush: 'sync' });
watch([detail, () => route.hash], async () => {
  const anchor = providerDetailAnchor(route.hash), current = detail.value;
  if (!anchor || !current) return;
  await nextTick();
  if (detail.value === current && providerDetailAnchor(route.hash) === anchor)
    document.getElementById(anchor)?.scrollIntoView({ block: "start" });
}, { flush: "post" });
onBeforeUnmount(() => { state.dispose(); if (id.value !== null) balances.cancelScope(id.value); });
</script>
<template>
  <CrudPageLayout :title="detail?.provider.name ?? t('providerDetail.title')" :loading="loading" :error="error" content-class="space-y-4">
    <template #actions>
      <div class="flex flex-wrap items-center gap-2">
        <Button as-child variant="outline">
          <RouterLink :to="{ name: RouteName.Provider }">
            <ArrowLeft class="h-3.5 w-3.5" />
            {{ t('common.back') }}
          </RouterLink>
        </Button>
        <Button v-if="detail" as-child variant="outline">
          <RouterLink :to="{ name: RouteName.Record, query: { provider_id: String(detail.provider.id) } }">
            <ScrollText class="h-3.5 w-3.5" />
            {{ t('providerDetail.viewRecords') }}
          </RouterLink>
        </Button>
        <Button v-if="detail" as-child>
          <RouterLink :to="{ name: RouteName.ProviderEdit, params: { id: detail.provider.id }, query: { from: 'detail' } }">
            <Pencil class="h-3.5 w-3.5" />
            {{ t('common.edit') }}
          </RouterLink>
        </Button>
      </div>
    </template>
    <template #loading>
      <div role="status" class="space-y-4">
        <span class="sr-only">{{ t('providerDetail.loading') }}</span>
        <div class="rounded-xl border border-gray-200/80 bg-white p-4">
          <div class="flex flex-wrap items-center gap-2">
            <Skeleton class="h-5 w-16 rounded-full" />
            <Skeleton class="h-5 w-28 rounded-md" />
            <Skeleton class="h-5 w-32 rounded-md" />
          </div>
          <div class="mt-3 flex flex-wrap gap-2">
            <Skeleton v-for="i in 5" :key="i" class="h-7 w-20 rounded-md" />
          </div>
        </div>
        <div class="rounded-xl border border-gray-200/80 bg-white p-5">
          <Skeleton class="mb-4 h-4 w-28" />
          <div class="grid gap-4 sm:grid-cols-2">
            <div v-for="i in 6" :key="i" class="space-y-1.5">
              <Skeleton class="h-3 w-20" />
              <Skeleton class="h-4 w-40" />
            </div>
          </div>
        </div>
      </div>
    </template>
    <template #error>
      <div role="alert" class="space-y-3 rounded-xl border border-red-200 bg-red-50/80 p-4 text-sm text-red-700">
        <p>{{ t(error === 'NOT_FOUND' ? 'providerDetail.notFound' : error === 'FORBIDDEN' ? 'providerDetail.forbidden' : 'providerDetail.failed') }}</p>
        <Button v-if="error === 'FAILED'" variant="outline" size="sm" @click="load">
          <RefreshCw class="h-3.5 w-3.5" />
          {{ t('providerDetail.retry') }}
        </Button>
      </div>
    </template>
    <template v-if="detail">
      <div class="rounded-xl border border-gray-200/80 bg-white p-4">
        <div class="flex flex-wrap items-center gap-2">
          <Badge
            :class="detail.provider.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
            class="gap-1.5 font-medium"
          >
            <span
              class="h-1.5 w-1.5 shrink-0 rounded-full"
              :class="detail.provider.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
            />
            {{ t(detail.provider.is_enabled ? 'common.enabled' : 'common.disabled') }}
          </Badge>
          <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 font-medium text-gray-700">
            {{ t(`providerEditPage.channel.types.${detail.provider.channel_type}`) }}
          </Badge>
          <Button
            type="button"
            variant="ghost"
            size="sm"
            class="h-6 min-h-0 gap-1 rounded-md border border-gray-200/80 bg-gray-50/60 px-2 font-mono text-xs text-gray-600 hover:bg-gray-100 hover:text-gray-900 sm:h-6 sm:min-h-0"
            @click="copyProviderKey"
          >
            <span class="max-w-44 truncate">{{ detail.provider.provider_key }}</span>
            <Copy class="h-3 w-3 shrink-0 opacity-70" />
          </Button>
        </div>

        <nav
          :aria-label="t('providerDetail.sectionNav')"
          class="mt-3 flex flex-wrap items-center gap-1.5 border-t border-gray-100 pt-3"
        >
          <a
            href="#base"
            class="rounded-md border border-gray-200/80 bg-gray-50/70 px-2.5 py-1 text-xs font-medium text-gray-700 transition-colors hover:border-gray-300 hover:bg-gray-100 hover:text-gray-950"
            @click.prevent="jumpToSection('base')"
          >
            {{ t('providerDetail.base') }}
          </a>
          <a
            href="#allowance"
            class="rounded-md border border-gray-200/80 bg-gray-50/70 px-2.5 py-1 text-xs font-medium text-gray-700 transition-colors hover:border-gray-300 hover:bg-gray-100 hover:text-gray-950"
            @click.prevent="jumpToSection('allowance')"
          >
            {{ t('providerDetail.allowance') }}
          </a>
          <a
            href="#models"
            class="rounded-md border border-gray-200/80 bg-gray-50/70 px-2.5 py-1 text-xs font-medium text-gray-700 transition-colors hover:border-gray-300 hover:bg-gray-100 hover:text-gray-950"
            @click.prevent="jumpToSection('models')"
          >
            {{ t('providerDetail.models', { count: detail.models.length }) }}
          </a>
          <a
            href="#credentials"
            class="rounded-md border border-gray-200/80 bg-gray-50/70 px-2.5 py-1 text-xs font-medium text-gray-700 transition-colors hover:border-gray-300 hover:bg-gray-100 hover:text-gray-950"
            @click.prevent="jumpToSection('credentials')"
          >
            {{ t('providerDetail.credentials', { count: detail.provider_credentials.length }) }}
          </a>
          <a
            href="#request-patch"
            class="rounded-md border border-gray-200/80 bg-gray-50/70 px-2.5 py-1 text-xs font-medium text-gray-700 transition-colors hover:border-gray-300 hover:bg-gray-100 hover:text-gray-950"
            @click.prevent="jumpToSection('request-patch')"
          >
            {{ t('providerDetail.patches', { count: detail.request_patch_variants.length }) }}
          </a>
        </nav>
      </div>

      <section id="base" class="scroll-mt-4 space-y-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
        <SectionHeader :title="t('providerDetail.base')" />
        <dl class="grid min-w-0 gap-3 sm:grid-cols-2 lg:grid-cols-3">
          <div
            v-for="row in baseRows"
            :key="row.key"
            class="min-w-0 rounded-lg border border-gray-100 bg-gray-50/60 px-3 py-2.5"
          >
            <dt class="flex items-center gap-1 text-[11px] font-medium text-gray-500">
              <span>{{ t(row.key) }}</span>
              <HelpHint v-if="row.key === 'providerDetail.businessKey'" :label="t(row.key)" :content="t('providerDetail.businessKeyHelp')" />
            </dt>
            <dd
              class="mt-1 break-all text-sm text-gray-900"
              :class="row.mono ? 'font-mono text-xs' : 'font-medium'"
            >
              {{ row.value }}
            </dd>
          </div>
        </dl>
      </section>

      <section id="allowance" class="scroll-mt-4 space-y-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
        <div class="flex flex-wrap items-center justify-between gap-3">
          <SectionHeader :title="t('providerDetail.allowance')" />
          <Button v-if="allowanceSupported" variant="outline" size="sm" :disabled="balances.isLoading(detail.provider.id)" @click="balances.queryBalances(detail.provider.id)">
            <WalletCards class="h-3.5 w-3.5" />
            {{ t(balances.isLoading(detail.provider.id) ? 'providerPage.balance.querying' : 'providerPage.balance.query') }}
          </Button>
        </div>
        <p v-if="!allowanceSupported" class="text-sm text-gray-500">/</p>
        <template v-else>
          <p v-if="attempt?.snapshotAt" class="text-xs text-gray-500">{{ t('providerPage.balance.snapshotAt', { time: formatTimestamp(attempt.snapshotAt, locale) }) }}</p>
          <p v-if="queryError" role="alert" class="rounded-lg border border-red-200/80 bg-red-50/70 px-3 py-2 text-sm text-red-700">{{ t(allowanceErrorKey({ code: queryError })) }}</p>
          <ProviderAllowanceDetails v-if="item" :item="item" />
          <p v-else-if="summary && !queryError" class="text-sm text-gray-500">{{ t(allowanceAvailabilityKey(summary)) }}</p>
        </template>
      </section>

      <section id="models" class="scroll-mt-4 space-y-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
        <SectionHeader :title="t('providerDetail.models', { count: detail.models.length })">
          <template #actions>
            <div class="flex flex-wrap items-center gap-2">
              <Button variant="outline" size="sm" :disabled="quickDialogLoading || modelDiagnosticsBusy" @click="openAllModels">
                {{ t('providerEditPage.diagnostics.checkAllModels') }}
              </Button>
              <Button as-child variant="outline" size="sm">
                <RouterLink :to="{ name: RouteName.ProviderEdit, params: { id: detail.provider.id }, query: { tab: 'models', from: 'detail' } }">
                  <ExternalLink class="h-3.5 w-3.5" />
                  {{ t('providerDetail.manageModels') }}
                </RouterLink>
              </Button>
            </div>
          </template>
        </SectionHeader>
        <p v-if="!detail.models.length" class="text-sm text-gray-500">{{ t('providerEditPage.alert.noModels') }}</p>
        <ProviderDetailModels v-else :models="shownModels" :logical-models="logical.items" :logical-loading="logical.loading" :logical-error="logical.error">
          <template #actions="{ model }">
            <DiagnosticStatusButton
              :state="modelDiagnosticStates[model.id]?.status ?? 'unchecked'"
              :details="modelDiagnosticStates[model.id]"
              :disabled="quickDialogLoading || modelDiagnosticsBusy"
              :label="t('providerEditPage.diagnostics.modelQuickLabel', { name: model.public_name })"
              @run="openModelQuick(model.id)"
            />
            <Button variant="ghost" size="sm" class="h-7 min-h-0 px-2 text-xs text-gray-600 hover:text-gray-950 sm:h-7 sm:min-h-0" @click="openAdvanced(model.id)">
              {{ t('providerEditPage.diagnostics.advancedAction') }}
            </Button>
          </template>
        </ProviderDetailModels>
        <Pagination v-if="detail.models.length > PROVIDER_MODEL_PAGE_SIZE" :page="modelPage" :items-per-page="PROVIDER_MODEL_PAGE_SIZE" :total="detail.models.length" @update:page="state.setModelPage">
          <PaginationContent>
            <PaginationPrevious />
            <span class="px-2 text-xs tabular-nums text-gray-500">{{ t('modelBatch.pagination', { page: modelPage, pages: modelPages, count: detail.models.length }) }}</span>
            <PaginationNext />
          </PaginationContent>
        </Pagination>
      </section>

      <section id="credentials" class="scroll-mt-4 space-y-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
        <SectionHeader :title="t('providerDetail.credentials', { count: detail.provider_credentials.length })">
          <template #actions>
            <div class="flex flex-wrap items-center gap-2">
              <Button variant="outline" size="sm" :disabled="quickDialogLoading || credentialDiagnosticsBusy" @click="openAllCredentials">
                {{ t('providerEditPage.diagnostics.checkAllCredentials') }}
              </Button>
              <Button as-child variant="outline" size="sm">
                <RouterLink :to="{ name: RouteName.ProviderEdit, params: { id: detail.provider.id }, query: { tab: 'credentials', from: 'detail' } }">
                  <ExternalLink class="h-3.5 w-3.5" />
                  {{ t('providerDetail.manageCredentials') }}
                </RouterLink>
              </Button>
            </div>
          </template>
        </SectionHeader>
        <p v-if="!detail.provider_credentials.length" class="text-sm text-gray-500">{{ t('providerDetail.noCredentials') }}</p>
        <div v-else class="divide-y divide-gray-100 rounded-lg border border-gray-100">
          <article
            v-for="credential in detail.provider_credentials"
            :key="credential.id"
            :data-provider-credential="credential.id"
            class="flex min-w-0 flex-wrap items-start justify-between gap-3 px-3.5 py-3 transition-colors hover:bg-gray-50/60"
          >
            <div class="min-w-0 space-y-1">
              <p class="break-words text-sm font-medium text-gray-900">{{ credential.description || t('providerPage.balance.noDescription') }}</p>
              <code class="block break-all text-xs text-gray-600">{{ credential.key_mask }}</code>
              <p class="text-xs text-gray-500">{{ t('providerDetail.createdAt', { time: formatTimestamp(credential.created_at, locale) }) }}</p>
            </div>
            <div class="flex flex-wrap items-center gap-2">
              <Badge variant="outline" class="border-gray-200/80 bg-gray-50/80 font-medium text-gray-700" :data-credential-form="credential.credential_form" :aria-label="t('providerEditPage.channel.credentialForm')">
                {{ t(`providerEditPage.channel.credentials.${credential.credential_form}`) }}
              </Badge>
              <Badge
                :class="credential.is_enabled ? 'border-emerald-200 bg-emerald-50 text-emerald-700' : 'border-gray-200 bg-gray-100 text-gray-500'"
                class="gap-1.5 font-medium"
              >
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full"
                  :class="credential.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                />
                {{ t(credential.is_enabled ? 'common.enabled' : 'common.disabled') }}
              </Badge>
              <DiagnosticStatusButton
                :state="credentialDiagnosticStates[credential.id]?.status ?? 'unchecked'"
                :details="credentialDiagnosticStates[credential.id]"
                :disabled="quickDialogLoading || credentialDiagnosticsBusy"
                :label="t('providerEditPage.diagnostics.credentialQuickLabel', { name: credential.description ?? credential.key_mask })"
                @run="openCredentialQuick(credential.id)"
              />
            </div>
          </article>
        </div>
      </section>

      <section id="request-patch" class="scroll-mt-4 space-y-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
        <SectionHeader :title="t('providerDetail.patches', { count: detail.request_patch_variants.length })">
          <template #actions>
            <Button as-child variant="outline" size="sm">
              <RouterLink :to="{ name: RouteName.ProviderEdit, params: { id: detail.provider.id }, query: { tab: 'patch', from: 'detail' } }">
                <ExternalLink class="h-3.5 w-3.5" />
                {{ t('providerDetail.managePatches') }}
              </RouterLink>
            </Button>
          </template>
        </SectionHeader>
        <p v-if="!detail.request_patch_variants.length" class="text-sm text-gray-500">{{ t('providerDetail.noPatches') }}</p>
        <ProviderDetailPatches v-else :patches="detail.request_patch_variants" />
      </section>
    </template>
    <template #modals>
      <ProviderQuickDiagnosticDialog v-model:open="quickDialogOpen" :label="quickDialogLabel" :needs-reference-model="quickNeedsReferenceModel" :needs-host-model="quickNeedsHostModel" :reference-models="referenceModelOptions" :host-models="hostModelOptions" :reference-model-id="referenceModelId" :host-model-id="hostModelId" :preview="quickPreview" :loading="quickDialogLoading" :error="quickDialogError" @update:reference-model-id="referenceModelId = $event" @update:host-model-id="hostModelId = $event" @confirm="startQuickDiagnostic" />
      <ProviderDiagnosticDialog v-if="advancedModel && detail && channelDefinition" v-model:open="advancedOpen" :provider-id="detail.provider.id" :model="advancedModel" :apis="channelDefinition.apis" :disabled-apis="detail.provider.channel_config.config.generation_api_policy.disabled_apis" :credential-form="channelDefinition.credential_form" :credentials="detail.provider_credentials" :models="detail.models" :controller="diagnostics" />
    </template>
  </CrudPageLayout>
</template>
