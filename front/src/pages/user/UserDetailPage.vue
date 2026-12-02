<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { RouteName } from "@/router/route-names";
import { isUserEditConflict } from "./userState";
import TokenAmount from "@/components/TokenAmount.vue";
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import { ArrowLeft, KeyRound, Plus, X } from "lucide-vue-next";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Drawer, DrawerContent, DrawerHeader, DrawerTitle } from "@/components/ui/drawer";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";
import CreditMoneyInput from "@/components/credit/CreditMoneyInput.vue";
import CreditPlanFields from "@/components/credit/CreditPlanFields.vue";
import { buildCreditAdjustmentPayload, buildCreditPlanPayload, emptyCreditPlanDraft, newCreditOperationId, planDraftFromPlan, type CreditPlanDraft } from "@/composables/creditAccountState";
import { adjustUserWallet, disableUserPlan, enableUserPlan, getUser, getUserKey, getUserPlan, listUserKeys, replaceUserPlan, resetUserPassword, revealUserKey, revokeUserKey, rotateUserKey, setUserKeySecret, updateUser } from "@/services/users";
import { getStatisticsCurrent } from "@/services/statistics";
import { isManagerReauthCancelled } from "@/services/managerReauth";
import { useAuthStore } from "@/store/authStore";
import { confirm, toastController } from "@/services/uiFeedback";
import type { CreditAdjustmentOperation } from "@/services/types/creditAccounts";
import type { AdminCurrent } from "@/services/types/adminStatistics";
import type { User, UserKeyDetail, UserKeyIssued, UserKeyPage, UserPlan, UserWalletAdjustment } from "@/services/types/users";
import { formatRequestCount, formatPicoAmountString, formatAggregatePicoAmount, isNegativePicoAmountString } from "@/utils/exactAmounts";
import { adminQuantity } from "@/utils/adminStatisticsPresentation";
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
const usage = ref<AdminCurrent | null>(null);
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
const isDesktop = ref(true);
let mediaQueryList: MediaQueryList | null = null;
const updateViewport = () => {
  if (mediaQueryList) isDesktop.value = mediaQueryList.matches;
};
function roleBadgeClass(role: User["role"]): string {
  if (role === "admin") return "border-gray-900/15 bg-gray-900 text-white";
  if (role === "manager") return "border-gray-300 bg-gray-100 text-gray-800";
  return "border-gray-200/80 bg-gray-50/80 text-gray-600";
}
const usageTokens = computed(() => {
  const quantity = usage.value?.summary.usage.total;
  return quantity ? adminQuantity(quantity) : null;
});
const usageWalletDebit = computed(() => {
  const currency = user.value?.wallet.currency_code;
  const amount = currency ? usage.value?.summary.money.wallet.find(row=>row.currency===currency)?.amount_picos ?? (usage.value ? '0' : null) : null;
  return formatAggregatePicoAmount(amount, currency);
});

