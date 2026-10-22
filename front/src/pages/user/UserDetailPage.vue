<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { isUserEditConflict } from "./userState";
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
import { buildCreditAdjustmentPayload, buildCreditPlanPayload, emptyCreditPlanDraft, newCreditOperationId, planDraftFromPlan, type CreditPlanDraft } from "@/composables/creditAccountState";
import { adjustUserWallet, disableUserPlan, enableUserPlan, getUser, getUserKey, getUserPlan, listUserKeys, replaceUserPlan, resetUserPassword, revealUserKey, revokeUserKey, rotateUserKey, setUserKeySecret, updateUser } from "@/services/users";
import { getUsageStatistics } from "@/services/statistics";
import { isManagerReauthCancelled } from "@/services/managerReauth";
import { useAuthStore } from "@/store/authStore";
import { confirm, toastController } from "@/services/uiFeedback";
import type { CreditAdjustmentOperation } from "@/services/types/creditAccounts";
import type { StatisticsPage } from "@/services/types/statistics";
import type { User, UserKeyDetail, UserKeyIssued, UserKeyPage, UserPlan, UserWalletAdjustment } from "@/services/types/users";
import { formatIntegerString, formatPicoAmountString, isNegativePicoAmountString } from "@/utils/exactAmounts";
import { tokenValueState } from "@/utils/statisticsPresentation";
import { normalizeError } from "@/utils/error";
import { buildUserUpdate, committedUserReceipt, committedUserChildReceipt, type UserChildCommittedReceipt } from "./userState";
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
const userConflict = ref(false);
const userSavedNotice = ref(route.query.saved === "1");
const savedUserReadFailed = ref(false);
const savedUserPending = ref(route.query.saved === "1");
const childSavedReceipt = ref<UserChildCommittedReceipt | null>(null);
const childSavedPending = ref(false);
const childSavedReadFailed = ref(false);
const childSecretUnavailable = ref(false);
const childSavedRevoked = ref(false);
const walletOpen = ref(false);
const lastAdjustment = ref<UserWalletAdjustment | null>(null);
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
  const quantity = usage.value?.current.totals.usage.known_token_lower_bound;
  return quantity ? tokenValueState(quantity.known_sum, [quantity]) : null;
});
const usageWalletDebit = computed(() => {
  const currency = user.value?.wallet.currency_code;
  const amount = currency ? usage.value?.current.totals.wallet?.currencies[currency]?.known_debit_picos : null;
  return formatPicoAmountString(amount, currency);
});
const usageWalletPartial = computed(() => {
  const currency = user.value?.wallet.currency_code;
  const money = currency ? usage.value?.current.totals.wallet?.currencies[currency] : null;
  return !!money && (BigInt(money.unknown_requests) > 0n || BigInt(money.partial_requests) > 0n);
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
    const page = await getUsageStatistics(
      { preset:"LAST_THIRTY_DAYS", filters: { user_id: String(id) }, metric: "WALLET_DEBIT" },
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
  userConflict.value = false;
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
    syncUser(nextUser); savedUserPending.value = false; savedUserReadFailed.value = false; plan.value = nextPlan; keys.value = nextKeys;
    void loadUsage(nextUser.id);
    const linked = typeof route.query.key_id === "string" && /^[1-9]\d*$/.test(route.query.key_id) ? Number(route.query.key_id) : null;
    if (linked && Number.isSafeInteger(linked)) await openKey(linked);
  } catch (cause) { if (isCurrent(id) && !controller.signal.aborted) { error.value = normalizeError(cause, t("common.unknownError")).message; if (userSavedNotice.value) savedUserReadFailed.value = true; } }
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
  if (!user.value || savedUserPending.value || busy.value) return;
  const id = user.value.id;
  let payload;
  try { payload = buildUserUpdate({ revision: user.value.revision, policyRevision: user.value.policy_revision, nickname: nickname.value, isEnabled: user.value.role === "admin" ? true : enabled.value, rpm: rpm.value, concurrency: concurrency.value }); }
  catch (cause) { toastController.error(t(cause instanceof Error && cause.message === "INVALID_LIMIT" ? "userPage.invalidLimit" : "userPage.invalidNickname")); return; }
  busy.value = true;
  try {
    const result = await updateUser(id, payload);
    if (!isCurrent(id) || result.id !== id) return;
    syncUser(result); toastController.success(t(payload.is_enabled ? "userPage.userEnabledSaved" : "userPage.userDisabledSaved"));
  }
  catch (cause) {
    if (!isCurrent(id)) return;
    const saved = committedUserReceipt(cause);
    if (saved?.id === id) {
      userSavedNotice.value = true; savedUserPending.value = true;
      await readSavedUser(id);
    } else if (isUserEditConflict(cause)) {
      const draft = { nickname: nickname.value, enabled: enabled.value, rpm: rpm.value, concurrency: concurrency.value };
      try {
        await reloadUser(id);
        nickname.value = draft.nickname; enabled.value = draft.enabled;
        rpm.value = draft.rpm; concurrency.value = draft.concurrency;
        userConflict.value = true;
        toastController.warn(t("userPage.editConflict"));
      } catch { if (isCurrent(id)) toastController.error(t("userPage.editConflictReadFailed")); }
    } else toastController.error(normalizeError(cause, t("common.unknownError")).message);
  }
  finally { busy.value = false; }
}
async function readSavedUser(id = userId.value) {
  try { await reloadUser(id); if (isCurrent(id)) { savedUserReadFailed.value = false; savedUserPending.value = false; } }
  catch { if (isCurrent(id)) savedUserReadFailed.value = true; }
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
async function readSavedChild() {
  const receipt = childSavedReceipt.value;
  const id = userId.value;
  if (!receipt || receipt.userId !== id || !isCurrent(id)) return;
  try {
    const [nextUser, nextPlan, nextKeys, nextKey] = await Promise.all([
      getUser(id), getUserPlan(id), listUserKeys(id, KEY_PAGE_SIZE, 0),
      receipt.type === "USER_KEY" && !childSavedRevoked.value ? getUserKey(id, receipt.id) : Promise.resolve(null),
    ]);
    if (!isCurrent(id) || childSavedReceipt.value !== receipt || nextUser.id !== id) return;
    if (nextKey && nextKey.key.user_id !== id) return;
    syncUser(nextUser); plan.value = nextPlan; keys.value = nextKeys; keyPage.value = 0;
    if (receipt.type === "USER_KEY") { keyDetail.value = nextKey; keyDrawerOpen.value = !!nextKey; }
    childSavedPending.value = false; childSavedReadFailed.value = false;
  } catch { if (isCurrent(id) && childSavedReceipt.value === receipt) childSavedReadFailed.value = true; }
}
async function childCommitted(receipt: UserChildCommittedReceipt, secretChanged = false, revoked = false) {
  if (!isCurrent(receipt.userId)) return;
  childSavedReceipt.value = receipt; childSavedPending.value = true; childSavedReadFailed.value = false;
  childSecretUnavailable.value = secretChanged; childSavedRevoked.value = revoked;
  walletOpen.value = false; planOpen.value = false; keyEditorOpen.value = false; setSecretOpen.value = false;
  adjustmentAmount.value = ""; adjustmentReason.value = ""; newSecret.value = ""; issued.value = null;
  if (receipt.type === "USER_KEY" && revoked) closeKey(false);
  if (receipt.type === "USER_KEY" && !revoked) void router.replace({ query: { ...route.query, key_id: String(receipt.id) } });
  await readSavedChild();
}
async function handleChildSaved(cause: unknown, type: UserChildCommittedReceipt["type"], expectedId?: number, secretChanged = false, revoked = false) {
  const receipt = committedUserChildReceipt(cause);
  if (!receipt || receipt.type !== type || receipt.userId !== userId.value || (expectedId !== undefined && receipt.id !== expectedId)) return false;
  await childCommitted(receipt, secretChanged, revoked); return true;
}
function openWallet() { if (childSavedPending.value) return; operationId.value = newCreditOperationId(); adjustmentOperation.value = "ADD"; adjustmentAmount.value = ""; adjustmentReason.value = ""; walletOpen.value = true; }
async function adjustWallet() {
  if (childSavedPending.value || busy.value) return;
  const id = userId.value;
  let payload;
  try { payload = buildCreditAdjustmentPayload({ operationId: operationId.value, operation: adjustmentOperation.value, amount: adjustmentAmount.value, reason: adjustmentReason.value }); }
  catch { toastController.error(t("userPage.invalidAdjustment")); return; }
  busy.value = true;
  try { const result = await adjustUserWallet(id, payload); if (!isCurrent(id) || !user.value) return; walletOpen.value = false; lastAdjustment.value = result; user.value = { ...user.value, wallet: result.wallet }; toastController.success(t("userPage.walletUpdated")); }
  catch (cause) { if (isCurrent(id) && !await handleChildSaved(cause, "USER_WALLET")) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
  finally { busy.value = false; }
}
function openPlan() { if (childSavedPending.value) return; planDraft.value = planDraftFromPlan(plan.value); planOpen.value = true; }
async function savePlan() {
  if (childSavedPending.value || busy.value) return;
  const id = userId.value;
  let payload;
  try { payload = buildCreditPlanPayload(planDraft.value); }
  catch { toastController.error(t("userPage.invalidPlan")); return; }
  busy.value = true;
  try {
    const result = await replaceUserPlan(id, plan.value?.revision ?? null, payload);
    if (!isCurrent(id)) return;
    plan.value = result; planOpen.value = false;
    try { await reloadUser(id); }
    catch { if (isCurrent(id)) await childCommitted({ type: "USER_PLAN", userId: id, revision: result.revision }); return; }
    if (isCurrent(id)) toastController.success(t("userPage.planSaved"));
  }
  catch (cause) { if (isCurrent(id) && !await handleChildSaved(cause, "USER_PLAN")) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
  finally { busy.value = false; }
}
async function disablePlan() {
  if (childSavedPending.value || busy.value) return;
  const id = userId.value;
  const currentPlan = plan.value;
  if (!currentPlan || !await confirm({ title: t("userPage.disablePlanConfirm"), confirmText: t("userPage.disablePlan") }) || !isCurrent(id)) return;
  busy.value = true;
  try { const result = await disableUserPlan(id, currentPlan.revision); if (!isCurrent(id)) return; plan.value = result; toastController.success(t("userPage.planDisabled")); }
  catch (cause) { if (isCurrent(id) && !await handleChildSaved(cause, "USER_PLAN")) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
  finally { busy.value = false; }
}
async function enablePlan() {
  if (childSavedPending.value || busy.value || !plan.value) return;
  const id = userId.value, revision = plan.value.revision;
  busy.value = true;
  try {
    const result = await enableUserPlan(id, revision);
    if (!isCurrent(id)) return;
    plan.value = result;
    try { await reloadUser(id); }
    catch { if (isCurrent(id)) await childCommitted({ type: "USER_PLAN", userId: id, revision: result.revision }); return; }
    toastController.success(t("userPage.planEnabled"));
  } catch (cause) { if (isCurrent(id) && !await handleChildSaved(cause, "USER_PLAN")) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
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
function editKey() { if (childSavedPending.value) return; keyEditorDetail.value = keyDetail.value; keyEditorOpen.value = true; }
function newKey() { if (childSavedPending.value) return; keyEditorDetail.value = null; keyEditorOpen.value = true; }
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
  if (childSavedPending.value || busy.value) return;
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
  } catch (cause) { if (isCurrent(ownerId) && !isManagerReauthCancelled(cause) && !await handleChildSaved(cause, "USER_KEY", key.id, action === "rotate", action === "revoke")) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
  finally { busy.value = false; }
}
async function saveSecret() {
  if (childSavedPending.value || busy.value) return;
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
  catch (cause) { if (isCurrent(ownerId) && !isManagerReauthCancelled(cause) && !await handleChildSaved(cause, "USER_KEY", key.id)) toastController.error(normalizeError(cause, t("common.unknownError")).message); }
  finally { busy.value = false; }
}
async function copySecret() {
  if (!issued.value) return;
  try { await navigator.clipboard.writeText(issued.value.api_key); toastController.success(t("userPage.copied")); }
  catch { toastController.error(t("userPage.copyFailed")); }
}
function keyPageChange(delta: number) { keyPage.value += delta; void reloadKeys(); }
function clearSensitiveState() {
  lastAdjustment.value = null;
  issued.value = null; newSecret.value = ""; issuedPassword.value = null;
  childSavedReceipt.value = null; childSavedPending.value = false; childSavedReadFailed.value = false; childSecretUnavailable.value = false;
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
    <template #navigation>
      <div v-if="childSavedReceipt" role="alert" class="space-y-2 border-b border-amber-200 py-3 text-sm text-amber-900">
        <p>{{ t(childSavedReadFailed ? 'userPage.childSavedReadFailed' : 'userPage.childSaved') }}</p>
        <p v-if="childSecretUnavailable">{{ t('userPage.savedKeySecretUnavailable') }}</p>
        <Button v-if="childSavedPending" variant="outline" size="sm" :disabled="busy" @click="readSavedChild">{{ t('userPage.checkAgain') }}</Button>
      </div>
      <div v-if="userSavedNotice" role="alert" class="space-y-2 border-b border-amber-200 py-3 text-sm text-amber-900">
        <p>{{ t(savedUserReadFailed ? 'userPage.savedReadFailed' : route.query.created === '1' ? 'userPage.createdSaved' : 'userPage.commandSaved') }}</p>
        <Button v-if="savedUserPending" variant="outline" size="sm" :disabled="busy" @click="readSavedUser()">{{ t('userPage.checkAgain') }}</Button>
      </div>
    </template>
    <template #actions><Button variant="outline" @click="router.push({ name: RouteName.User })">{{ t("userPage.back") }}</Button></template>
    <template #error="{ error: message }"><div role="alert" class="space-y-2 rounded-lg border p-5 text-sm text-red-700">{{ message }}<Button variant="outline" @click="load">{{ t("userPage.retry") }}</Button></div></template>
    <div v-if="user" class="space-y-6">
      <section class="space-y-4 rounded-xl border border-gray-200 p-4 sm:p-5"><h2 class="text-base font-semibold text-gray-900">{{ t("userPage.profile") }}</h2>
        <p v-if="userConflict" role="status" class="text-sm text-gray-600" data-user-edit-conflict>{{ t("userPage.editConflictCurrent", { nickname: user.nickname, enabled: t(user.is_enabled ? 'userPage.enabled' : 'userPage.disabled'), rpm: user.rate_limit_rpm ?? t('userPage.unlimited'), concurrency: user.max_concurrent_requests ?? t('userPage.unlimited') }) }}</p>
        <div class="grid gap-4 sm:grid-cols-2">
          <div><Label for="detail-username">{{ t("userPage.username") }}</Label><Input id="detail-username" :model-value="user.username" readonly class="mt-1 bg-gray-50" /><p class="mt-1 text-xs text-gray-500">{{ t("userPage.usernameImmutable") }}</p></div>
          <div><Label for="detail-nickname">{{ t("userPage.nickname") }}</Label><Input id="detail-nickname" v-model="nickname" class="mt-1" /></div>
          <div><Label for="detail-rpm">{{ t("userPage.rpm") }}</Label><Input id="detail-rpm" v-model="rpm" inputmode="numeric" class="mt-1" :placeholder="t('userPage.unlimited')" /><p class="mt-1 text-xs text-gray-500">{{ t("userPage.blankUnlimited") }}</p></div>
          <div><Label for="detail-concurrency">{{ t("userPage.concurrency") }}</Label><Input id="detail-concurrency" v-model="concurrency" inputmode="numeric" class="mt-1" :placeholder="t('userPage.unlimited')" /><p class="mt-1 text-xs text-gray-500">{{ t("userPage.blankUnlimited") }}</p></div>
        </div>
        <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between"><div v-if="user.role !== 'admin'" class="flex items-center gap-3"><Switch id="detail-enabled" v-model="enabled" /><Label for="detail-enabled">{{ t("userPage.enabled") }}</Label><span class="text-xs text-gray-500">{{ t("userPage.enabledHelp") }}</span></div><Button :disabled="busy || savedUserPending" @click="saveUser">{{ t("userPage.save") }}</Button></div>
      </section>
      <UserGroupMembershipSection :user-id="user.id" />
      <UserSecuritySection :key="user.id" :user="user" :refresh="reloadUser" />
      <section class="space-y-3 rounded-xl border border-gray-200 p-4 sm:p-5"><div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between"><div><h2 class="text-base font-semibold">{{ t("userPage.loginCredential") }}</h2><p class="mt-1 text-sm" :class="user.has_password ? 'text-gray-600' : 'text-amber-700'">{{ t(user.has_password ? 'userPage.passwordReady' : 'userPage.passwordMissing') }}</p><p class="text-xs text-gray-500">{{ t("userPage.credentialRevision", { revision: user.credential_revision }) }}</p></div><Button v-if="user.role !== 'admin'" variant="outline" :disabled="busy || resetError" @click="resetPassword">{{ t(user.has_password ? 'userPage.resetPassword' : 'userPage.initializePassword') }}</Button></div><div v-if="resetOutcomeUnknown" role="alert" class="space-y-2 rounded-lg border border-amber-200 bg-amber-50 p-3 text-sm text-amber-900"><p>{{ t(resetError ? 'userPage.resetStatusUnavailable' : 'userPage.resetUnknown') }}</p><Button variant="outline" size="sm" :disabled="busy" @click="refreshPasswordStatus">{{ t("userPage.checkAgain") }}</Button></div></section>
      <section class="space-y-4 rounded-xl border border-gray-200 p-4 sm:p-5"><div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between"><div><h2 class="text-base font-semibold">{{ t("userPage.wallet") }}</h2><p class="mt-1 text-2xl font-semibold tabular-nums">{{ formatPicoAmountString(user.wallet.available_amount_picos, user.wallet.currency_code) }}</p><p class="mt-1 text-xs text-gray-500">{{ t("userPage.consumed") }}: {{ formatPicoAmountString(user.wallet.consumed_amount_picos, user.wallet.currency_code) }}</p></div><Button variant="outline" :disabled="childSavedPending" @click="openWallet">{{ t("userPage.adjustWallet") }}</Button></div>
        <p v-if="isNegativePicoAmountString(user.wallet.available_amount_picos)" class="text-sm text-red-700">{{ t("userPage.negativeBalance") }}</p><p v-if="user.wallet.unknown_exposure_count" class="text-xs text-amber-700">{{ t("userPage.unknownExposure", { count: user.wallet.unknown_exposure_count }) }}</p>
      </section>
      <dl v-if="lastAdjustment" class="grid grid-cols-1 gap-3 border-b border-gray-100 pb-4 text-sm sm:grid-cols-2" data-wallet-adjustment-receipt>
        <div><dt class="text-xs text-gray-500">{{ t('userPage.adjustmentDelta') }}</dt><dd class="mt-1 tabular-nums">{{ formatPicoAmountString(lastAdjustment.applied_delta_picos, user.wallet.currency_code) }}</dd></div>
        <div><dt class="text-xs text-gray-500">{{ t('userPage.adjustmentHistoricalResult') }}</dt><dd class="mt-1 tabular-nums">{{ formatPicoAmountString(lastAdjustment.resulting_available_amount_picos, user.wallet.currency_code) }}</dd></div>
      </dl>
      <section id="user-usage-summary" class="space-y-4 rounded-xl border border-gray-200 p-4 sm:p-5">
        <div class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
          <div><h2 class="text-base font-semibold">{{ t("userPage.usageSummary") }}</h2><p class="text-xs text-gray-500">{{ t("userPage.lastThirtyDays") }}</p></div>
          <Button variant="outline" @click="router.push({ name: RouteName.UsageStatistics, query: { st_user: String(user.id) } })">{{ t("userPage.viewUsage") }}</Button>
        </div>
        <p v-if="usageLoading" class="text-sm text-gray-500">{{ t("common.loading") }}</p>
        <div v-else-if="usageError" class="flex items-center gap-2 text-sm text-gray-600"><span>{{ t("userPage.usageUnavailable") }}</span><Button variant="outline" size="sm" @click="loadUsage(user.id)">{{ t("userPage.retry") }}</Button></div>
        <div v-else-if="usage" class="grid gap-3 sm:grid-cols-3">
          <div class="rounded-lg bg-gray-50 p-3"><p class="text-xs text-gray-500">{{ t("usageStatistics.cards.requests") }}</p><p class="mt-1 text-lg font-semibold tabular-nums">{{ formattedCount(usage.current.totals.requests.total) }}</p></div>
          <div class="rounded-lg bg-gray-50 p-3"><p class="text-xs text-gray-500">{{ t("userPage.knownTokens") }}</p><p class="mt-1 text-lg font-semibold tabular-nums">{{ usageTokens?.known === null ? t("homeStats.noValidData") : formattedCount(usageTokens?.known ?? "") }}<span v-if="usageTokens?.partial" class="ml-1 text-xs font-normal text-amber-700">{{ t("homeStats.partial") }}</span></p></div>
          <div class="rounded-lg bg-gray-50 p-3"><p class="text-xs text-gray-500">{{ t("userPage.knownWalletDebit") }}</p><p class="mt-1 text-lg font-semibold tabular-nums">{{ usageWalletDebit ?? t("homeStats.noValidData") }}<span v-if="usageWalletPartial" class="ml-1 text-xs font-normal text-amber-700">{{ t("homeStats.partial") }}</span></p></div>
        </div>
      </section>
      <section class="flex flex-col gap-4 rounded-xl border border-gray-200 p-4 sm:p-5">
        <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div><h2 class="text-base font-semibold">{{ t("userPage.plan") }}</h2><p class="mt-1 text-sm text-gray-500">{{ plan ? `${t(`creditAccount.plan.modes.${plan.mode}`)} · ${t(`creditAccount.plan.intervals.${plan.interval}`)} · ${t(plan.enabled ? 'userPage.enabled' : 'userPage.disabled')}` : t("userPage.noPlan") }}</p></div>
          <div class="flex flex-wrap gap-2"><Button variant="outline" :disabled="busy || childSavedPending" @click="openPlan">{{ t(plan ? 'userPage.editPlan' : 'userPage.createPlan') }}</Button><Button v-if="plan?.enabled" variant="outline" :disabled="busy || childSavedPending" @click="disablePlan">{{ t("userPage.disablePlan") }}</Button><Button v-else-if="plan" variant="outline" :disabled="busy || childSavedPending" @click="enablePlan">{{ t("userPage.enablePlan") }}</Button></div>
        </div>
        <dl v-if="plan" class="grid grid-cols-1 gap-3 text-sm sm:grid-cols-2">
          <div><dt class="text-xs text-gray-500">{{ t(plan.mode === 'FIXED_GRANT' ? 'creditAccount.plan.grantAmount' : 'creditAccount.plan.targetAmount') }}</dt><dd class="mt-1 break-all tabular-nums">{{ formatPicoAmountString(plan.amount_picos, user.wallet.currency_code) }}</dd></div>
          <div v-if="plan.mode === 'FIXED_GRANT'"><dt class="text-xs text-gray-500">{{ t('creditAccount.plan.capAmount') }}</dt><dd class="mt-1 break-all tabular-nums">{{ plan.cap_amount_picos === null ? t('creditAccount.plan.noCap') : formatPicoAmountString(plan.cap_amount_picos, user.wallet.currency_code) }}</dd></div>
          <div><dt class="text-xs text-gray-500">{{ t('selfCredit.timezone') }}</dt><dd class="mt-1">{{ plan.timezone }}</dd></div>
          <div v-if="plan.next_scheduled_at !== null"><dt class="text-xs text-gray-500">{{ t('userPage.nextGrant') }}</dt><dd class="mt-1">{{ new Date(plan.next_scheduled_at).toLocaleString() }}</dd></div>
        </dl>
        <p v-if="plan && !user.is_enabled" class="text-sm text-gray-600">{{ t('userPage.planUserDisabled') }}</p>
        <p v-else-if="plan && !plan.enabled" class="text-xs text-gray-500">{{ t('userPage.planEnableHelp') }}</p>
      </section>
      <section class="space-y-4 rounded-xl border border-gray-200 p-4 sm:p-5"><div class="flex items-center justify-between"><div><h2 class="text-base font-semibold">{{ t("userPage.keys") }}</h2><p class="text-xs text-gray-500">{{ t("userPage.keyCount", { count: keys.total }) }}</p></div><Button :disabled="childSavedPending" @click="newKey">{{ t("userPage.issueKey") }}</Button></div>
        <p v-if="keys.total === 0" class="py-5 text-center text-sm text-gray-500">{{ t("userPage.noKeys") }}</p>
        <div v-for="key in keys.items" :key="key.id" class="flex flex-col gap-3 border-t border-gray-100 py-3 sm:flex-row sm:items-center sm:justify-between"><div><p class="font-medium">{{ key.name }}</p><p class="font-mono text-xs text-gray-500">{{ key.key_mask }}</p><p class="text-xs text-gray-500">{{ t(key.is_enabled ? 'userPage.enabled' : 'userPage.disabled') }}<span v-if="key.expires_at"> · {{ t("userPage.expiresAt") }} {{ new Date(key.expires_at).toLocaleString() }}</span></p></div><Button variant="outline" size="sm" @click="openKey(key.id)">{{ t("userPage.manageKey") }}</Button></div>
        <div v-if="keys.total > KEY_PAGE_SIZE" class="flex justify-end gap-2"><Button variant="outline" size="sm" :disabled="keyPage === 0" @click="keyPageChange(-1)">{{ t("userPage.previous") }}</Button><Button variant="outline" size="sm" :disabled="(keyPage + 1) * KEY_PAGE_SIZE >= keys.total" @click="keyPageChange(1)">{{ t("userPage.next") }}</Button></div>
      </section>
    </div>
    <template #modals>
      <Dialog :open="walletOpen" @update:open="walletOpen = $event"><DialogContent><DialogHeader><DialogTitle>{{ t("userPage.adjustWallet") }}</DialogTitle></DialogHeader><form id="wallet-adjust-form" class="space-y-4" @submit.prevent="adjustWallet"><div><Label for="wallet-operation">{{ t("userPage.operation") }}</Label><Select v-model="adjustmentOperation" :disabled="busy"><SelectTrigger id="wallet-operation" class="mt-1 w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="ADD">{{ t("userPage.add") }}</SelectItem><SelectItem value="DEDUCT">{{ t("userPage.deduct") }}</SelectItem><SelectItem value="SET_TO">{{ t("userPage.setTo") }}</SelectItem></SelectContent></Select></div><CreditMoneyInput id="wallet-amount" v-model="adjustmentAmount" :disabled="busy" :label="t('userPage.amount')" :currency="user?.wallet.currency_code ?? 'CNY'" required /><div><Label for="wallet-reason">{{ t("userPage.reason") }}</Label><Textarea id="wallet-reason" v-model="adjustmentReason" :disabled="busy" maxlength="500" required class="mt-1" /></div></form><DialogFooter><Button variant="outline" @click="walletOpen = false">{{ t("common.cancel") }}</Button><Button type="submit" form="wallet-adjust-form" :disabled="busy">{{ t("userPage.save") }}</Button></DialogFooter></DialogContent></Dialog>
      <Dialog :open="planOpen" @update:open="planOpen = $event"><DialogContent><DialogHeader><DialogTitle>{{ t(plan ? 'userPage.editPlan' : 'userPage.createPlan') }}</DialogTitle></DialogHeader><form id="user-plan-form" class="flex flex-col gap-4" @submit.prevent="savePlan"><p class="text-sm text-gray-500">{{ t("userPage.planSaveHelp") }}</p><CreditPlanFields id-prefix="user-plan" v-model="planDraft" :currency="user?.wallet.currency_code ?? 'CNY'" :disabled="busy" /></form><DialogFooter><Button variant="outline" @click="planOpen = false">{{ t("common.cancel") }}</Button><Button type="submit" form="user-plan-form" :disabled="busy">{{ t("userPage.save") }}</Button></DialogFooter></DialogContent></Dialog>
      <UserKeyDialog v-if="user" :key="user.id" v-model:open="keyEditorOpen" :user-id="user.id" :detail="keyEditorDetail" @saved="keySaved" @committed="childCommitted" />
      <Drawer :open="keyDrawerOpen" @update:open="closeKey"><DrawerContent class="flex flex-col p-0"><DrawerHeader class="border-b border-gray-200 px-4 py-4"><DrawerTitle>{{ keyDetail?.key.name ?? t('userPage.keys') }}</DrawerTitle></DrawerHeader><div v-if="keyDetail" class="space-y-5 overflow-y-auto p-4 text-sm"><p class="font-mono text-xs text-gray-500">{{ keyDetail.key.key_mask }}</p><p>{{ t(keyDetail.key.is_enabled ? 'userPage.enabled' : 'userPage.disabled') }}</p><p v-if="keyDetail.key.description" class="text-gray-600">{{ keyDetail.key.description }}</p><p v-if="keyDetail.key.expires_at" class="text-gray-600">{{ t("userPage.expiresAt") }}: {{ new Date(keyDetail.key.expires_at).toLocaleString() }}</p><div class="flex flex-wrap gap-2"><Button variant="outline" size="sm" @click="editKey">{{ t("userPage.editKey") }}</Button><Button v-if="keyDetail.key.can_reveal" variant="outline" size="sm" :disabled="busy" @click="keyAction('reveal')">{{ t("userPage.reveal") }}</Button><Button variant="outline" size="sm" :disabled="busy" @click="keyAction('rotate')">{{ t("userPage.rotate") }}</Button><Button variant="outline" size="sm" @click="newSecret = ''; setSecretOpen = true">{{ t("userPage.setSecret") }}</Button><Button variant="destructive" size="sm" :disabled="busy" @click="keyAction('revoke')">{{ t("userPage.revoke") }}</Button></div></div></DrawerContent></Drawer>
      <Dialog :open="issued !== null" @update:open="() => undefined"><DialogContent layer="nested" :show-close-button="false" @escape-key-down.prevent @pointer-down-outside.prevent @interact-outside.prevent><DialogHeader><DialogTitle>{{ t("userPage.secretTitle") }}</DialogTitle></DialogHeader><p class="text-sm text-gray-500">{{ t(issued?.key.can_reveal ? 'userPage.secretRecoverable' : 'userPage.secretOneTime') }}</p><Textarea v-if="issued" :model-value="issued.api_key" readonly class="font-mono" /><DialogFooter><Button variant="outline" @click="copySecret">{{ t("userPage.copy") }}</Button><Button @click="issued = null">{{ t("userPage.secretAcknowledge") }}</Button></DialogFooter></DialogContent></Dialog>
      <Dialog :open="setSecretOpen" @update:open="setSecretOpen = $event"><DialogContent layer="nested"><DialogHeader><DialogTitle>{{ t("userPage.setSecret") }}</DialogTitle></DialogHeader><form id="set-user-key-secret-form" @submit.prevent="saveSecret"><Label for="new-user-key-secret">{{ t("userPage.newSecret") }}</Label><Input id="new-user-key-secret" v-model="newSecret" autocomplete="off" spellcheck="false" required class="mt-1 font-mono" /></form><DialogFooter><Button variant="outline" @click="setSecretOpen = false">{{ t("common.cancel") }}</Button><Button type="submit" form="set-user-key-secret-form" :disabled="busy || !newSecret">{{ t("userPage.save") }}</Button></DialogFooter></DialogContent></Dialog>
      <OneTimeUserPasswordDialog :username="user?.username ?? ''" :password="issuedPassword" @close="closeIssuedPassword" />
    </template>
  </CrudPageLayout>
</template>
