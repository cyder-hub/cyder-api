<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, watch } from "vue";
import { useRouter } from "vue-router";
import { useI18n } from "vue-i18n";
import { ArrowLeft, Loader2, Save } from "lucide-vue-next";

import PageHeader from "@/components/PageHeader.vue";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "@/components/ui/select";
import { Textarea } from "@/components/ui/textarea";
import { createRateCardWithVersion, previewRateCard } from "@/services/rateCards";
import type { ModelKind, PricingPreviewResult, RequestOutcome, UsageSample } from "@/services/types";
import { toastController } from "@/services/uiFeedback";
import RateCardPreviewPanel from "./components/RateCardPreviewPanel.vue";
import RateCardVersionEditor from "./components/RateCardVersionEditor.vue";
import { buildPricingPayload, createEmptyPricingEditor } from "./composables/pricingProfileEditor";
import { CREATE_RATE_CARD_CURRENCIES, type CreateRateCardCurrency } from "./types";

const router = useRouter();
const { t } = useI18n();
const form = reactive({
  name: "",
  description: "",
  modelKind: "CHAT" as ModelKind,
  currency: "USD" as CreateRateCardCurrency,
});
const editor = ref(createEmptyPricingEditor(form.modelKind));
const issues = ref<string[]>([]);
const previewLoading = ref(false);
const previewError = ref<string | null>(null);
const previewResult = ref<PricingPreviewResult | null>(null);
const saving = ref(false);
const canCreate = computed(() => Boolean(form.name.trim()) && !saving.value);
let previewController: AbortController | null = null;
let previewSequence = 0;

function clearPreview(): void {
  previewController?.abort();
  previewController = null;
  previewSequence += 1;
  previewLoading.value = false;
  previewError.value = null;
  previewResult.value = null;
}

watch(() => form.modelKind, (kind) => {
  editor.value = createEmptyPricingEditor(kind);
  issues.value = [];
  clearPreview();
});
watch(() => form.currency, clearPreview);
watch(editor, () => {
  if (previewResult.value || previewError.value) clearPreview();
}, { deep: true });

async function runPreview(input: {
  usage: UsageSample;
  requestOutcome: RequestOutcome;
}): Promise<void> {
  const built = buildPricingPayload(editor.value, form.modelKind, 0);
  if (!built.ok) {
    issues.value = built.issues.map((issue) => issue.message);
    previewResult.value = null;
    return;
  }
  issues.value = [];
  previewController?.abort();
  const controller = new AbortController();
  previewController = controller;
  const sequence = ++previewSequence;
  previewLoading.value = true;
  previewError.value = null;
  try {
    const result = await previewRateCard({
      source: "INLINE_PRICING",
      model_kind: form.modelKind,
      currency_code: form.currency,
      pricing_schema_version: 1,
      pricing: built.pricing,
      usage: input.usage,
      request_outcome: input.requestOutcome,
    }, controller.signal);
    if (sequence === previewSequence) previewResult.value = result;
  } catch (error) {
    if (!controller.signal.aborted && sequence === previewSequence) {
      previewError.value = error instanceof Error ? error.message : String(error);
      previewResult.value = null;
    }
  } finally {
    if (sequence === previewSequence) previewLoading.value = false;
  }
}

async function create(): Promise<void> {
  if (!canCreate.value) return;
  const built = buildPricingPayload(editor.value, form.modelKind);
  if (!built.ok) {
    issues.value = built.issues.map((issue) => issue.message);
    return;
  }
  issues.value = [];
  saving.value = true;
  try {
    const result = await createRateCardWithVersion({
      name: form.name.trim(),
      description: form.description.trim() || null,
      model_kind: form.modelKind,
      currency_code: form.currency,
      effective_from: built.effectiveFrom,
      pricing_schema_version: 1,
      pricing: built.pricing,
    });
    toastController.success(t("rateCardNewPage.created"));
    await router.replace({ name: "RateCardEdit", params: { id: result.id } });
  } catch (error) {
    toastController.error(error instanceof Error ? error.message : String(error));
  } finally {
    saving.value = false;
  }
}

onBeforeUnmount(() => previewController?.abort());
</script>

<template>
  <div class="app-page">
    <div class="app-page-shell max-w-6xl space-y-5">
      <PageHeader :title="t('rateCardNewPage.title')">
        <template #actions>
          <Button variant="outline" @click="router.push({ name: 'RateCard' })">
            <ArrowLeft class="h-4 w-4" />{{ t("common.back") }}
          </Button>
          <Button :disabled="!canCreate" @click="create">
            <Loader2 v-if="saving" class="h-4 w-4 animate-spin" />
            <Save v-else class="h-4 w-4" />
            {{ t("rateCardNewPage.create") }}
          </Button>
        </template>
      </PageHeader>

      <section class="grid gap-4 border-y border-border py-5 sm:grid-cols-2 lg:grid-cols-4">
        <div>
          <Label for="rate-card-name">{{ t("rateCardNewPage.name") }}</Label>
          <Input id="rate-card-name" v-model="form.name" class="mt-1.5" maxlength="120" autofocus />
        </div>
        <div>
          <Label for="rate-card-kind">{{ t("rateCardNewPage.modelKind") }}</Label>
          <Select v-model="form.modelKind">
            <SelectTrigger id="rate-card-kind" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem value="CHAT">{{ t("modelKinds.CHAT") }}</SelectItem>
              <SelectItem value="EMBEDDING">{{ t("modelKinds.EMBEDDING") }}</SelectItem>
              <SelectItem value="RERANK">{{ t("modelKinds.RERANK") }}</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div>
          <Label for="rate-card-currency">{{ t("rateCardNewPage.currency") }}</Label>
          <Select v-model="form.currency">
            <SelectTrigger id="rate-card-currency" class="mt-1.5 w-full"><SelectValue /></SelectTrigger>
            <SelectContent>
              <SelectItem v-for="option in CREATE_RATE_CARD_CURRENCIES" :key="option.value" :value="option.value">{{ option.label }}</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div>
          <Label for="rate-card-description">{{ t("rateCardNewPage.description") }}</Label>
          <Textarea id="rate-card-description" v-model="form.description" class="mt-1.5 min-h-9" maxlength="1000" />
        </div>
      </section>

      <RateCardVersionEditor v-model="editor" :model-kind="form.modelKind" />
      <div v-if="issues.length" class="border-y border-destructive/20 bg-destructive/5 py-3 text-sm text-destructive">
        <p v-for="issue in issues" :key="issue">{{ issue }}</p>
      </div>

      <RateCardPreviewPanel
        :model-kind="form.modelKind"
        :versions="[]"
        :loading="previewLoading"
        :error="previewError"
        :result="previewResult"
        @preview="runPreview"
        @cancel="clearPreview"
      />
    </div>
  </div>
</template>
