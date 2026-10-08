<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { computed, ref } from "vue";
import { useI18n } from "vue-i18n";
import { useRouter } from "vue-router";
import { ArrowLeft, Loader2, Save } from "lucide-vue-next";
import CrudPageLayout from "@/components/CrudPageLayout.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { createPricingSchedule, previewPricingScheduleDraft } from "@/services/pricingSchedules";
import type { PricingSchedulePreview } from "@/services/types/pricingSchedules";
import PricingScheduleEditor from "./components/PricingScheduleEditor.vue";
import { createScheduleDraft, toSchedulePayload } from "./composables/scheduleEditor";
import { committedScheduleId, defaultScheduleEffectiveFrom, parseFutureScheduleEffectiveFrom, scheduleFailureMessage } from "./composables/schedulePageState";

const router = useRouter();
const { t } = useI18n();
const draft = ref(createScheduleDraft());
const editor = ref<InstanceType<typeof PricingScheduleEditor> | null>(null);
const nameKey = ref("");
const effectiveFrom = ref(defaultScheduleEffectiveFrom());
const error = ref<string | null>(null);
const metadataError = ref<string | null>(null);
const saving = ref(false);
const preview = ref<PricingSchedulePreview | null>(null);
const previewError = ref<string | null>(null);
const previewLoading = ref(false);
const validKey = computed(() => /^[a-z0-9_-]{1,64}$/.test(nameKey.value));

async function save(): Promise<void> {
  if (saving.value) return;
  const payload = editor.value?.payload();
  const timestamp = parseFutureScheduleEffectiveFrom(effectiveFrom.value);
  metadataError.value = !validKey.value ? t("pricingSchedulePage.keyError") : timestamp === null ? t("pricingSchedulePage.futureEffectiveError") : null;
  if (!payload || metadataError.value || timestamp === null) return;
  saving.value = true; error.value = null;
  try {
    const result = await createPricingSchedule({ name_key: nameKey.value, name: draft.value.name, description: draft.value.description || null, effective_from: timestamp, payload });
    await router.replace({ name: RouteName.PricingScheduleEdit, params: { id: result.id } });
  } catch (cause) {
    const savedId = committedScheduleId(cause);
    if (savedId !== null) {
      await router.replace({ name: RouteName.PricingScheduleEdit, params: { id: savedId }, query: { saved: "1" } });
    } else error.value = scheduleFailureMessage(cause, t("pricingSchedulePage.createFailed"));
  }
  finally { saving.value = false; }
}
async function requestPreview(pricingAt: number): Promise<void> {
  const payload = toSchedulePayload(draft.value);
  if (!payload) return;
  previewLoading.value = true; previewError.value = null; preview.value = null;
  try { preview.value = await previewPricingScheduleDraft(pricingAt, payload); }
  catch (cause) { previewError.value = scheduleFailureMessage(cause, t("pricingSchedulePage.previewFailed")); }
  finally { previewLoading.value = false; }
}
</script>

<template>
  <CrudPageLayout :title="$t('pricingSchedulePage.newTitle')" content-class="space-y-5">
    <template #actions><Button variant="outline" @click="router.push({ name: RouteName.PricingSchedule })"><ArrowLeft />{{ $t("common.back") }}</Button></template>
    <section class="rounded-xl border border-gray-200 bg-white p-4 sm:p-5"><div class="grid gap-4 sm:grid-cols-2"><div><Label for="schedule-name-key">{{ $t("pricingSchedulePage.nameKey") }}</Label><Input id="schedule-name-key" v-model="nameKey" class="mt-1.5 font-mono" maxlength="64" placeholder="business-hours" /><p class="mt-1 text-xs text-gray-500">{{ $t("pricingSchedulePage.nameKeyHelp") }}</p></div><div><Label for="schedule-effective-from">{{ $t("pricingSchedulePage.effectiveFrom") }}</Label><Input id="schedule-effective-from" v-model="effectiveFrom" type="datetime-local" class="mt-1.5" /></div></div><p v-if="metadataError" role="alert" class="mt-2 text-sm text-red-700">{{ metadataError }}</p></section>
    <PricingScheduleEditor ref="editor" v-model="draft" :preview="preview" :preview-loading="previewLoading" :preview-error="previewError" @preview-requested="requestPreview" />
    <p v-if="error" role="alert" class="rounded-lg border border-red-200 bg-red-50 p-3 text-sm text-red-700">{{ error }}</p>
    <div class="flex justify-end"><Button :disabled="saving" @click="save"><Loader2 v-if="saving" class="animate-spin" /><Save v-else />{{ $t("pricingSchedulePage.create") }}</Button></div>
  </CrudPageLayout>
</template>
