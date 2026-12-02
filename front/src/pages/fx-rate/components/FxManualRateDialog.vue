<script setup lang="ts">
import { reactive, ref, watch } from "vue";
import { useI18n } from "vue-i18n";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import { toastController } from "@/services/uiFeedback";
import type { FxRateStatus, FxStatePair, ManualFxRatePayload } from "@/services/types";
import { buildManualFxRatePayload, fxStatePair, FxRateInputError } from "../composables/fxRateState";

const props = defineProps<{ open: boolean; busy: boolean; status: FxRateStatus | null; intentResetToken: number }>();
const emit = defineEmits<{
  (event: "update:open", value: boolean): void;
  (event: "submit", payload: ManualFxRatePayload): void;
}>();
const { t } = useI18n();
const form = reactive({ rate: "", reason: "" });
const expected = ref<FxStatePair | null>(null);
const needsReview = ref(false);
function acceptCurrentState() {
  expected.value = props.status ? fxStatePair(props.status) : null;
  needsReview.value = false;
}
watch(() => props.open, (open) => {
  if (open) {
    form.rate = "";
    form.reason = "";
    acceptCurrentState();
  }
});
// A conflict requires an explicit review; refreshing the page state never replays this draft.
watch(() => props.intentResetToken, () => { if (props.open) needsReview.value = true; });
function submit() {
  if (!expected.value || needsReview.value || props.busy) return;
  try { emit("submit", buildManualFxRatePayload({ ...form, expected: expected.value })); }
  catch (error: unknown) {
    toastController.error(error instanceof FxRateInputError ? t(`fxRatePage.validation.${error.code}`) : t("common.unknownError"));
  }
}
</script>

<template>
  <Dialog :open="open" @update:open="!busy && emit('update:open', $event)">
    <DialogContent class="sm:max-w-lg">
      <form class="flex flex-col gap-5" @submit.prevent="submit">
        <DialogHeader>
          <DialogTitle>{{ t("fxRatePage.manual.title") }}</DialogTitle>
          <DialogDescription>{{ t("fxRatePage.manual.description") }}</DialogDescription>
        </DialogHeader>
        <FieldGroup>
          <Field>
            <FieldLabel for="fx-manual-rate">{{ t("fxRatePage.manual.rate") }}</FieldLabel>
            <Input id="fx-manual-rate" v-model="form.rate" inputmode="decimal" autocomplete="off" class="font-mono" :disabled="busy" />
            <FieldDescription>{{ t("fxRatePage.manual.rateHelp") }}</FieldDescription>
          </Field>
          <Field>
            <FieldLabel for="fx-reason">{{ t("fxRatePage.manual.reason") }}</FieldLabel>
            <Textarea id="fx-reason" v-model="form.reason" :disabled="busy" class="min-h-24" />
          </Field>
        </FieldGroup>
        <div v-if="needsReview" class="flex flex-col gap-2" role="alert">
          <p class="text-sm text-destructive">{{ t("fxRatePage.errors.conflictReloaded") }}</p>
          <Button type="button" variant="outline" :disabled="busy || !status" @click="acceptCurrentState">{{ t("fxRatePage.manual.reviewCurrent") }}</Button>
        </div>
        <DialogFooter>
          <Button type="button" variant="ghost" :disabled="busy" @click="emit('update:open', false)">{{ t("common.cancel") }}</Button>
          <Button type="submit" :disabled="busy || !expected || needsReview">{{ busy ? t("common.saving") : t("fxRatePage.manual.submit") }}</Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
