<script setup lang="ts">
import { RouteName } from "@/router/route-names";
import { ref } from "vue";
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
import { committedScheduleId, defaultScheduleEffectiveFrom, parseFutureScheduleEffectiveFrom, normalizedScheduleName, scheduleFailureMessage } from "./composables/schedulePageState";

const router = useRouter();
const { t } = useI18n();
const draft = ref(createScheduleDraft());
const editor = ref<InstanceType<typeof PricingScheduleEditor> | null>(null);
const effectiveFrom = ref(defaultScheduleEffectiveFrom());
const error = ref<string | null>(null);
const metadataError = ref<string | null>(null);
const saving = ref(false);
const preview = ref<PricingSchedulePreview | null>(null);
const previewError = ref<string | null>(null);
const previewLoading = ref(false);

async function save(): Promise<void> {
  if (saving.value) return;
  const payload = editor.value?.payload();
  const timestamp = parseFutureScheduleEffectiveFrom(effectiveFrom.value);
  metadataError.value = timestamp === null ? t("pricingSchedulePage.futureEffectiveError") : null;
  if (!payload || metadataError.value || timestamp === null) return;
  saving.value = true; error.value = null;
  try {
    const result = await createPricingSchedule({ name: normalizedScheduleName(draft.value.name)!, description: draft.value.description || null, effective_from: timestamp, payload });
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
  <CrudPageLayout :title="$t('pricingSchedulePage.newTitle')" content-class="space-y-4">
    <template #actions>
      <Button variant="outline" @click="router.push({ name: RouteName.PricingSchedule })">
        <ArrowLeft class="h-4 w-4" />{{ $t("common.back") }}
      </Button>
    </template>
    <section class="rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
      <div class="max-w-sm">
        <Label for="schedule-effective-from" class="text-gray-700">{{ $t("pricingSchedulePage.effectiveFrom") }}</Label>
        <Input id="schedule-effective-from" v-model="effectiveFrom" type="datetime-local" class="mt-1.5 font-mono text-sm" />
      </div>
      <p v-if="metadataError" role="alert" class="mt-2 text-sm text-red-700">{{ metadataError }}</p>
    </section>
    <div class="rounded-xl border border-gray-200/80 bg-white p-4 sm:p-5">
      <PricingScheduleEditor ref="editor" v-model="draft" :preview="preview" :preview-loading="previewLoading" :preview-error="previewError" @preview-requested="requestPreview" />
    </div>
    <p v-if="error" role="alert" class="rounded-xl border border-red-200 bg-red-50/80 p-3.5 text-sm text-red-700">{{ error }}</p>
    <div class="flex justify-end rounded-xl border border-gray-200/80 bg-white p-4">
      <Button :disabled="saving" @click="save">
        <Loader2 v-if="saving" class="h-4 w-4 animate-spin" />
        <Save v-else class="h-4 w-4" />{{ $t("pricingSchedulePage.create") }}
      </Button>
    </div>
  </CrudPageLayout>
</template>
