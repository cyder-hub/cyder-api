import type { Pinia } from "pinia";
import { onAccountScopeChange } from "@/services/accountScope";
import { clearAccountFeedback } from "@/services/uiFeedback";
import { useChannelDefinitionStore } from "./channelDefinitionStore";
import { useLogicalModelStore } from "./logicalModelStore";
import { useModelStore } from "./modelStore";
import { usePricingScheduleStore } from "./pricingScheduleStore";
import { useProviderBalanceStore } from "./providerBalanceStore";
import { useProviderStore } from "./providerStore";
import { useRateCardStore } from "./rateCardStore";
import { useRequestRecordStore } from "./requestRecordStore";

/** Clears account-owned state. Language and other browser preferences live elsewhere. */
export function startAccountCacheIsolation(pinia: Pinia): () => void {
  return onAccountScopeChange(() => {
    clearAccountFeedback();
    useChannelDefinitionStore(pinia).clearSession();
    useLogicalModelStore(pinia).clearSession();
    useModelStore(pinia).clearSession();
    usePricingScheduleStore(pinia).clearSession();
    useProviderBalanceStore(pinia).clearSession();
    useProviderStore(pinia).clearSession();
    useRateCardStore(pinia).clearSession();
    useRequestRecordStore(pinia).clearSession();
  });
}
