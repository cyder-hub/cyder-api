<script setup lang="ts">
import HelpHint from "@/components/HelpHint.vue";
import { formatAggregatePicoAmount, isNegativePicoAmountString } from "@/utils/exactAmounts";
import { RouteName } from "@/router/route-names";
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { onBeforeRouteLeave, useRoute, useRouter } from "vue-router";
import { Plus, Search, UsersRound, X } from "lucide-vue-next";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import CreditMoneyInput from "@/components/credit/CreditMoneyInput.vue";
import { parseCreditMoneyInput } from "@/composables/creditAccountState";
import { createUser, getUserDefaults, listUsers } from "@/services/users";
import type { AccountCurrency } from "@/services/types/creditAccounts";
import type { User, UserPage } from "@/services/types/users";
import { isManagerReauthCancelled } from "@/services/managerReauth";
import { toastController } from "@/services/uiFeedback";
import { normalizeError } from "@/utils/error";
import { useAuthStore } from "@/store/authStore";
import { mayPerformUserOperation } from "@/router/management-permissions";
import { USER_PAGE_SIZE, USERNAME_PATTERN, committedUserReceipt, exactUsernameMatch, userSearchParams, validatedDefaultCurrency } from "./userState";
import { currentAccountGeneration, onAccountScopeChange } from "@/services/accountScope";
import OneTimeUserPasswordDialog from "./OneTimeUserPasswordDialog.vue";
import UserManagementTabs, { type UserManagementView } from "./UserManagementTabs.vue";
import UserGroupPage from "@/pages/user-group/UserGroupPage.vue";

const { t } = useI18n();
const route = useRoute();
const router = useRouter();
const authStore = useAuthStore();
const generation = currentAccountGeneration();
let disposed = false;
const isCurrent = () => !disposed && generation === currentAccountGeneration();
const canManageUsers = computed(() => mayPerformUserOperation(authStore.subject, "USER_MANAGEMENT"));
const activeTab = computed<UserManagementView>(() =>
  !canManageUsers.value || route.query.tab === "groups" ? "groups" : "users",
);
const groupPageRef = ref<InstanceType<typeof UserGroupPage> | null>(null);

const removeScopeListener = onAccountScopeChange(() => {
  createOpen.value = false; issuedPassword.value = null; issuedUsername.value = ""; issuedUserId.value = null;
  data.value = { items: [], total: 0 }; hasLoadedUsers.value = false; recoveredUser.value = null; currency.value = null;
  username.value = ""; nickname.value = ""; createUncertain.value = false;
});
onUnmounted(() => { disposed = true; removeScopeListener(); });

const page = ref(0);
const data = ref<UserPage>({ items: [], total: 0 });
const loading = ref(false);
const hasLoadedUsers = ref(false);
const error = ref<string | null>(null);
const searchMode = ref<"name" | "mask">("name");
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

const isInitialUsersLoading = computed(() => activeTab.value === "users" && loading.value && !hasLoadedUsers.value);

function setActiveTab(next: UserManagementView) {
  if (next === "users" && !canManageUsers.value) return;
  const query = { ...route.query };
  if (next === "groups") query.tab = "groups";
  else delete query.tab;
  void router.replace({ name: RouteName.User, query });
}

function roleBadgeClass(role: User["role"]): string {
  if (role === "admin") return "border-gray-900/15 bg-gray-900 text-white";
  if (role === "manager") return "border-gray-300 bg-gray-100 text-gray-800";
  return "border-gray-200/80 bg-gray-50/80 text-gray-600";
}

