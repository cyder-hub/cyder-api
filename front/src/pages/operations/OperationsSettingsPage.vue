<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { ArrowLeft, Loader2 } from "lucide-vue-next";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";
import { Switch } from "@/components/ui/switch";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";
import IdentityMenu from "@/components/account/IdentityMenu.vue";
import { useAuthStore } from "@/store/authStore";
import { RouteName } from "@/router/route-names";
import { currentAccountGeneration, onAccountScopeChange } from "@/services/accountScope";
import { getOperationsSettings, testOperationsSettings, updateOperationsSettings } from "@/services/operations";
import { getChannelDefinitions, getProviderSummaryList } from "@/services/providers";
import { toastController } from "@/services/uiFeedback";
import type { ChannelDefinition, ProviderSummaryItem } from "@/services/types";
import { OPERATIONS_SUPPRESSIONS } from "@/services/types/operations";
import { createOperationsSettingsState } from "./operationsSettingsState";
import OperationsSecretField from "./components/OperationsSecretField.vue";
import OperationsRulesEditor from "./components/OperationsRulesEditor.vue";

const { t } = useI18n(), auth = useAuthStore(), router = useRouter();
const { settings, draft, loading, saving, testing, blocked, error, testReceipt, canWrite, valid, dirty, load, save, sendTest, dispose } = createOperationsSettingsState({ subject: () => auth.subject, get: getOperationsSettings, update: updateOperationsSettings, test: testOperationsSettings });
const busy = computed(() => loading.value || saving.value || testing.value || blocked.value);
const tab = ref("webhook"), providers = ref<ProviderSummaryItem[]>([]), definitions = ref<ChannelDefinition[]>([]), optionsFailed = ref(false);
const queued = computed(() => testReceipt.value?.admissions.filter(item => item.queued).length ?? 0);
const suppressions = computed(() => OPERATIONS_SUPPRESSIONS.filter(reason => testReceipt.value?.admissions.some(item => item.reason === reason)));
const generation = currentAccountGeneration(), optionsController = new AbortController(); let disposed = false;
async function options() {
  if (!canWrite.value || disposed) return;
  try {
    const [nextProviders, nextDefinitions] = await Promise.all([getProviderSummaryList(optionsController.signal), getChannelDefinitions(optionsController.signal)]);
    if (disposed || generation !== currentAccountGeneration()) return;
    providers.value = nextProviders; definitions.value = nextDefinitions;
  } catch { if (!disposed && generation === currentAccountGeneration()) optionsFailed.value = true; }
}
async function saveSettings() {
  const revision = settings.value?.revision;
  await save();
  if (!disposed && canWrite.value && revision !== undefined && settings.value && settings.value.revision > revision && error.value === null) toastController.success(t("operationsSettings.saved"));
}
function smtpPresent(value: boolean) {
  if (!draft.value) return;
  draft.value.smtp_present = value;
  if (!value) {
    draft.value.secrets.smtp_username = { action: "CLEAR", value: "" };
    draft.value.secrets.smtp_password = { action: "CLEAR", value: "" };
  }
}
function stop() { disposed = true; optionsController.abort(); providers.value = []; definitions.value = []; dispose(); stopScope(); }
const stopScope = onAccountScopeChange(stop);
onMounted(() => { void load(); void options(); }); onBeforeUnmount(stop);
</script>

