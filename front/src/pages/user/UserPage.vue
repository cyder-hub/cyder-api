<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { onMounted, onUnmounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import CreditMoneyInput from "@/components/credit/CreditMoneyInput.vue";
import { formatCreditAmount, parseCreditMoneyInput } from "@/composables/creditAccountState";
import { createUser, getUserDefaults, getUserKeyOwner, listUsers } from "@/services/users";
import type { AccountCurrency } from "@/services/types/creditAccounts";
import type { User, UserPage } from "@/services/types/users";
import { isManagerReauthCancelled } from "@/services/managerReauth";
import { toastController } from "@/services/uiFeedback";
import { normalizeError } from "@/utils/error";
import { useAuthStore } from "@/store/authStore";
import { USER_PAGE_SIZE, USERNAME_PATTERN, committedUserReceipt, exactUsernameMatch, userSearchParams, validatedDefaultCurrency } from "./userState";
import { currentAccountGeneration, onAccountScopeChange } from "@/services/accountScope";
import OneTimeUserPasswordDialog from "./OneTimeUserPasswordDialog.vue";
import UserManagementTabs from "./UserManagementTabs.vue";

const { t } = useI18n();
const route = useRoute();
const router = useRouter();
const authStore = useAuthStore();
const generation = currentAccountGeneration();
let disposed = false;
const isCurrent = () => !disposed && generation === currentAccountGeneration();
const removeScopeListener = onAccountScopeChange(() => {
  createOpen.value = false; issuedPassword.value = null; issuedUsername.value = ""; issuedUserId.value = null;
  data.value = { items: [], total: 0 }; recoveredUser.value = null; currency.value = null;
  username.value = ""; nickname.value = ""; createUncertain.value = false;
});
onUnmounted(() => { disposed = true; removeScopeListener(); });
const page = ref(0);
const data = ref<UserPage>({ items: [], total: 0 });
const loading = ref(true);
const error = ref<string | null>(null);
const searchMode = ref<"name" | "prefix" | "last4">("name");
const searchTerm = ref("");
const appliedTerm = ref("");
const createOpen = ref(false);
const saving = ref(false);
const username = ref("");
const nickname = ref("");
const currency = ref<AccountCurrency | null>(null);
const currencyLoading = ref(false);
const currencyError = ref(false);
const createUncertain = ref(false);
const recoveredUser = ref<User | null>(null);
const checkingOutcome = ref(false);
const issuedPassword = ref<string | null>(null);
const issuedUsername = ref("");
const issuedUserId = ref<number | null>(null);
const openingBalance = ref("0");

async function load() {
  loading.value = true;
  error.value = null;
  try {
    const result = await listUsers(userSearchParams(searchMode.value, appliedTerm.value, page.value));
    if (isCurrent()) data.value = result;
  } catch (cause) {
    if (isCurrent()) error.value = normalizeError(cause, t("common.unknownError")).message;
  } finally {
    loading.value = false;
  }
}
function applySearch() { page.value = 0; appliedTerm.value = searchTerm.value; void load(); }
function changePage(delta: number) { page.value += delta; void load(); }
async function loadDefaultCurrency() {
  currencyLoading.value = true;
  currencyError.value = false;
  try { const result = validatedDefaultCurrency((await getUserDefaults()).default_currency); if (isCurrent()) currency.value = result; }
  catch { currency.value = null; currencyError.value = true; }
  finally { currencyLoading.value = false; }
}
function resetCreate() {
  username.value = ""; nickname.value = ""; currency.value = null; openingBalance.value = "0";
  createUncertain.value = false; recoveredUser.value = null;
  createOpen.value = true;
  void loadDefaultCurrency();
}
async function checkCreateOutcome() {
  checkingOutcome.value = true;
  try {
    recoveredUser.value = null;
    for (let offset = 0; ; offset += USER_PAGE_SIZE) {
      const page = await listUsers({ name: username.value, limit: USER_PAGE_SIZE, offset });
      if (!isCurrent()) return;
      recoveredUser.value = exactUsernameMatch(page.items, username.value);
      if (recoveredUser.value || offset + page.items.length >= page.total || page.items.length === 0) break;
    }
  } catch { recoveredUser.value = null; }
  finally { checkingOutcome.value = false; }
}
function closeIssuedPassword() {
  const id = issuedUserId.value;
  issuedPassword.value = null; issuedUsername.value = ""; issuedUserId.value = null;
  if (id) void router.push({ name: RouteName.UserDetail, params: { id } });
}
async function submitCreate() {
  if (!currency.value || createUncertain.value) return;
  if (!USERNAME_PATTERN.test(username.value)) { toastController.error(t("userPage.invalidUsername")); return; }
  if (!nickname.value.trim()) { toastController.error(t("userPage.invalidNickname")); return; }
  let amount: number;
  try { amount = parseCreditMoneyInput(openingBalance.value, { allowZero: true }); }
  catch { toastController.error(t("userPage.invalidAmount")); return; }
  saving.value = true;
  try {
    const result = await createUser({ username: username.value, nickname: nickname.value, currency_code: currency.value, opening_balance_micros: amount });
    if (!isCurrent()) return;
    createOpen.value = false;
    issuedUsername.value = result.user.username;
    issuedUserId.value = result.user.id;
    issuedPassword.value = result.password;
  } catch (cause) {
    if (!isCurrent()) return;
    const saved = committedUserReceipt(cause);
    if (saved) {
      createOpen.value = false;
      issuedPassword.value = null;
      await router.push({ name: RouteName.UserDetail, params: { id: saved.id }, query: { saved: "1", created: "1" } });
    } else if (!isManagerReauthCancelled(cause)) {
      createUncertain.value = true;
      await checkCreateOutcome();
    }
  } finally { saving.value = false; }
}
function openUser(user: User) { void router.push({ name: RouteName.UserDetail, params: { id: user.id } }); }
watch(() => authStore.subject?.user_id, () => { issuedPassword.value = null; issuedUsername.value = ""; issuedUserId.value = null; });
onBeforeRouteLeave(() => { issuedPassword.value = null; issuedUsername.value = ""; issuedUserId.value = null; });
onMounted(async () => {
  const linked = typeof route.query.api_key_id === "string" && /^[1-9]\d*$/.test(route.query.api_key_id)
    ? Number(route.query.api_key_id) : null;
  if (linked && Number.isSafeInteger(linked)) {
    try {
      const ownerId = await getUserKeyOwner(linked);
      await router.replace({ name: RouteName.UserDetail, params: { id: ownerId }, query: { key_id: String(linked) } });
      return;
    } catch { toastController.warn(t("userPage.legacyLinkMissing")); }
  }
  await load();
});
</script>

<template>
  <CrudPageLayout :title="t('userPage.title')" :loading="loading" :error="error" :empty="data.total === 0">
    <template #actions><Button @click="resetCreate">{{ t("userPage.create") }}</Button></template>
    <template #navigation>
      <UserManagementTabs model-value="users" />
      <form class="mt-4 flex flex-col gap-2 sm:flex-row sm:items-end" @submit.prevent="applySearch">
        <div class="w-full sm:w-48"><Label for="user-search-mode">{{ t("userPage.searchBy") }}</Label>
          <Select v-model="searchMode"><SelectTrigger id="user-search-mode" class="mt-1 w-full"><SelectValue /></SelectTrigger><SelectContent>
            <SelectItem value="name">{{ t("userPage.searchName") }}</SelectItem>
            <SelectItem value="prefix">{{ t("userPage.searchPrefix") }}</SelectItem>
            <SelectItem value="last4">{{ t("userPage.searchLast4") }}</SelectItem>
          </SelectContent></Select>
        </div>
        <div class="flex-1"><Label for="user-search">{{ t("userPage.searchTerm") }}</Label><Input id="user-search" v-model="searchTerm" class="mt-1" /></div>
        <Button type="submit" variant="outline">{{ t("userPage.search") }}</Button>
      </form>
    </template>
    <template #error="{ error: message }"><div role="alert" class="space-y-3 rounded-lg border p-5 text-sm text-red-700">{{ message }}<Button variant="outline" @click="load">{{ t("userPage.retry") }}</Button></div></template>
    <template #empty><p class="rounded-lg border border-gray-200 p-8 text-center text-sm text-gray-500">{{ t("userPage.empty") }}</p></template>
    <div class="space-y-3">
      <div class="hidden grid-cols-[minmax(0,1.4fr)_8rem_11rem_8rem] gap-4 border-b border-gray-200 px-3 pb-2 text-xs font-medium text-gray-500 sm:grid">
        <span>{{ t("userPage.user") }}</span><span>{{ t("userPage.status") }}</span><span>{{ t("userPage.balance") }}</span><span></span>
      </div>
      <div v-for="user in data.items" :key="user.id" class="grid gap-3 rounded-lg border border-gray-200 p-3 sm:grid-cols-[minmax(0,1.4fr)_8rem_11rem_8rem] sm:items-center sm:gap-4">
        <div class="min-w-0"><div class="truncate font-medium text-gray-900">{{ user.nickname }}</div><div class="truncate text-xs text-gray-500">{{ user.username }} · {{ t(`account.${user.role}Role`) }}</div></div>
        <div class="text-sm" :class="user.is_enabled ? 'text-gray-700' : 'text-gray-400'">{{ t(user.is_enabled ? "userPage.enabled" : "userPage.disabled") }}</div>
        <div class="text-sm tabular-nums text-gray-700">{{ formatCreditAmount(user.wallet.available_amount_micros, user.wallet.currency_code, user.wallet.available_sub_micro_nonzero) }}</div>
        <Button variant="outline" size="sm" @click="openUser(user)">{{ t("userPage.open") }}</Button>
      </div>
      <div class="flex items-center justify-between gap-3 text-sm text-gray-500"><span>{{ t("userPage.pageCount", { from: page * USER_PAGE_SIZE + 1, to: Math.min((page + 1) * USER_PAGE_SIZE, data.total), total: data.total }) }}</span>
        <div class="flex gap-2"><Button variant="outline" size="sm" :disabled="page === 0" @click="changePage(-1)">{{ t("userPage.previous") }}</Button><Button variant="outline" size="sm" :disabled="(page + 1) * USER_PAGE_SIZE >= data.total" @click="changePage(1)">{{ t("userPage.next") }}</Button></div>
      </div>
    </div>
    <template #modals>
      <Dialog :open="createOpen" @update:open="createOpen = $event"><DialogContent><DialogHeader><DialogTitle>{{ t("userPage.create") }}</DialogTitle></DialogHeader>
        <form id="create-user-form" class="space-y-4" @submit.prevent="submitCreate">
          <div><Label for="new-username">{{ t("userPage.username") }}</Label><Input id="new-username" v-model="username" required maxlength="64" autocomplete="off" autocapitalize="off" spellcheck="false" pattern="[a-z0-9_-]{1,64}" class="mt-1" /><p class="mt-1 text-xs text-gray-500">{{ t("userPage.usernameHelp") }}</p></div>
          <div><Label for="new-nickname">{{ t("userPage.nickname") }}</Label><Input id="new-nickname" v-model="nickname" required class="mt-1" /></div>
          <div><Label for="new-currency">{{ t("userPage.currency") }}</Label><Select v-if="currency" v-model="currency"><SelectTrigger id="new-currency" class="mt-1 w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="CNY">CNY</SelectItem><SelectItem value="USD">USD</SelectItem></SelectContent></Select><p v-else class="mt-1 text-sm text-gray-600">{{ t(currencyLoading ? 'common.loading' : 'userPage.defaultCurrencyUnavailable') }}</p><Button v-if="currencyError" type="button" variant="outline" size="sm" class="mt-2" @click="loadDefaultCurrency">{{ t("userPage.retry") }}</Button></div>
          <CreditMoneyInput v-if="currency" id="new-balance" v-model="openingBalance" :label="t('userPage.openingBalance')" :currency="currency" required />
          <div v-if="createUncertain" role="alert" class="space-y-2 rounded-lg border border-amber-200 bg-amber-50 p-3 text-sm text-amber-900"><p>{{ t(recoveredUser ? 'userPage.createFound' : 'userPage.createUnknown') }}</p><div class="flex flex-wrap gap-2"><Button type="button" variant="outline" size="sm" :disabled="checkingOutcome" @click="checkCreateOutcome">{{ t("userPage.checkAgain") }}</Button><Button v-if="recoveredUser" type="button" size="sm" @click="openUser(recoveredUser)">{{ t("userPage.openForReset") }}</Button></div></div>
        </form>
        <DialogFooter><Button variant="outline" :disabled="saving" @click="createOpen = false">{{ t("common.cancel") }}</Button><Button type="submit" form="create-user-form" :disabled="saving || !currency || createUncertain">{{ t("userPage.create") }}</Button></DialogFooter>
      </DialogContent></Dialog>
      <OneTimeUserPasswordDialog :username="issuedUsername" :password="issuedPassword" @close="closeIssuedPassword" />
    </template>
  </CrudPageLayout>
</template>
