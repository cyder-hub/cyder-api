import { ref } from "vue";

import type { ProviderCredentialReveal } from "@/services/types";

/** Component-local plaintext ownership. Never move these refs into Pinia or storage. */
export function useProviderCredentialSecretState() {
  const draftSecret = ref("");
  const revealedSecret = ref<ProviderCredentialReveal | null>(null);

  function openCreate() {
    clearDialog();
  }

  function setRevealed(secret: ProviderCredentialReveal | null) {
    revealedSecret.value = secret;
  }

  function clearDialog() {
    draftSecret.value = "";
  }

  function clearAll() {
    clearDialog();
    revealedSecret.value = null;
  }

  return {
    draftSecret,
    revealedSecret,
    openCreate,
    setRevealed,
    clearDialog,
    providerChanged: clearAll,
    leaveRoute: clearAll,
    logout: clearAll,
  };
}