async function load() {
  if (!canManageUsers.value) return;
  loading.value = true;
  error.value = null;
  try {
    const result = await listUsers(userSearchParams(searchMode.value, appliedTerm.value, page.value));
    if (isCurrent()) {
      data.value = result;
      hasLoadedUsers.value = true;
    }
  } catch (cause) {
    if (isCurrent()) error.value = normalizeError(cause, t("common.unknownError")).message;
  } finally {
    loading.value = false;
  }
}
function applySearch() { page.value = 0; appliedTerm.value = searchTerm.value; void load(); }
function clearSearch() { searchTerm.value = ""; if (appliedTerm.value) { appliedTerm.value = ""; page.value = 0; void load(); } }
function changePage(delta: number) { page.value += delta; void load(); }
async function loadDefaultCurrency() {
  if (!canManageUsers.value) return;
  currencyLoading.value = true;
  currencyError.value = false;
  try { const result = validatedDefaultCurrency((await getUserDefaults()).default_currency); if (isCurrent()) currency.value = result; }
  catch { currency.value = null; currencyError.value = true; }
  finally { currencyLoading.value = false; }
}
function resetCreate() {
  if (!canManageUsers.value) return;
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

watch([activeTab, canManageUsers], ([tab, allowed]) => {
  if (tab === "users" && allowed && !hasLoadedUsers.value && !loading.value) {
    void load();
  }
});
watch(() => authStore.subject?.user_id, () => { issuedPassword.value = null; issuedUsername.value = ""; issuedUserId.value = null; });
onBeforeRouteLeave(() => { issuedPassword.value = null; issuedUsername.value = ""; issuedUserId.value = null; });
onMounted(() => {
  if (canManageUsers.value && activeTab.value === "users") {
    void load();
  }
});
</script>

<template>
  <CrudPageLayout
    :title="canManageUsers ? t('userPage.title') : t('userGroups.title')"
    :loading="isInitialUsersLoading"
    :error="activeTab === 'users' ? error : null"
    :empty="activeTab === 'users' && !isInitialUsersLoading && !loading && !error && data.total === 0"
    state-mode="inline"
    :page-class="activeTab === 'users' ? 'app-page--fill' : ''"
    :shell-class="activeTab === 'users' ? 'app-page-shell--fill' : ''"
    :content-class="activeTab === 'users' ? 'app-section--fill' : ''"
  >
    <template #navigation>
      <UserManagementTabs
        :model-value="activeTab"
        :can-manage-users="canManageUsers"
        @update:model-value="setActiveTab"
      >
        <template #actions>
          <Button
            v-if="activeTab === 'users' && canManageUsers"
            class="w-full sm:w-auto"
            @click="resetCreate"
          >
            <Plus class="h-4 w-4" />{{ t("userPage.create") }}
          </Button>
          <Button
            v-else
            class="w-full sm:w-auto"
            @click="groupPageRef?.create()"
          >
            <Plus class="h-4 w-4" />{{ t("userGroups.create") }}
          </Button>
        </template>
      </UserManagementTabs>
    </template>

    <template #loading>
      <div class="overflow-hidden rounded-xl border border-gray-200/80 bg-white">
        <div class="grid grid-cols-4 gap-4 border-b border-gray-200/80 bg-gray-50/80 px-4 py-3">
          <Skeleton class="h-3.5 w-24" />
          <Skeleton class="h-3.5 w-16" />
          <Skeleton class="h-3.5 w-20" />
          <Skeleton class="ml-auto h-3.5 w-14" />
        </div>
        <div class="divide-y divide-gray-100">
          <div v-for="i in 6" :key="i" class="grid grid-cols-4 items-center gap-4 px-4 py-3.5">
            <div class="space-y-1.5">
              <Skeleton class="h-4 w-32" />
              <Skeleton class="h-3 w-24" />
            </div>
            <Skeleton class="h-5 w-20 rounded-full" />
            <Skeleton class="h-4 w-24" />
            <Skeleton class="ml-auto h-7 w-16" />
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

    <template #empty>
      <div class="flex flex-col items-center justify-center rounded-xl border border-dashed border-gray-200 bg-white py-20 text-center">
        <UsersRound class="mx-auto h-10 w-10 stroke-1 text-gray-400" />
        <p class="mt-3 text-sm font-medium text-gray-600">{{ t("userPage.empty") }}</p>
      </div>
    </template>

    <template v-if="activeTab === 'users' && canManageUsers">
      <section class="rounded-xl border border-gray-200/80 bg-white p-3">
        <form
          class="grid grid-cols-1 gap-2.5 sm:grid-cols-[14.5rem_minmax(0,1fr)_auto] sm:items-end"
          @submit.prevent="applySearch"
        >
          <div>
            <Label for="user-search-mode" class="mb-1 block text-xs font-medium text-gray-500">
              {{ t("userPage.searchBy") }}
            </Label>
            <Select v-model="searchMode">
              <SelectTrigger id="user-search-mode" class="h-9 w-full bg-gray-50/50 text-sm">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="name">{{ t("userPage.searchName") }}</SelectItem>
                <SelectItem value="mask">{{ t("userPage.searchMask") }}</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div>
            <Label for="user-search" class="mb-1 block text-xs font-medium text-gray-500">
              {{ t("userPage.searchTerm") }}
            </Label>
            <div class="relative">
              <Search class="pointer-events-none absolute left-3 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-gray-400" />
              <Input
                id="user-search"
                v-model="searchTerm"
                class="h-9 bg-gray-50/50 pl-8.5 pr-8 text-sm focus-visible:bg-white"
              />
              <Button
                v-if="searchTerm"
                type="button"
                variant="ghost"
                size="icon-sm"
                class="absolute top-1/2 right-1 h-7 w-7 min-h-0 -translate-y-1/2 text-gray-400 hover:text-gray-700 sm:h-7 sm:w-7"
                :aria-label="t('common.clear')"
                @click="clearSearch"
              >
                <X class="h-3.5 w-3.5" />
              </Button>
            </div>
          </div>
          <Button type="submit" variant="outline" size="sm" class="h-9 px-3.5 text-xs">
            {{ t("userPage.search") }}
          </Button>
        </form>
      </section>

      <template v-if="!isInitialUsersLoading && !error && data.total > 0">
        <div
          class="grid grid-cols-1 gap-3 md:hidden"
          :class="{ 'opacity-60 transition-opacity': loading }"
        >
          <article
            v-for="user in data.items"
            :key="user.id"
            class="rounded-xl border border-gray-200/80 bg-white p-4"
          >
            <div class="flex items-start justify-between gap-3">
              <div class="min-w-0">
                <Button
                  variant="link"
                  class="h-auto max-w-full truncate p-0 text-left font-semibold text-gray-900 sm:h-auto"
                  @click="openUser(user)"
                >
                  {{ user.nickname }}
                </Button>
                <div class="mt-1 flex flex-wrap items-center gap-1.5">
                  <span class="font-mono text-xs text-gray-500">{{ user.username }}</span>
                  <Badge variant="outline" class="px-1.5 py-0 text-[11px] font-medium" :class="roleBadgeClass(user.role)">
                    {{ t(`account.${user.role}Role`) }}
                  </Badge>
                </div>
              </div>
              <Badge
                :class="
                  user.is_enabled
                    ? 'border-emerald-200 bg-emerald-50 text-emerald-700'
                    : 'border-gray-200 bg-gray-100 text-gray-500'
                "
                class="shrink-0 gap-1.5 font-medium"
              >
                <span
                  class="h-1.5 w-1.5 shrink-0 rounded-full"
                  :class="user.is_enabled ? 'bg-emerald-500' : 'bg-gray-400'"
                />
                {{ t(user.is_enabled ? "userPage.enabled" : "userPage.disabled") }}
              </Badge>
            </div>
            <div class="mt-3 flex items-center justify-between gap-3 border-t border-gray-100 pt-3">
              <div class="min-w-0">
                <p class="text-[11px] text-gray-500">{{ t("userPage.balance") }}</p>
                <p
                  class="font-mono text-sm font-medium tabular-nums"
                  :class="isNegativePicoAmountString(user.wallet.available_amount_picos) ? 'text-red-600' : 'text-gray-900'"
                >
                  {{ formatAggregatePicoAmount(user.wallet.available_amount_picos, user.wallet.currency_code) }}
                </p>
              </div>
              <Button variant="outline" size="sm" class="shrink-0" @click="openUser(user)">
                {{ t("userPage.open") }}
              </Button>
            </div>
          </article>
        </div>

        <div
          class="app-table-region hidden overflow-hidden rounded-xl border border-gray-200/80 bg-white md:block"
          :class="{ 'opacity-60 transition-opacity': loading }"
        >
          <Table scroll>
            <TableHeader sticky>
              <TableRow class="border-b border-gray-200/80 bg-gray-50/80 hover:bg-gray-50/80">
                <TableHead class="text-xs font-medium text-gray-500">{{ t("userPage.user") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("userPage.status") }}</TableHead>
                <TableHead class="text-xs font-medium text-gray-500">{{ t("userPage.balance") }}</TableHead>
                <TableHead class="text-right text-xs font-medium text-gray-500">{{ t("common.actions") }}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              <TableRow
                v-for="user in data.items"
                :key="user.id"
                class="border-b border-gray-100 transition-colors hover:bg-gray-50/70"
              >
                <TableCell class="max-w-md whitespace-normal">
                  <div class="min-w-0">
                    <Button
                      variant="link"
                      class="h-auto max-w-full truncate p-0 text-left font-medium text-gray-900 sm:h-auto"
                      @click="openUser(user)"
                    >
                      {{ user.nickname }}
                    </Button>
                    <div class="mt-0.5 flex flex-wrap items-center gap-1.5">
                      <span class="font-mono text-xs text-gray-500">{{ user.username }}</span>
                      <Badge variant="outline" class="px-1.5 py-0 text-[11px] font-medium" :class="roleBadgeClass(user.role)">
                        {{ t(`account.${user.role}Role`) }}
                      </Badge>
                    </div>
                  </div>
                </TableCell>
                <TableCell>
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
                </TableCell>
                <TableCell>
                  <span
                    class="font-mono text-sm tabular-nums"
                    :class="isNegativePicoAmountString(user.wallet.available_amount_picos) ? 'font-medium text-red-600' : 'text-gray-700'"
                  >
                    {{ formatAggregatePicoAmount(user.wallet.available_amount_picos, user.wallet.currency_code) }}
                  </span>
                </TableCell>
                <TableCell class="text-right">
                  <Button
                    variant="ghost"
                    size="sm"
                    class="h-8 px-2.5 text-xs text-gray-700 hover:text-gray-950"
                    @click="openUser(user)"
                  >
                    {{ t("userPage.open") }}
                  </Button>
                </TableCell>
              </TableRow>
            </TableBody>
          </Table>
        </div>

        <div class="flex shrink-0 items-center justify-between gap-3 text-xs text-gray-500">
          <span class="tabular-nums">
            {{ t("userPage.pageCount", { from: page * USER_PAGE_SIZE + 1, to: Math.min((page + 1) * USER_PAGE_SIZE, data.total), total: data.total }) }}
          </span>
          <div class="flex gap-2">
            <Button variant="outline" size="sm" :disabled="page === 0" @click="changePage(-1)">
              {{ t("userPage.previous") }}
            </Button>
            <Button variant="outline" size="sm" :disabled="(page + 1) * USER_PAGE_SIZE >= data.total" @click="changePage(1)">
              {{ t("userPage.next") }}
            </Button>
          </div>
        </div>
      </template>
    </template>

    <UserGroupPage v-else ref="groupPageRef" embedded />

    <template #modals>
      <Dialog :open="createOpen" @update:open="createOpen = $event">
        <DialogContent class="sm:max-w-lg">
          <DialogHeader>
            <DialogTitle>{{ t("userPage.create") }}</DialogTitle>
          </DialogHeader>
          <form id="create-user-form" class="space-y-4" @submit.prevent="submitCreate">
            <div class="space-y-1.5">
              <div class="flex items-center gap-1.5">
                <Label for="new-username">{{ t("userPage.username") }}</Label>
                <HelpHint :label="$t('common.details')" :content="t('userPage.usernameHelp')" />
              </div>
              <Input
                id="new-username"
                v-model="username"
                required
                maxlength="64"
                autocomplete="off"
                autocapitalize="off"
                spellcheck="false"
                pattern="[a-z0-9_-]{1,64}"
                class="font-mono"
              />
            </div>
            <div class="space-y-1.5">
              <Label for="new-nickname">{{ t("userPage.nickname") }}</Label>
              <Input id="new-nickname" v-model="nickname" required />
            </div>
            <div class="space-y-1.5">
              <Label for="new-currency">{{ t("userPage.currency") }}</Label>
              <Select v-if="currency" v-model="currency">
                <SelectTrigger id="new-currency" class="w-full"><SelectValue /></SelectTrigger>
                <SelectContent>
                  <SelectItem value="CNY">CNY</SelectItem>
                  <SelectItem value="USD">USD</SelectItem>
                </SelectContent>
              </Select>
              <p v-else class="text-sm text-gray-600">
                {{ t(currencyLoading ? "common.loading" : "userPage.defaultCurrencyUnavailable") }}
              </p>
              <Button v-if="currencyError" type="button" variant="outline" size="sm" @click="loadDefaultCurrency">
                {{ t("userPage.retry") }}
              </Button>
            </div>
            <CreditMoneyInput
              v-if="currency"
              id="new-balance"
              v-model="openingBalance"
              :label="t('userPage.openingBalance')"
              :currency="currency"
              required
            />
            <div
              v-if="createUncertain"
              role="alert"
              class="space-y-2 rounded-lg border border-amber-200 bg-amber-50 p-3 text-sm text-amber-900"
            >
              <p>{{ t(recoveredUser ? "userPage.createFound" : "userPage.createUnknown") }}</p>
              <div class="flex flex-wrap gap-2">
                <Button type="button" variant="outline" size="sm" :disabled="checkingOutcome" @click="checkCreateOutcome">
                  {{ t("userPage.checkAgain") }}
                </Button>
                <Button v-if="recoveredUser" type="button" size="sm" @click="openUser(recoveredUser)">
                  {{ t("userPage.openForReset") }}
                </Button>
              </div>
            </div>
          </form>
          <DialogFooter>
            <Button variant="outline" :disabled="saving" @click="createOpen = false">
              {{ t("common.cancel") }}
            </Button>
            <Button type="submit" form="create-user-form" :disabled="saving || !currency || createUncertain">
              {{ t("userPage.create") }}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <OneTimeUserPasswordDialog :username="issuedUsername" :password="issuedPassword" @close="closeIssuedPassword" />
    </template>
  </CrudPageLayout>
</template>
