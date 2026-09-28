<script setup lang="ts">
import { onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useRoute, useRouter } from "vue-router";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import CreditMoneyInput from "@/pages/api-key/components/CreditMoneyInput.vue";
import { formatCreditAmount, parseCreditMoneyInput } from "@/pages/api-key/composables/creditAccountState";
import { createUser, getUserKeyOwner, listUsers } from "@/services/users";
import type { AccountCurrency } from "@/services/types/creditAccounts";
import type { User, UserPage } from "@/services/types/users";
import { isManagerReauthCancelled } from "@/services/managerReauth";
import { toastController } from "@/services/uiFeedback";
import { normalizeError } from "@/utils/error";
import { USER_PAGE_SIZE, USERNAME_PATTERN, userSearchParams } from "./userState";

const { t } = useI18n();
const route = useRoute();
const router = useRouter();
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
const currency = ref<AccountCurrency>("CNY");
const openingBalance = ref("0");

async function load() {
  loading.value = true;
  error.value = null;
  try {
    data.value = await listUsers(userSearchParams(searchMode.value, appliedTerm.value, page.value));
  } catch (cause) {
    error.value = normalizeError(cause, t("common.unknownError")).message;
  } finally {
    loading.value = false;
  }
}
function applySearch() { page.value = 0; appliedTerm.value = searchTerm.value; void load(); }
function changePage(delta: number) { page.value += delta; void load(); }
function resetCreate() {
  username.value = ""; nickname.value = ""; currency.value = "CNY"; openingBalance.value = "0";
  createOpen.value = true;
}
async function submitCreate() {
  if (!USERNAME_PATTERN.test(username.value)) { toastController.error(t("userPage.invalidUsername")); return; }
  if (!nickname.value.trim()) { toastController.error(t("userPage.invalidNickname")); return; }
  let amount: number;
  try { amount = parseCreditMoneyInput(openingBalance.value, { allowZero: true }); }
  catch { toastController.error(t("userPage.invalidAmount")); return; }
  saving.value = true;
  try {
    const user = await createUser({ username: username.value, nickname: nickname.value, currency_code: currency.value, opening_balance_micros: amount });
    createOpen.value = false;
    toastController.success(t("userPage.created"));
    await router.push({ name: "UserDetail", params: { id: user.id } });
  } catch (cause) {
    if (!isManagerReauthCancelled(cause)) toastController.error(normalizeError(cause, t("common.unknownError")).message);
  } finally { saving.value = false; }
}
function openUser(user: User) { void router.push({ name: "UserDetail", params: { id: user.id } }); }
onMounted(async () => {
  const linked = typeof route.query.api_key_id === "string" && /^[1-9]\d*$/.test(route.query.api_key_id)
    ? Number(route.query.api_key_id) : null;
  if (linked && Number.isSafeInteger(linked)) {
    try {
      const ownerId = await getUserKeyOwner(linked);
      await router.replace({ name: "UserDetail", params: { id: ownerId }, query: { key_id: String(linked) } });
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
      <form class="mb-4 flex flex-col gap-2 sm:flex-row sm:items-end" @submit.prevent="applySearch">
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
        <div class="min-w-0"><div class="truncate font-medium text-gray-900">{{ user.nickname }}</div><div class="truncate text-xs text-gray-500">{{ user.username }}</div></div>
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
          <div><Label for="new-currency">{{ t("userPage.currency") }}</Label><Select v-model="currency"><SelectTrigger id="new-currency" class="mt-1 w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="CNY">CNY</SelectItem><SelectItem value="USD">USD</SelectItem></SelectContent></Select></div>
          <CreditMoneyInput id="new-balance" v-model="openingBalance" :label="t('userPage.openingBalance')" :currency="currency" required />
        </form>
        <DialogFooter><Button variant="outline" :disabled="saving" @click="createOpen = false">{{ t("common.cancel") }}</Button><Button type="submit" form="create-user-form" :disabled="saving">{{ t("userPage.create") }}</Button></DialogFooter>
      </DialogContent></Dialog>
    </template>
  </CrudPageLayout>
</template>
