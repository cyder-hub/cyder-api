<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Drawer, DrawerContent, DrawerHeader, DrawerTitle } from "@/components/ui/drawer";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import CreditMoneyInput from "@/components/credit/CreditMoneyInput.vue";
import CreditPlanFields from "@/components/credit/CreditPlanFields.vue";
import { buildCreditAdjustmentPayload, buildCreditPlanPayload, emptyCreditPlanDraft, formatCreditAmount, newCreditOperationId, planDraftFromPlan, type CreditPlanDraft } from "@/composables/creditAccountState";
import { adjustUserWallet, disableUserPlan, getUser, getUserKey, getUserPlan, listUserKeys, replaceUserPlan, resetUserPassword, revealUserKey, revokeUserKey, rotateUserKey, setUserKeySecret, updateUser } from "@/services/users";
import { getUsageStatistics, resolveStatisticsRange } from "@/services/statistics";
import { isManagerReauthCancelled } from "@/services/managerReauth";
import { useAuthStore } from "@/store/authStore";
import { confirm, toastController } from "@/services/uiFeedback";
import type { CreditAdjustmentOperation } from "@/services/types/creditAccounts";
import type { StatisticsPage } from "@/services/types/statistics";
import type { User, UserKeyDetail, UserKeyIssued, UserKeyPage, UserPlan } from "@/services/types/users";
import { formatIntegerString, formatPicoAmountString } from "@/utils/exactAmounts";
import { tokenValueState } from "@/utils/statisticsPresentation";
import { normalizeError } from "@/utils/error";
import { buildUserUpdate } from "./userState";
import UserKeyDialog from "./UserKeyDialog.vue";
import OneTimeUserPasswordDialog from "./OneTimeUserPasswordDialog.vue";
import UserGroupMembershipSection from "@/pages/user-group/UserGroupMembershipSection.vue";
import UserSecuritySection from "./UserSecuritySection.vue";
import { AccountScopeSupersededError, currentAccountGeneration, onAccountScopeChange } from "@/services/accountScope";

const { t, locale } = useI18n();
const route = useRoute();
const router = useRouter();
const authStore = useAuthStore();
const generation = currentAccountGeneration();
let disposed = false;
let detailController: AbortController | null = null;
const userId = computed(() => Number(route.params.id));
const isCurrent = (id: number) => !disposed && generation === currentAccountGeneration() && id === userId.value;
const user = ref<User | null>(null);
const plan = ref<UserPlan | null>(null);
const keys = ref<UserKeyPage>({ items: [], total: 0 });
const usage = ref<StatisticsPage | null>(null);
const usageLoading = ref(false);
const usageError = ref(false);
let usageController: AbortController | null = null;
const keyPage = ref(0);
const loading = ref(true);
const busy = ref(false);
const error = ref<string | null>(null);
const nickname = ref("");
const rpm = ref("");
const concurrency = ref("");
const enabled = ref(true);
const walletOpen = ref(false);
const adjustmentOperation = ref<CreditAdjustmentOperation>("ADD");
const adjustmentAmount = ref("");
const adjustmentReason = ref("");
const operationId = ref("");
const planOpen = ref(false);
const planDraft = ref<CreditPlanDraft>(emptyCreditPlanDraft());
const keyEditorOpen = ref(false);
const keyEditorDetail = ref<UserKeyDetail | null>(null);
const keyDetail = ref<UserKeyDetail | null>(null);
const keyDrawerOpen = ref(false);
const issued = ref<UserKeyIssued | null>(null);
const setSecretOpen = ref(false);
const newSecret = ref("");
const issuedPassword = ref<string | null>(null);
const resetOutcomeUnknown = ref(false);
const resetError = ref(false);
const KEY_PAGE_SIZE = 20;
const usageTokens = computed(() => {
  const token = usage.value?.token;
  if (!token) return null;
  return tokenValueState(token.total_known_lower_bound, [
    token.uncached_input, token.cache_write_input, token.cache_read_input, token.output,
  ]);
});
const usageWalletDebit = computed(() => {
  const currency = user.value?.wallet.currency_code;
  const amount = currency ? usage.value?.money.totals.by_currency[currency]?.source_known_picos : null;
  return formatPicoAmountString(amount, currency);
});
const usageWalletPartial = computed(() => {
  const currency = user.value?.wallet.currency_code;
  const money = currency ? usage.value?.money.totals.by_currency[currency] : null;
  return !!money && (money.unknown_amount_count > 0 || money.pending_projection_count > 0);
});
const formattedCount = (value: string | number) =>
  formatIntegerString(String(value), locale.value) ?? t("homeStats.noValidData");