<template>
  <div class="flex h-full min-w-0 flex-col overflow-hidden" data-notification-settings-page>
    <header class="flex h-16 shrink-0 items-center gap-3 border-b border-border px-4 sm:px-6">
      <Button variant="ghost" size="icon-sm" :aria-label="t('settingsPage.back')" @click="router.push({ name: RouteName.Settings })"><ArrowLeft /></Button>
      <h1 class="min-w-0 flex-1 truncate text-lg font-semibold tracking-tight">{{ t("operationsSettings.title") }}</h1>
      <IdentityMenu />
    </header>
    <main class="min-h-0 min-w-0 flex-1 overflow-y-auto">
      <div class="app-page"><div class="app-page-shell app-page-shell--narrow">
        <div v-if="loading" class="flex items-center justify-center py-16" role="status"><Loader2 class="size-5 animate-spin" /></div>
        <p v-else-if="!canWrite" class="text-sm text-muted-foreground">{{ t("operationsSettings.forbidden") }}</p>
        <template v-else>
          <div v-if="error" class="space-y-3 border-b border-border pb-4" data-notification-error>
            <p class="text-sm text-destructive" role="alert">{{ t(`operationsSettings.errors.${error}`) }}</p>
            <Button v-if="blocked || error === 'loadFailed'" id="notification-reload" variant="outline" :disabled="saving || testing" @click="load()">{{ t("operationsSettings.reload") }}</Button>
          </div>
          <template v-if="settings && draft">
            <Tabs v-model="tab" class="min-w-0">
              <TabsList class="grid w-full grid-cols-3"><TabsTrigger value="webhook">{{ t("operationsSettings.webhook") }}</TabsTrigger><TabsTrigger value="smtp">{{ t("operationsSettings.smtp") }}</TabsTrigger><TabsTrigger value="rules">{{ t("operationsSettings.rules") }}</TabsTrigger></TabsList>
              <TabsContent value="webhook" class="space-y-6 pt-4">
                <div class="flex items-center justify-between gap-3 rounded-lg border border-border p-3.5"><Label for="notification-webhook-enabled">{{ t("operationsSettings.webhookEnabled") }}</Label><Switch id="notification-webhook-enabled" v-model="draft.webhook_enabled" :disabled="busy" /></div>
                <OperationsSecretField field="webhook_url" v-model="draft.secrets.webhook_url" :configured="settings.webhook.endpoint_configured" :disabled="busy" />
                <OperationsSecretField field="webhook_signing_key" v-model="draft.secrets.webhook_signing_key" :configured="settings.webhook.signing_key_configured" :disabled="busy" />
              </TabsContent>
              <TabsContent value="smtp" class="space-y-6 pt-4">
                <div class="flex items-center justify-between gap-3 rounded-lg border border-border p-3.5"><Label for="notification-smtp-present">{{ t("operationsSettings.smtpConfigured") }}</Label><Switch id="notification-smtp-present" :model-value="draft.smtp_present" :disabled="busy" @update:model-value="smtpPresent" /></div>
                <template v-if="draft.smtp_present">
                  <div class="flex items-center justify-between gap-3 rounded-lg border border-border p-3.5"><Label for="notification-smtp-enabled">{{ t("operationsSettings.smtpEnabled") }}</Label><Switch id="notification-smtp-enabled" v-model="draft.smtp.enabled" :disabled="busy" /></div>
                  <div class="grid grid-cols-1 gap-4 sm:grid-cols-2"><div class="space-y-2"><Label for="notification-smtp-host">{{ t("operationsSettings.smtpHost") }}</Label><Input id="notification-smtp-host" v-model="draft.smtp.host" autocomplete="off" :disabled="busy" /></div><div class="space-y-2"><Label for="notification-smtp-port">{{ t("operationsSettings.smtpPort") }}</Label><Input id="notification-smtp-port" type="number" min="1" max="65535" step="1" :model-value="draft.smtp.port" :disabled="busy" @update:model-value="value => draft && (draft.smtp.port = value === '' ? Number.NaN : Number(value))" /></div></div>
                  <div class="space-y-2"><Label for="notification-smtp-security">{{ t("operationsSettings.smtpSecurity") }}</Label><Select v-model="draft.smtp.security" :disabled="busy"><SelectTrigger id="notification-smtp-security" class="w-full"><SelectValue /></SelectTrigger><SelectContent><SelectItem value="SMTPS">{{ t("operationsSettings.security.SMTPS") }}</SelectItem><SelectItem value="REQUIRED_STARTTLS">{{ t("operationsSettings.security.REQUIRED_STARTTLS") }}</SelectItem></SelectContent></Select></div>
                  <div class="space-y-2"><Label for="notification-smtp-sender">{{ t("operationsSettings.smtpSender") }}</Label><Input id="notification-smtp-sender" v-model="draft.smtp.sender" autocomplete="off" :disabled="busy" /></div>
                  <div class="space-y-2"><Label for="notification-smtp-recipients">{{ t("operationsSettings.smtpRecipients") }}</Label><Textarea id="notification-smtp-recipients" v-model="draft.smtp.recipients" autocomplete="off" :disabled="busy" :placeholder="t('operationsSettings.recipientsPlaceholder')" /></div>
                  <OperationsSecretField field="smtp_username" v-model="draft.secrets.smtp_username" :configured="Boolean(settings.smtp?.username_configured)" :disabled="busy" />
                  <OperationsSecretField field="smtp_password" v-model="draft.secrets.smtp_password" :configured="Boolean(settings.smtp?.password_configured)" :disabled="busy" />
                </template>
              </TabsContent>
              <TabsContent value="rules" class="pt-4"><OperationsRulesEditor v-model="draft.rules" :providers="providers" :definitions="definitions" :disabled="busy" :options-failed="optionsFailed" /></TabsContent>
            </Tabs>
            <p v-if="dirty && !valid && !error" class="text-sm text-destructive" role="alert" data-notification-invalid>{{ t("operationsSettings.errors.invalidInput") }}</p>
            <div v-if="testReceipt" class="space-y-2 border-t border-border pt-4" data-notification-test-result><p v-if="queued" class="text-sm" role="status">{{ t("operationsSettings.testQueued", { count: queued }) }}</p><p v-for="reason in suppressions" :key="reason" class="text-sm text-muted-foreground">{{ t(`operationsSettings.suppressions.${reason}`) }}</p></div>
          </template>
        </template>
      </div></div>
    </main>
    <footer v-if="canWrite && settings" class="flex shrink-0 flex-wrap justify-end gap-2 border-t border-border bg-background px-4 py-3 sm:px-6">
      <Button id="notification-test" variant="outline" class="flex-1 sm:flex-none" :disabled="busy || dirty" @click="sendTest"><Loader2 v-if="testing" class="size-4 animate-spin" />{{ t("operationsSettings.sendTest") }}</Button>
      <Button id="notification-save" class="flex-1 sm:flex-none" :disabled="busy || !dirty || !valid" @click="saveSettings"><Loader2 v-if="saving" class="size-4 animate-spin" />{{ t("common.save") }}</Button>
    </footer>
  </div>
</template>
