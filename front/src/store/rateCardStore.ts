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
    },
    state,
  );
  function clearSession() {
    controller.stop();
    Object.assign(state, createRateCardStoreState());
  }
  return { ...toRefs(state), ...controller, clearSession };
});