async function loadUsage(id: number) {
  usageController?.abort();
  const controller = new AbortController();
  usageController = controller;
  usage.value = null;
  usageError.value = false;
  usageLoading.value = true;
  try {
    const resolved = await resolveStatisticsRange({ kind: "PRESET", preset: "LAST_THIRTY_DAYS" }, controller.signal);
    const page = await getUsageStatistics(
      { range: resolved.range, filters: { user_id: id }, metric: "WALLET_DEBIT" },
      controller.signal,
    );
    if (usageController === controller && !controller.signal.aborted) usage.value = page;
  } catch {
    if (usageController === controller && !controller.signal.aborted) usageError.value = true;
  } finally {
    if (usageController === controller) {
      usageController = null;
      usageLoading.value = false;
    }
  }
}

function syncUser(value: User) {
  user.value = value; nickname.value = value.nickname; enabled.value = value.is_enabled;
  rpm.value = value.rate_limit_rpm === null ? "" : String(value.rate_limit_rpm);
  concurrency.value = value.max_concurrent_requests === null ? "" : String(value.max_concurrent_requests);
}
async function load() {
  const id = userId.value;
  if (disposed || generation !== currentAccountGeneration()) return;
  detailController?.abort();
  const controller = new AbortController();
  detailController = controller;
  usageController?.abort();
  usage.value = null;
  if (!Number.isSafeInteger(userId.value) || userId.value <= 0) { error.value = t("userPage.invalidUserLink"); loading.value = false; return; }
  loading.value = true; error.value = null;
  try {
    const [nextUser, nextPlan, nextKeys] = await Promise.all([getUser(id, controller.signal), getUserPlan(id, controller.signal), listUserKeys(id, KEY_PAGE_SIZE, keyPage.value * KEY_PAGE_SIZE, controller.signal)]);
    if (!isCurrent(id) || controller.signal.aborted || nextUser.id !== id) return;
    syncUser(nextUser); plan.value = nextPlan; keys.value = nextKeys;
    void loadUsage(nextUser.id);
    const linked = typeof route.query.key_id === "string" && /^[1-9]\d*$/.test(route.query.key_id) ? Number(route.query.key_id) : null;
    if (linked && Number.isSafeInteger(linked)) await openKey(linked);
  } catch (cause) { if (isCurrent(id) && !controller.signal.aborted) error.value = normalizeError(cause, t("common.unknownError")).message; }
  finally { if (isCurrent(id) && !controller.signal.aborted) loading.value = false; }
}
async function reloadUser(id = userId.value): Promise<void> {
  if (!isCurrent(id)) throw new AccountScopeSupersededError();
  const next = await getUser(id);
  if (!isCurrent(id) || next.id !== id) throw new AccountScopeSupersededError();
  syncUser(next);
}
async function reloadKeys() {
  const id = userId.value;
  const result = await listUserKeys(id, KEY_PAGE_SIZE, keyPage.value * KEY_PAGE_SIZE);
  if (!isCurrent(id)) throw new AccountScopeSupersededError();
  keys.value = result;
}
async function saveUser() {
  if (!user.value) return;
  const id = user.value.id;
  let payload;
  try { payload = buildUserUpdate({ revision: user.value.revision, nickname: nickname.value, isEnabled: user.value.role === "admin" ? true : enabled.value, rpm: rpm.value, concurrency: concurrency.value }); }
  catch (cause) { toastController.error(t(cause instanceof Error && cause.message === "INVALID_LIMIT" ? "userPage.invalidLimit" : "userPage.invalidNickname")); return; }
  busy.value = true;
  try {
    const result = await updateUser(id, payload);
    if (!isCurrent(id) || result.id !== id) return;
    syncUser(result); toastController.success(t(payload.is_enabled ? "userPage.userEnabledSaved" : "userPage.userDisabledSaved"));
  }
  catch (cause) { if (isCurrent(id)) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
  finally { busy.value = false; }
}
async function resetPassword() {
  if (!user.value || user.value.role === "admin") return;
  const target = user.value;
  busy.value = true;
  resetError.value = false;
  try {
    const result = await resetUserPassword(target.id, target.credential_revision);
    if (!isCurrent(target.id)) return;
    issuedPassword.value = result.password;
    resetOutcomeUnknown.value = false;
    try { await reloadUser(); }
    catch { resetError.value = true; }
  } catch (cause) {
    if (!isCurrent(target.id)) return;
    if (!isManagerReauthCancelled(cause)) {
      resetOutcomeUnknown.value = true;
      try { await reloadUser(); resetError.value = false; }
      catch { resetError.value = true; }
    }
  } finally { busy.value = false; }
}
async function refreshPasswordStatus() {
  try { await reloadUser(); resetError.value = false; }
  catch { resetError.value = true; }
}
function closeIssuedPassword() { issuedPassword.value = null; }
function openWallet() { operationId.value = newCreditOperationId(); adjustmentOperation.value = "ADD"; adjustmentAmount.value = ""; adjustmentReason.value = ""; walletOpen.value = true; }
async function adjustWallet() {
  const id = userId.value;
  let payload;
  try { payload = buildCreditAdjustmentPayload({ operationId: operationId.value, operation: adjustmentOperation.value, amount: adjustmentAmount.value, reason: adjustmentReason.value }); }
  catch { toastController.error(t("userPage.invalidAdjustment")); return; }
  busy.value = true;
  try { await adjustUserWallet(id, payload); if (!isCurrent(id)) return; await reloadUser(id); if (!isCurrent(id)) return; walletOpen.value = false; toastController.success(t("userPage.walletUpdated")); }
  catch (cause) { if (isCurrent(id)) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
  finally { busy.value = false; }
}
function openPlan() { planDraft.value = planDraftFromPlan(plan.value); planOpen.value = true; }
async function savePlan() {
  const id = userId.value;
  let payload;
  try { payload = buildCreditPlanPayload(planDraft.value); }
  catch { toastController.error(t("userPage.invalidPlan")); return; }
  busy.value = true;
  try { const result = await replaceUserPlan(id, plan.value?.revision ?? 0, payload); if (!isCurrent(id)) return; plan.value = result; await reloadUser(id); if (!isCurrent(id)) return; planOpen.value = false; toastController.success(t("userPage.planSaved")); }
  catch (cause) { if (isCurrent(id)) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
  finally { busy.value = false; }
}
async function disablePlan() {
  const id = userId.value;
  const currentPlan = plan.value;
  if (!currentPlan || !await confirm({ title: t("userPage.disablePlanConfirm"), confirmText: t("userPage.disablePlan") }) || !isCurrent(id)) return;
  busy.value = true;
  try { const result = await disableUserPlan(id, currentPlan.revision); if (!isCurrent(id)) return; plan.value = result; toastController.success(t("userPage.planDisabled")); }
  catch (cause) { if (isCurrent(id)) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
  finally { busy.value = false; }
}
async function openKey(id: number) {
  const ownerId = userId.value;
  try {
    const result = await getUserKey(ownerId, id);
    if (!isCurrent(ownerId) || result.key.user_id !== ownerId) return;
    keyDetail.value = result; keyDrawerOpen.value = true;
    if (route.query.key_id !== String(id)) void router.replace({ query: { ...route.query, key_id: String(id) } });
  } catch (cause) { if (isCurrent(ownerId)) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
}
function closeKey(open: boolean) {
  const wasOpen = keyDrawerOpen.value;
  keyDrawerOpen.value = open;
  if (!open && wasOpen) {
    keyDetail.value = null;
    if (route.query.key_id) { const query = { ...route.query }; delete query.key_id; void router.replace({ query }); }
  }
}
function editKey() { keyEditorDetail.value = keyDetail.value; keyEditorOpen.value = true; }
function newKey() { keyEditorDetail.value = null; keyEditorOpen.value = true; }
async function keySaved(secret: UserKeyIssued | null) {
  const ownerId = userId.value;
  if (!isCurrent(ownerId) || (secret && secret.key.user_id !== ownerId)) return;
  if (secret) issued.value = secret;
  try {
    await reloadKeys();
    if (isCurrent(ownerId) && keyDetail.value) await openKey(keyDetail.value.key.id);
  } catch (cause) {
    if (isCurrent(ownerId)) toastController.error(normalizeError(cause, t("common.unknownError")).message);
  }
}
async function keyAction(action: "reveal" | "rotate" | "revoke") {
  const ownerId = userId.value;
  const key = keyDetail.value?.key;
  if (!key || !await confirm({ title: t(`userPage.${action}Confirm`, { name: key.name }), confirmText: t(`userPage.${action}`) })) return;
  if (!isCurrent(ownerId) || keyDetail.value?.key.id !== key.id) return;
  busy.value = true;
  try {
    if (action === "revoke") {
      await revokeUserKey(ownerId, key.id, key.revision);
      if (!isCurrent(ownerId)) return;
      closeKey(false); await reloadKeys();
      if (isCurrent(ownerId)) toastController.success(t("userPage.keyRevoked"));
    } else {
      const result = action === "rotate" ? await rotateUserKey(ownerId, key.id, key.revision) : await revealUserKey(ownerId, key.id);
      if (!isCurrent(ownerId) || result.key.user_id !== ownerId) return;
      issued.value = result;
      await openKey(key.id); if (isCurrent(ownerId)) await reloadKeys();
    }
  } catch (cause) { if (isCurrent(ownerId) && !isManagerReauthCancelled(cause)) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
  finally { busy.value = false; }
}
async function saveSecret() {
  const ownerId = userId.value;
  const key = keyDetail.value?.key;
  if (!key || !newSecret.value) return;
  busy.value = true;
  try {
    const result = await setUserKeySecret(ownerId, key.id, key.revision, newSecret.value);
    if (!isCurrent(ownerId) || result.key.user_id !== ownerId) return;
    issued.value = result; newSecret.value = ""; setSecretOpen.value = false;
    await openKey(key.id); if (isCurrent(ownerId)) await reloadKeys();
  }
  catch (cause) { if (isCurrent(ownerId) && !isManagerReauthCancelled(cause)) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
  finally { busy.value = false; }
}
async function copySecret() {
  if (!issued.value) return;
  try { await navigator.clipboard.writeText(issued.value.api_key); toastController.success(t("userPage.copied")); }
  catch { toastController.error(t("userPage.copyFailed")); }
}
function keyPageChange(delta: number) { keyPage.value += delta; void reloadKeys(); }
function clearSensitiveState() {
  issued.value = null; newSecret.value = ""; issuedPassword.value = null;
  keyDrawerOpen.value = false; keyDetail.value = null; keyEditorOpen.value = false; keyEditorDetail.value = null;
  setSecretOpen.value = false; walletOpen.value = false; planOpen.value = false;
  adjustmentReason.value = ""; adjustmentAmount.value = ""; operationId.value = ""; planDraft.value = emptyCreditPlanDraft();
  authStore.clearReauth();
}
const stopScope = onAccountScopeChange(() => { clearSensitiveState(); detailController?.abort(); user.value = null; plan.value = null; keys.value = { items: [], total: 0 }; });
watch(userId, () => { clearSensitiveState(); user.value = null; keyPage.value = 0; void load(); });
watch(() => authStore.lifecycle, (lifecycle) => { if (lifecycle === "anonymous") { issued.value = null; newSecret.value = ""; issuedPassword.value = null; } });
onBeforeRouteLeave(() => { clearSensitiveState(); detailController?.abort(); usageController?.abort(); });
onUnmounted(() => { disposed = true; stopScope(); detailController?.abort(); usageController?.abort(); });
onMounted(load);
</script>

<template>
  <CrudPageLayout :title="user?.nickname ?? t('userPage.detail')" :loading="loading" :error="error">
    <template #actions><Button variant="outline" @click="router.push({ name: RouteName.User })">{{ t("userPage.back") }}</Button></template>
    <template #error="{ error: message }"><div role="alert" class="space-y-2 rounded-lg border p-5 text-sm text-red-700">{{ message }}<Button variant="outline" @click="load">{{ t("userPage.retry") }}</Button></div></template>
    <div v-if="user" class="space-y-6">
      <section class="space-y-4 rounded-xl border border-gray-200 p-4 sm:p-5"><h2 class="text-base font-semibold text-gray-900">{{ t("userPage.profile") }}</h2>
        <div class="grid gap-4 sm:grid-cols-2">
          <div><Label for="detail-username">{{ t("userPage.username") }}</Label><Input id="detail-username" :model-value="user.username" readonly class="mt-1 bg-gray-50" /><p class="mt-1 text-xs text-gray-500">{{ t("userPage.usernameImmutable") }}</p></div>
          <div><Label for="detail-nickname">{{ t("userPage.nickname") }}</Label><Input id="detail-nickname" v-model="nickname" class="mt-1" /></div>
          <div><Label for="detail-rpm">{{ t("userPage.rpm") }}</Label><Input id="detail-rpm" v-model="rpm" inputmode="numeric" class="mt-1" :placeholder="t('userPage.unlimited')" /><p class="mt-1 text-xs text-gray-500">{{ t("userPage.blankUnlimited") }}</p></div>
          <div><Label for="detail-concurrency">{{ t("userPage.concurrency") }}</Label><Input id="detail-concurrency" v-model="concurrency" inputmode="numeric" class="mt-1" :placeholder="t('userPage.unlimited')" /><p class="mt-1 text-xs text-gray-500">{{ t("userPage.blankUnlimited") }}</p></div>
        </div>
        <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between"><div v-if="user.role !== 'admin'" class="flex items-center gap-3"><Switch id="detail-enabled" v-model="enabled" /><Label for="detail-enabled">{{ t("userPage.enabled") }}</Label><span class="text-xs text-gray-500">{{ t("userPage.enabledHelp") }}</span></div><Button :disabled="busy" @click="saveUser">{{ t("userPage.save") }}</Button></div>
      </section>
      <UserGroupMembershipSection :user-id="user.id" />
      <UserSecuritySection :key="user.id" :user="user" :refresh="reloadUser" />
      <section class="space-y-3 rounded-xl border border-gray-200 p-4 sm:p-5"><div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between"><div><h2 class="text-base font-semibold">{{ t("userPage.loginCredential") }}</h2><p class="mt-1 text-sm" :class="user.has_password ? 'text-gray-600' : 'text-amber-700'">{{ t(user.has_password ? 'userPage.passwordReady' : 'userPage.passwordMissing') }}</p><p class="text-xs text-gray-500">{{ t("userPage.credentialRevision", { revision: user.credential_revision }) }}</p></div><Button v-if="user.role !== 'admin'" variant="outline" :disabled="busy || resetError" @click="resetPassword">{{ t(user.has_password ? 'userPage.resetPassword' : 'userPage.initializePassword') }}</Button></div><div v-if="resetOutcomeUnknown" role="alert" class="space-y-2 rounded-lg border border-amber-200 bg-amber-50 p-3 text-sm text-amber-900"><p>{{ t(resetError ? 'userPage.resetStatusUnavailable' : 'userPage.resetUnknown') }}</p><Button variant="outline" size="sm" :disabled="busy" @click="refreshPasswordStatus">{{ t("userPage.checkAgain") }}</Button></div></section>
      <section class="space-y-4 rounded-xl border border-gray-200 p-4 sm:p-5"><div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between"><div><h2 class="text-base font-semibold">{{ t("userPage.wallet") }}</h2><p class="mt-1 text-2xl font-semibold tabular-nums">{{ formatCreditAmount(user.wallet.available_amount_micros, user.wallet.currency_code, user.wallet.available_sub_micro_nonzero) }}</p><p class="mt-1 text-xs text-gray-500">{{ t("userPage.consumed") }}: {{ formatCreditAmount(user.wallet.consumed_amount_micros, user.wallet.currency_code, user.wallet.consumed_sub_micro_nonzero) }}</p></div><Button variant="outline" @click="openWallet">{{ t("userPage.adjustWallet") }}</Button></div>
        <p v-if="user.wallet.is_negative" class="text-sm text-red-700">{{ t("userPage.negativeBalance") }}</p><p v-if="user.wallet.unknown_exposure_count" class="text-xs text-amber-700">{{ t("userPage.unknownExposure", { count: user.wallet.unknown_exposure_count }) }}</p>
      </section>
      <section id="user-usage-summary" class="space-y-4 rounded-xl border border-gray-200 p-4 sm:p-5">
        <div class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
          <div><h2 class="text-base font-semibold">{{ t("userPage.usageSummary") }}</h2><p class="text-xs text-gray-500">{{ t("userPage.lastThirtyDays") }}</p></div>
          <Button variant="outline" @click="router.push({ name: RouteName.UsageStatistics, query: { st_user: String(user.id) } })">{{ t("userPage.viewUsage") }}</Button>
        </div>
        <p v-if="usageLoading" class="text-sm text-gray-500">{{ t("common.loading") }}</p>
        <div v-else-if="usageError" class="flex items-center gap-2 text-sm text-gray-600"><span>{{ t("userPage.usageUnavailable") }}</span><Button variant="outline" size="sm" @click="loadUsage(user.id)">{{ t("userPage.retry") }}</Button></div>
        <div v-else-if="usage" class="grid gap-3 sm:grid-cols-3">
          <div class="rounded-lg bg-gray-50 p-3"><p class="text-xs text-gray-500">{{ t("usageStatistics.cards.requests") }}</p><p class="mt-1 text-lg font-semibold tabular-nums">{{ formattedCount(usage.request.total_count) }}</p></div>
          <div class="rounded-lg bg-gray-50 p-3"><p class="text-xs text-gray-500">{{ t("userPage.knownTokens") }}</p><p class="mt-1 text-lg font-semibold tabular-nums">{{ usageTokens?.known === null ? t("homeStats.noValidData") : formattedCount(usageTokens?.known ?? "") }}<span v-if="usageTokens?.partial" class="ml-1 text-xs font-normal text-amber-700">{{ t("homeStats.partial") }}</span></p></div>
          <div class="rounded-lg bg-gray-50 p-3"><p class="text-xs text-gray-500">{{ t("userPage.knownWalletDebit") }}</p><p class="mt-1 text-lg font-semibold tabular-nums">{{ usageWalletDebit ?? t("homeStats.noValidData") }}<span v-if="usageWalletPartial" class="ml-1 text-xs font-normal text-amber-700">{{ t("homeStats.partial") }}</span></p></div>
        </div>
      </section>
      <section class="space-y-4 rounded-xl border border-gray-200 p-4 sm:p-5"><div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between"><div><h2 class="text-base font-semibold">{{ t("userPage.plan") }}</h2><p class="mt-1 text-sm text-gray-500">{{ plan ? `${t(`creditAccount.plan.modes.${plan.mode}`)} · ${t(`creditAccount.plan.intervals.${plan.interval}`)} · ${t(plan.enabled ? 'userPage.enabled' : 'userPage.disabled')}` : t("userPage.noPlan") }}</p><p v-if="plan?.next_scheduled_at" class="mt-1 text-xs text-gray-500">{{ t("userPage.nextGrant") }}: {{ new Date(plan.next_scheduled_at).toLocaleString() }}</p></div><div class="flex gap-2"><Button variant="outline" @click="openPlan">{{ t(plan ? 'userPage.editPlan' : 'userPage.createPlan') }}</Button><Button v-if="plan?.enabled" variant="outline" :disabled="busy" @click="disablePlan">{{ t("userPage.disablePlan") }}</Button></div></div></section>
      <section class="space-y-4 rounded-xl border border-gray-200 p-4 sm:p-5"><div class="flex items-center justify-between"><div><h2 class="text-base font-semibold">{{ t("userPage.keys") }}</h2><p class="text-xs text-gray-500">{{ t("userPage.keyCount", { count: keys.total }) }}</p></div><Button @click="newKey">{{ t("userPage.issueKey") }}</Button></div>
        <p v-if="keys.total === 0" class="py-5 text-center text-sm text-gray-500">{{ t("userPage.noKeys") }}</p>
        <div v-for="key in keys.items" :key="key.id" class="flex flex-col gap-3 border-t border-gray-100 py-3 sm:flex-row sm:items-center sm:justify-between"><div><p class="font-medium">{{ key.name }}</p><p class="font-mono text-xs text-gray-500">{{ key.key_prefix }}…{{ key.key_last4 }}</p><p class="text-xs text-gray-500">{{ t(key.is_enabled ? 'userPage.enabled' : 'userPage.disabled') }}<span v-if="key.expires_at"> · {{ t("userPage.expiresAt") }} {{ new Date(key.expires_at).toLocaleString() }}</span></p></div><Button variant="outline" size="sm" @click="openKey(key.id)">{{ t("userPage.manageKey") }}</Button></div>
        <div v-if="keys.total > KEY_PAGE_SIZE" class="flex justify-end gap-2"><Button variant="outline" size="sm" :disabled="keyPage === 0" @click="keyPageChange(-1)">{{ t("userPage.previous") }}</Button><Button variant="outline" size="sm" :disabled="(keyPage + 1) * KEY_PAGE_SIZE >= keys.total" @click="keyPageChange(1)">{{ t("userPage.next") }}</Button></div>
      </section>
    </div>
    <template #modals>
      <Dialog :open="walletOpen" @update:open="walletOpen = $event"><DialogContent><DialogHeader><DialogTitle>{{ t("userPage.adjustWallet") }}</DialogTitle></DialogHeader><form id="wallet-adjust-form" class="space-y-4" @submit.prevent="adjustWallet"><div><Label for="wallet-operation">{{ t("userPage.operation") }}</Label><Select v-model="adjustmentOperation"><SelectTrigger id="wallet-operation" class="mt-1 w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ADD">{{ t("userPage.add") }}</SelectItem><SelectItem value="DEDUCT">{{ t("userPage.deduct") }}</SelectItem><SelectItem value="SET_TO">{{ t("userPage.setTo") }}</SelectItem></SelectContent></Select></div><CreditMoneyInput id="wallet-amount" v-model="adjustmentAmount" :label="t('userPage.amount')" :currency="user?.wallet.currency_code ?? 'CNY'" required /><div><Label for="wallet-reason">{{ t("userPage.reason") }}</Label><Textarea id="wallet-reason" v-model="adjustmentReason" maxlength="500" required class="mt-1" /></div></form><DialogFooter><Button variant="outline" @click="walletOpen = false">{{ t("common.cancel") }}</Button><Button type="submit" form="wallet-adjust-form" :disabled="busy">{{ t("userPage.save") }}</Button></DialogFooter></DialogContent></Dialog>
      <Dialog :open="planOpen" @update:open="planOpen = $event"><DialogContent><DialogHeader><DialogTitle>{{ t(plan ? 'userPage.editPlan' : 'userPage.createPlan') }}</DialogTitle></DialogHeader><form id="user-plan-form" @submit.prevent="savePlan"><CreditPlanFields id-prefix="user-plan" v-model="planDraft" :currency="user?.wallet.currency_code ?? 'CNY'" /></form><DialogFooter><Button variant="outline" @click="planOpen = false">{{ t("common.cancel") }}</Button><Button type="submit" form="user-plan-form" :disabled="busy">{{ t("userPage.save") }}</Button></DialogFooter></DialogContent></Dialog>
      <UserKeyDialog v-if="user" :key="user.id" v-model:open="keyEditorOpen" :user-id="user.id" :detail="keyEditorDetail" @saved="keySaved" />
      <Drawer :open="keyDrawerOpen" @update:open="closeKey"><DrawerContent class="flex flex-col p-0"><DrawerHeader class="border-b border-gray-200 px-4 py-4"><DrawerTitle>{{ keyDetail?.key.name ?? t('userPage.keys') }}</DrawerTitle></DrawerHeader><div v-if="keyDetail" class="space-y-5 overflow-y-auto p-4 text-sm"><p class="font-mono text-xs text-gray-500">{{ keyDetail.key.key_prefix }}…{{ keyDetail.key.key_last4 }}</p><p>{{ t(keyDetail.key.is_enabled ? 'userPage.enabled' : 'userPage.disabled') }}</p><p v-if="keyDetail.key.description" class="text-gray-600">{{ keyDetail.key.description }}</p><p v-if="keyDetail.key.expires_at" class="text-gray-600">{{ t("userPage.expiresAt") }}: {{ new Date(keyDetail.key.expires_at).toLocaleString() }}</p><div class="flex flex-wrap gap-2"><Button variant="outline" size="sm" @click="editKey">{{ t("userPage.editKey") }}</Button><Button v-if="keyDetail.key.can_reveal" variant="outline" size="sm" :disabled="busy" @click="keyAction('reveal')">{{ t("userPage.reveal") }}</Button><Button variant="outline" size="sm" :disabled="busy" @click="keyAction('rotate')">{{ t("userPage.rotate") }}</Button><Button variant="outline" size="sm" @click="newSecret = ''; setSecretOpen = true">{{ t("userPage.setSecret") }}</Button><Button variant="destructive" size="sm" :disabled="busy" @click="keyAction('revoke')">{{ t("userPage.revoke") }}</Button></div></div></DrawerContent></Drawer>
      <Dialog :open="issued !== null" @update:open="() => undefined"><DialogContent layer="nested" :show-close-button="false" @escape-key-down.prevent @pointer-down-outside.prevent @interact-outside.prevent><DialogHeader><DialogTitle>{{ t("userPage.secretTitle") }}</DialogTitle></DialogHeader><p class="text-sm text-gray-500">{{ t(issued?.key.can_reveal ? 'userPage.secretRecoverable' : 'userPage.secretOneTime') }}</p><Textarea v-if="issued" :model-value="issued.api_key" readonly class="font-mono" /><DialogFooter><Button variant="outline" @click="copySecret">{{ t("userPage.copy") }}</Button><Button @click="issued = null">{{ t("userPage.secretAcknowledge") }}</Button></DialogFooter></DialogContent></Dialog>
      <Dialog :open="setSecretOpen" @update:open="setSecretOpen = $event"><DialogContent layer="nested"><DialogHeader><DialogTitle>{{ t("userPage.setSecret") }}</DialogTitle></DialogHeader><form id="set-user-key-secret-form" @submit.prevent="saveSecret"><Label for="new-user-key-secret">{{ t("userPage.newSecret") }}</Label><Input id="new-user-key-secret" v-model="newSecret" autocomplete="off" spellcheck="false" required class="mt-1 font-mono" /></form><DialogFooter><Button variant="outline" @click="setSecretOpen = false">{{ t("common.cancel") }}</Button><Button type="submit" form="set-user-key-secret-form" :disabled="busy || !newSecret">{{ t("userPage.save") }}</Button></DialogFooter></DialogContent></Dialog>
      <OneTimeUserPasswordDialog :username="user?.username ?? ''" :password="issuedPassword" @close="closeIssuedPassword" />
    </template>
  </CrudPageLayout>
</template>
