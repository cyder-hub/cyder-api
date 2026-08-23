import { reactive, toRefs } from "vue";
import { defineStore } from "pinia";

import * as rateCardService from "@/services/rateCards";
import {
  createRateCardStateController,
  createRateCardStoreState,
} from "@/pages/rate-card/composables/rateCardState";

export const useRateCardStore = defineStore("rate-card", () => {
  const state = reactive(createRateCardStoreState());
  const controller = createRateCardStateController(
    {
      list: rateCardService.getRateCardList,
      detail: rateCardService.getRateCard,
      replaceDraft: rateCardService.replaceRateCardDraft,
      preview: rateCardService.previewRateCard,
    },
    state,
  );

  return {
    ...toRefs(state),
    loadList: controller.loadList,
    loadDetail: controller.loadDetail,
    markDraftDirty: controller.markDraftDirty,
    saveDraft: controller.saveDraft,
    runDetailMutation: controller.runDetailMutation,
    runPreview: controller.runPreview,
    cancelPreview: controller.cancelPreview,
    clearConflict: controller.clearConflict,
    stop: controller.stop,
  };
});