async function loadUsage(id: number) {
  usageController?.abort();
  const controller = new AbortController();
  usageController = controller;
  usage.value = null;
  usageError.value = false;
  usageLoading.value = true;
  try {
    const page = await getStatisticsCurrent(
      { time:{kind:"PRESET",preset:"LAST_THIRTY_DAYS"},view:"REQUEST",filters:{user_id:String(id)} },
      controller.signal,
    );
    if (usageController === controller && !controller.signal.aborted && isCurrent(id)) usage.value = page;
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
onUnmounted(() => {
  disposed = true;
  mediaQueryList?.removeEventListener("change", updateViewport);
  stopScope();
  detailController?.abort();
  usageController?.abort();
});
onMounted(() => {
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    mediaQueryList = window.matchMedia("(min-width: 768px)");
    isDesktop.value = mediaQueryList.matches;
    mediaQueryList.addEventListener("change", updateViewport);
  }
  void load();
});
</script>

<template>
  <CrudPageLayout :title="user?.nickname ?? t('userPage.detail')" :loading="loading" :error="error">
    <template #navigation>
      <div v-if="childSavedReceipt" role="alert" class="space-y-2 rounded-xl border border-amber-200 bg-amber-50 px-4 py-3 text-sm text-amber-900">
        <p>{{ t(childSavedReadFailed ? 'userPage.childSavedReadFailed' : 'userPage.childSaved') }}</p>
        <p v-if="childSecretUnavailable">{{ t('userPage.savedKeySecretUnavailable') }}</p>
        <Button v-if="childSavedPending" variant="outline" size="sm" :disabled="busy" @click="readSavedChild">{{ t('userPage.checkAgain') }}</Button>
      </div>
      <div v-if="userSavedNotice" role="alert" class="space-y-2 rounded-xl border border-amber-200 bg-amber-50 px-4 py-3 text-sm text-amber-900">
        <p>{{ t(savedUserReadFailed ? 'userPage.savedReadFailed' : route.query.created === '1' ? 'userPage.createdSaved' : 'userPage.commandSaved') }}</p>
        <Button v-if="savedUserPending" variant="outline" size="sm" :disabled="busy" @click="readSavedUser()">{{ t('userPage.checkAgain') }}</Button>
      </div>
    </template>
    <template #actions>
      <Button variant="outline" size="sm" @click="router.push({ name: RouteName.User })">
        <ArrowLeft class="h-4 w-4" />{{ t("userPage.back") }}
      </Button>
    </template>
    <template #loading>
      <div class="space-y-4">
        <div class="rounded-xl border border-gray-200/80 bg-white p-5 space-y-3">
          <div class="flex flex-wrap items-center gap-2">
            <Skeleton class="h-6 w-40" />
            <Skeleton class="h-5 w-20 rounded-full" />
            <Skeleton class="h-5 w-16 rounded-md" />
          </div>
          <Skeleton class="h-4 w-56" />
        </div>
        <div class="grid grid-cols-1 gap-4 lg:grid-cols-12">
          <div class="space-y-4 lg:col-span-7">
            <Skeleton class="h-64 w-full rounded-xl" />
            <Skeleton class="h-48 w-full rounded-xl" />
          </div>
          <div class="space-y-4 lg:col-span-5">
            <Skeleton class="h-56 w-full rounded-xl" />
            <Skeleton class="h-40 w-full rounded-xl" />
          </div>
        </div>
      </div>
    </template>
    <template #error="{ error: message }">
      <div role="alert" class="rounded-xl border border-red-200 bg-red-50 px-4 py-4 text-sm text-red-700">
        <p>{{ message }}</p>
        <Button class="mt-3" variant="outline" size="sm" @click="load">{{ t("userPage.retry") }}</Button>
      </div>
    </template>

    <div v-if="user" class="space-y-4">
      <section class="rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
        <div class="flex flex-col gap-4 lg:flex-row lg:items-center lg:justify-between">
          <div class="min-w-0 space-y-1.5">
            <div class="flex flex-wrap items-center gap-2">
              <h2 class="text-base font-semibold tracking-tight text-gray-900">{{ user.nickname }}</h2>
              <Badge
                :class="
                  user.is_enabled
                    ? 'border-emerald-200 bg-emerald-50 text-emerald-700'
                    : 'border-gray-200 bg-gray-100 text-gray-500'
                "
                class="gap-1.5 font-medium"
              >
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full"
                  :class="user.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                />
                {{ t(user.is_enabled ? "userPage.enabled" : "userPage.disabled") }}
              </Badge>
              <Badge variant="outline" class="font-medium" :class="roleBadgeClass(user.role)">
                {{ t(`account.${user.role}Role`) }}
              </Badge>
            </div>
            <p class="font-mono text-xs text-gray-500">{{ user.username }}</p>
          </div>
          <div class="grid grid-cols-2 gap-4 border-t border-gray-100 pt-3 sm:grid-cols-3 lg:border-t-0 lg:pt-0">
            <div>
              <p class="text-[11px] text-gray-500">{{ t("userPage.balance") }}</p>
              <p
                class="mt-0.5 font-mono text-sm font-semibold tabular-nums"
                :class="isNegativePicoAmountString(user.wallet.available_amount_picos) ? 'text-red-600' : 'text-gray-900'"
              >
                {{ formatAggregatePicoAmount(user.wallet.available_amount_picos, user.wallet.currency_code) }}
              </p>
            </div>
            <div>
              <p class="text-[11px] text-gray-500">{{ t("userPage.consumed") }}</p>
              <p class="mt-0.5 font-mono text-sm font-medium tabular-nums text-gray-700">
                {{ formatAggregatePicoAmount(user.wallet.consumed_amount_picos, user.wallet.currency_code) }}
              </p>
            </div>
            <div class="col-span-2 sm:col-span-1">
              <p class="text-[11px] text-gray-500">{{ t("userPage.keys") }}</p>
              <p class="mt-0.5 font-mono text-sm font-medium tabular-nums text-gray-700">
                {{ t("userPage.keyCount", { count: keys.total }) }}
              </p>
            </div>
          </div>
        </div>
      </section>

      <div class="grid grid-cols-1 items-start gap-4 lg:grid-cols-12">
        <div class="space-y-4 lg:col-span-7">
          <section class="space-y-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
            <h2 class="text-sm font-semibold text-gray-900">{{ t("userPage.profile") }}</h2>
            <p v-if="userConflict" role="status" class="rounded-lg border border-amber-200 bg-amber-50 px-3 py-2 text-xs text-amber-900" data-user-edit-conflict>
              {{ t("userPage.editConflictCurrent", { nickname: user.nickname, enabled: t(user.is_enabled ? 'userPage.enabled' : 'userPage.disabled'), rpm: user.rate_limit_rpm ?? t('userPage.unlimited'), concurrency: user.max_concurrent_requests ?? t('userPage.unlimited') }) }}
            </p>
            <div class="grid gap-4 sm:grid-cols-2">
              <div class="space-y-1.5">
                <div class="flex items-center gap-1.5">
                  <Label for="detail-username" class="text-xs text-gray-700">{{ t("userPage.username") }}</Label>
                  <HelpHint :label="$t('common.details')" :content="t('userPage.usernameImmutable')" />
                </div>
                <Input id="detail-username" :model-value="user.username" readonly class="bg-gray-50/70 font-mono text-sm" />
              </div>
              <div class="space-y-1.5">
                <Label for="detail-nickname" class="text-xs text-gray-700">{{ t("userPage.nickname") }}</Label>
                <Input id="detail-nickname" v-model="nickname" />
              </div>
              <div class="space-y-1.5">
                <Label for="detail-rpm" class="text-xs text-gray-700">{{ t("userPage.rpm") }}</Label>
                <Input id="detail-rpm" v-model="rpm" inputmode="numeric" class="font-mono text-sm" :placeholder="t('userPage.unlimited')" />
                <p class="text-[11px] text-gray-500">{{ t("userPage.blankUnlimited") }}</p>
              </div>
              <div class="space-y-1.5">
                <Label for="detail-concurrency" class="text-xs text-gray-700">{{ t("userPage.concurrency") }}</Label>
                <Input id="detail-concurrency" v-model="concurrency" inputmode="numeric" class="font-mono text-sm" :placeholder="t('userPage.unlimited')" />
                <p class="text-[11px] text-gray-500">{{ t("userPage.blankUnlimited") }}</p>
              </div>
            </div>
            <div class="flex flex-col gap-3 border-t border-gray-100 pt-3.5 sm:flex-row sm:items-center sm:justify-between">
              <div v-if="user.role !== 'admin'" class="flex items-center gap-2.5">
                <Switch id="detail-enabled" v-model="enabled" />
                <Label for="detail-enabled" class="cursor-pointer text-sm">{{ t("userPage.enabled") }}</Label>
                <HelpHint :label="$t('common.details')" :content="t('userPage.enabledHelp')" />
              </div>
              <span v-else />
              <Button size="sm" :disabled="busy || savedUserPending" @click="saveUser">{{ t("userPage.save") }}</Button>
            </div>
          </section>

          <section id="user-usage-summary" class="space-y-3.5 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
            <div class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
              <div>
                <h2 class="text-sm font-semibold text-gray-900">{{ t("userPage.usageSummary") }}</h2>
                <p class="text-xs text-gray-500">{{ t("userPage.lastThirtyDays") }}</p>
              </div>
              <Button
                variant="outline"
                size="sm"
                @click="router.push({ name: RouteName.UsageStatistics, query: { st_time:'PRESET',st_preset:'LAST_THIRTY_DAYS',st_user:String(user.id) } })"
              >
                {{ t("userPage.viewUsage") }}
              </Button>
            </div>
            <div v-if="usageLoading" class="grid gap-3 sm:grid-cols-3">
              <Skeleton v-for="i in 3" :key="i" class="h-14 w-full rounded-lg" />
            </div>
            <div v-else-if="usageError" class="flex items-center gap-2 text-xs text-gray-600">
              <span>{{ t("userPage.usageUnavailable") }}</span>
              <Button variant="outline" size="sm" @click="loadUsage(user.id)">{{ t("userPage.retry") }}</Button>
            </div>
            <div v-else-if="usage" class="grid gap-3 sm:grid-cols-3">
              <div class="rounded-lg border border-gray-100 bg-gray-50/50 px-3 py-2.5">
                <p class="text-[11px] text-gray-500">{{ t("usageStatistics.cards.requests") }}</p>
                <p class="mt-1 font-mono text-base font-semibold tabular-nums text-gray-900">
                  {{ formatRequestCount(usage.summary.requests.total, locale) }}
                </p>
              </div>
              <div class="rounded-lg border border-gray-100 bg-gray-50/50 px-3 py-2.5">
                <p class="text-[11px] text-gray-500">{{ t("userPage.knownTokens") }}</p>
                <p class="mt-1 font-mono text-base font-semibold tabular-nums text-gray-900">
                  <TokenAmount v-if="usageTokens?.value!=null" :value="usageTokens.value" />
                  <span v-else>{{ t('adminStatistics.unknown') }}</span>
                </p>
              </div>
              <div class="rounded-lg border border-gray-100 bg-gray-50/50 px-3 py-2.5">
                <p class="text-[11px] text-gray-500">{{ t("userPage.knownWalletDebit") }}</p>
                <p class="mt-1 font-mono text-base font-semibold tabular-nums text-gray-900">
                  {{ usageWalletDebit ?? t("homeStats.noValidData") }}
                </p>
              </div>
            </div>
          </section>

          <section class="space-y-3.5 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
            <div class="flex items-center justify-between gap-3">
              <div>
                <h2 class="text-sm font-semibold text-gray-900">{{ t("userPage.keys") }}</h2>
                <p class="text-xs text-gray-500">{{ t("userPage.keyCount", { count: keys.total }) }}</p>
              </div>
              <Button size="sm" :disabled="childSavedPending" @click="newKey">
                <Plus class="h-3.5 w-3.5" />{{ t("userPage.issueKey") }}
              </Button>
            </div>
            <div v-if="keys.total === 0" class="flex flex-col items-center justify-center rounded-lg border border-dashed border-gray-200 py-8 text-center text-xs text-gray-500">
              <KeyRound class="mb-2 h-6 w-6 stroke-1 text-gray-400" />
              <p>{{ t("userPage.noKeys") }}</p>
            </div>
            <div v-else class="divide-y divide-gray-100 rounded-lg border border-gray-100">
              <div
                v-for="key in keys.items"
                :key="key.id"
                class="flex flex-col gap-2.5 px-3.5 py-3 transition-colors hover:bg-gray-50/60 sm:flex-row sm:items-center sm:justify-between"
              >
                <div class="min-w-0 space-y-1">
                  <div class="flex flex-wrap items-center gap-2">
                    <p class="truncate text-sm font-medium text-gray-900">{{ key.name }}</p>
                    <Badge
                      :class="
                        key.is_enabled
                          ? 'border-emerald-200 bg-emerald-50 text-emerald-700'
                          : 'border-gray-200 bg-gray-100 text-gray-500'
                      "
                      class="gap-1 px-1.5 py-0 text-[11px] font-medium"
                    >
                      <span
                        class="h-1.5 w-1.5 shrink-0 rounded-full"
                        :class="key.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                      />
                      {{ t(key.is_enabled ? "userPage.enabled" : "userPage.disabled") }}
                    </Badge>
                  </div>
                  <p class="font-mono text-xs text-gray-500">
                    {{ key.key_mask }}<span v-if="key.expires_at" class="font-sans"> · {{ t("userPage.expiresAt") }} {{ new Date(key.expires_at).toLocaleString() }}</span>
                  </p>
                </div>
                <Button variant="outline" size="sm" class="shrink-0 self-start sm:self-auto" @click="openKey(key.id)">
                  {{ t("userPage.manageKey") }}
                </Button>
              </div>
            </div>
            <div v-if="keys.total > KEY_PAGE_SIZE" class="flex justify-end gap-2">
              <Button variant="outline" size="sm" :disabled="keyPage === 0" @click="keyPageChange(-1)">{{ t("userPage.previous") }}</Button>
              <Button variant="outline" size="sm" :disabled="(keyPage + 1) * KEY_PAGE_SIZE >= keys.total" @click="keyPageChange(1)">{{ t("userPage.next") }}</Button>
            </div>
          </section>
        </div>

        <div class="space-y-4 lg:col-span-5">
          <section class="space-y-4 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
            <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
              <div>
                <h2 class="text-sm font-semibold text-gray-900">{{ t("userPage.wallet") }}</h2>
                <p
                  class="mt-1 font-mono text-2xl font-semibold tabular-nums"
                  :class="isNegativePicoAmountString(user.wallet.available_amount_picos) ? 'text-red-600' : 'text-gray-900'"
                >
                  {{ formatAggregatePicoAmount(user.wallet.available_amount_picos, user.wallet.currency_code) }}
                </p>
                <p class="mt-0.5 text-xs text-gray-500">
                  {{ t("userPage.consumed") }}: <span class="font-mono tabular-nums">{{ formatAggregatePicoAmount(user.wallet.consumed_amount_picos, user.wallet.currency_code) }}</span>
                </p>
              </div>
              <Button variant="outline" size="sm" :disabled="childSavedPending" @click="openWallet">{{ t("userPage.adjustWallet") }}</Button>
            </div>
            <p v-if="isNegativePicoAmountString(user.wallet.available_amount_picos)" class="rounded-lg border border-red-200 bg-red-50 px-3 py-2 text-xs text-red-700">
              {{ t("userPage.negativeBalance") }}
            </p>
            <dl v-if="lastAdjustment" class="grid grid-cols-1 gap-2.5 rounded-lg border border-gray-100 bg-gray-50/60 p-3 text-xs sm:grid-cols-2" data-wallet-adjustment-receipt>
              <div>
                <dt class="text-[11px] text-gray-500">{{ t('userPage.adjustmentDelta') }}</dt>
                <dd class="mt-0.5 font-mono font-medium tabular-nums text-gray-900">{{ formatPicoAmountString(lastAdjustment.applied_delta_picos, user.wallet.currency_code) }}</dd>
              </div>
              <div>
                <dt class="text-[11px] text-gray-500">{{ t('userPage.adjustmentHistoricalResult') }}</dt>
                <dd class="mt-0.5 font-mono font-medium tabular-nums text-gray-900">{{ formatPicoAmountString(lastAdjustment.resulting_available_amount_picos, user.wallet.currency_code) }}</dd>
              </div>
            </dl>

            <div class="space-y-3 border-t border-gray-100 pt-4">
              <div class="flex flex-col gap-2.5 sm:flex-row sm:items-start sm:justify-between">
                <div>
                  <h3 class="text-sm font-semibold text-gray-900">{{ t("userPage.plan") }}</h3>
                  <p class="mt-0.5 text-xs text-gray-500">
                    {{ plan ? `${t(`creditAccount.plan.modes.${plan.mode}`)} · ${t(`creditAccount.plan.intervals.${plan.interval}`)} · ${t(plan.enabled ? 'userPage.enabled' : 'userPage.disabled')}` : t("userPage.noPlan") }}
                  </p>
                </div>
                <div class="flex flex-wrap gap-1.5">
                  <Button variant="outline" size="sm" :disabled="busy || childSavedPending" @click="openPlan">{{ t(plan ? 'userPage.editPlan' : 'userPage.createPlan') }}</Button>
                  <Button v-if="plan?.enabled" variant="outline" size="sm" :disabled="busy || childSavedPending" @click="disablePlan">{{ t("userPage.disablePlan") }}</Button>
                  <Button v-else-if="plan" variant="outline" size="sm" :disabled="busy || childSavedPending" @click="enablePlan">{{ t("userPage.enablePlan") }}</Button>
                </div>
              </div>
              <dl v-if="plan" class="grid grid-cols-1 gap-2.5 rounded-lg border border-gray-100 bg-gray-50/50 p-3 text-xs sm:grid-cols-2">
                <div>
                  <dt class="text-[11px] text-gray-500">{{ t(plan.mode === 'FIXED_GRANT' ? 'creditAccount.plan.grantAmount' : 'creditAccount.plan.targetAmount') }}</dt>
                  <dd class="mt-0.5 break-all font-mono font-medium tabular-nums text-gray-900">{{ formatPicoAmountString(plan.amount_picos, user.wallet.currency_code) }}</dd>
                </div>
                <div v-if="plan.mode === 'FIXED_GRANT'">
                  <dt class="text-[11px] text-gray-500">{{ t('creditAccount.plan.capAmount') }}</dt>
                  <dd class="mt-0.5 break-all font-mono font-medium tabular-nums text-gray-900">{{ plan.cap_amount_picos === null ? t('creditAccount.plan.noCap') : formatPicoAmountString(plan.cap_amount_picos, user.wallet.currency_code) }}</dd>
                </div>
                <div>
                  <dt class="text-[11px] text-gray-500">{{ t('selfCredit.timezone') }}</dt>
                  <dd class="mt-0.5 text-gray-800">{{ plan.timezone }}</dd>
                </div>
                <div v-if="plan.next_scheduled_at !== null">
                  <dt class="text-[11px] text-gray-500">{{ t('userPage.nextGrant') }}</dt>
                  <dd class="mt-0.5 font-mono text-gray-800">{{ new Date(plan.next_scheduled_at).toLocaleString() }}</dd>
                </div>
              </dl>
              <p v-if="plan && !user.is_enabled" class="text-xs text-gray-600">{{ t('userPage.planUserDisabled') }}</p>
              <HelpHint v-else-if="plan && !plan.enabled" :label="$t('common.details')" :content="t('userPage.planEnableHelp')" />
            </div>
          </section>

          <UserGroupMembershipSection :user-id="user.id" />

          <UserSecuritySection :key="user.id" :user="user" :refresh="reloadUser" />

          <section class="space-y-3 rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
            <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
              <div>
                <h2 class="text-sm font-semibold text-gray-900">{{ t("userPage.loginCredential") }}</h2>
                <p class="mt-0.5 font-mono text-xs text-gray-500">{{ t("userPage.credentialRevision", { revision: user.credential_revision }) }}</p>
              </div>
              <Button v-if="user.role !== 'admin'" variant="outline" size="sm" :disabled="busy || resetError" @click="resetPassword">{{ t('userPage.resetPassword') }}</Button>
            </div>
            <div v-if="resetOutcomeUnknown" role="alert" class="space-y-2 rounded-lg border border-amber-200 bg-amber-50 p-3 text-xs text-amber-900">
              <p>{{ t(resetError ? 'userPage.resetStatusUnavailable' : 'userPage.resetUnknown') }}</p>
              <Button variant="outline" size="sm" :disabled="busy" @click="refreshPasswordStatus">{{ t("userPage.checkAgain") }}</Button>
            </div>
          </section>
        </div>
      </div>
    </div>

    <template #modals>
      <Dialog :open="walletOpen" @update:open="walletOpen = $event">
        <DialogContent class="sm:max-w-lg">
          <DialogHeader><DialogTitle>{{ t("userPage.adjustWallet") }}</DialogTitle></DialogHeader>
          <form id="wallet-adjust-form" class="space-y-4" @submit.prevent="adjustWallet">
            <div class="space-y-1.5">
              <Label for="wallet-operation">{{ t("userPage.operation") }}</Label>
              <Select v-model="adjustmentOperation" :disabled="busy">
                <SelectTrigger id="wallet-operation" class="w-full"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="ADD">{{ t("userPage.add") }}</SelectItem>
                  <SelectItem value="DEDUCT">{{ t("userPage.deduct") }}</SelectItem>
                  <SelectItem value="SET_TO">{{ t("userPage.setTo") }}</SelectItem>
                </SelectContent>
              </Select>
            </div>
            <CreditMoneyInput id="wallet-amount" v-model="adjustmentAmount" :disabled="busy" :label="t('userPage.amount')" :currency="user?.wallet.currency_code ?? 'CNY'" required />
            <div class="space-y-1.5">
              <Label for="wallet-reason">{{ t("userPage.reason") }}</Label>
              <Textarea id="wallet-reason" v-model="adjustmentReason" :disabled="busy" maxlength="500" required />
            </div>
          </form>
          <DialogFooter>
            <Button variant="outline" @click="walletOpen = false">{{ t("common.cancel") }}</Button>
            <Button type="submit" form="wallet-adjust-form" :disabled="busy">{{ t("userPage.save") }}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog :open="planOpen" @update:open="planOpen = $event">
        <DialogContent class="sm:max-w-lg">
          <DialogHeader>
            <div class="flex items-center gap-1.5">
              <DialogTitle>{{ t(plan ? 'userPage.editPlan' : 'userPage.createPlan') }}</DialogTitle>
              <HelpHint :label="$t('common.details')" :content="t('userPage.planSaveHelp')" />
            </div>
          </DialogHeader>
          <form id="user-plan-form" class="flex flex-col gap-4" @submit.prevent="savePlan">
            <CreditPlanFields id-prefix="user-plan" v-model="planDraft" :currency="user?.wallet.currency_code ?? 'CNY'" :disabled="busy" />
          </form>
          <DialogFooter>
            <Button variant="outline" @click="planOpen = false">{{ t("common.cancel") }}</Button>
            <Button type="submit" form="user-plan-form" :disabled="busy">{{ t("userPage.save") }}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <UserKeyDialog v-if="user" :key="user.id" v-model:open="keyEditorOpen" :user-id="user.id" :detail="keyEditorDetail" @saved="keySaved" @committed="childCommitted" />

      <Drawer
        :open="keyDrawerOpen"
        :direction="isDesktop ? 'right' : 'bottom'"
        :handle-only="true"
        @update:open="closeKey"
      >
        <DrawerContent
          data-vaul-no-drag
          class="flex max-h-[90dvh] select-text! flex-col p-0 md:max-h-dvh md:max-w-md"
        >
          <DrawerHeader class="flex shrink-0 flex-row items-center justify-between border-b border-gray-200 px-4 py-4 text-left sm:px-6">
            <DrawerTitle>{{ keyDetail?.key.name ?? t('userPage.keys') }}</DrawerTitle>
            <Button
              type="button"
              variant="ghost"
              size="icon-sm"
              class="h-8 w-8 text-gray-400 hover:text-gray-700"
              :aria-label="t('common.close')"
              @click="closeKey(false)"
            >
              <X class="h-4 w-4" />
            </Button>
          </DrawerHeader>
          <div v-if="keyDetail" class="min-h-0 flex-1 space-y-4 overflow-y-auto px-4 py-5 text-sm sm:px-6">
            <div class="flex flex-wrap items-center gap-2">
              <Badge
                :class="
                  keyDetail.key.is_enabled
                    ? 'border-emerald-200 bg-emerald-50 text-emerald-700'
                    : 'border-gray-200 bg-gray-100 text-gray-500'
                "
                class="gap-1.5 font-medium"
              >
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full"
                  :class="keyDetail.key.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                />
                {{ t(keyDetail.key.is_enabled ? "userPage.enabled" : "userPage.disabled") }}
              </Badge>
              <span class="rounded-md bg-gray-100 px-2 py-0.5 font-mono text-xs text-gray-700">
                {{ keyDetail.key.key_mask }}
              </span>
            </div>
            <p v-if="keyDetail.key.description" class="text-sm text-gray-600">{{ keyDetail.key.description }}</p>
            <p v-if="keyDetail.key.expires_at" class="text-xs text-gray-500">
              {{ t("userPage.expiresAt") }}: <span class="font-mono text-gray-700">{{ new Date(keyDetail.key.expires_at).toLocaleString() }}</span>
            </p>
            <div class="flex flex-wrap gap-2 border-t border-gray-100 pt-4">
              <Button variant="outline" size="sm" @click="editKey">{{ t("userPage.editKey") }}</Button>
              <Button v-if="keyDetail.key.can_reveal" variant="outline" size="sm" :disabled="busy" @click="keyAction('reveal')">{{ t("userPage.reveal") }}</Button>
              <Button variant="outline" size="sm" :disabled="busy" @click="keyAction('rotate')">{{ t("userPage.rotate") }}</Button>
              <Button variant="outline" size="sm" @click="newSecret = ''; setSecretOpen = true">{{ t("userPage.setSecret") }}</Button>
              <Button variant="destructive" size="sm" :disabled="busy" @click="keyAction('revoke')">{{ t("userPage.revoke") }}</Button>
            </div>
          </div>
        </DrawerContent>
      </Drawer>

      <Dialog :open="issued !== null" @update:open="() => undefined">
        <DialogContent layer="nested" :show-close-button="false" @escape-key-down.prevent @pointer-down-outside.prevent @interact-outside.prevent>
          <DialogHeader><DialogTitle>{{ t("userPage.secretTitle") }}</DialogTitle></DialogHeader>
          <p class="text-sm text-gray-500">{{ t(issued?.key.can_reveal ? 'userPage.secretRecoverable' : 'userPage.secretOneTime') }}</p>
          <Textarea v-if="issued" :model-value="issued.api_key" readonly class="font-mono" />
          <DialogFooter>
            <Button variant="outline" @click="copySecret">{{ t("userPage.copy") }}</Button>
            <Button @click="issued = null">{{ t("userPage.secretAcknowledge") }}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog :open="setSecretOpen" @update:open="setSecretOpen = $event">
        <DialogContent layer="nested">
          <DialogHeader><DialogTitle>{{ t("userPage.setSecret") }}</DialogTitle></DialogHeader>
          <form id="set-user-key-secret-form" class="space-y-1.5" @submit.prevent="saveSecret">
            <Label for="new-user-key-secret">{{ t("userPage.newSecret") }}</Label>
            <Input id="new-user-key-secret" v-model="newSecret" autocomplete="off" spellcheck="false" required class="font-mono" />
          </form>
          <DialogFooter>
            <Button variant="outline" @click="setSecretOpen = false">{{ t("common.cancel") }}</Button>
            <Button type="submit" form="set-user-key-secret-form" :disabled="busy || !newSecret">{{ t("userPage.save") }}</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <OneTimeUserPasswordDialog :username="user?.username ?? ''" :password="issuedPassword" @close="closeIssuedPassword" />
    </template>
  </CrudPageLayout>
</template>
