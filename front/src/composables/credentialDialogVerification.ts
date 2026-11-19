import { ref } from "vue";
import { accountVerificationState, onAccountVerificationChange } from "../services/accountScope.ts";

export function watchCredentialDialogVerification(canResume: () => boolean, discard: () => void) {
  const verifying = ref(accountVerificationState().pending);
  const stopVerification = onAccountVerificationChange(({ pending, failed }) => {
    // Hide idle forms while focus returns from a password manager and the account is checked.
    verifying.value = pending;
    if (failed || (pending && !canResume())) discard();
  });
  return { verifying, stopVerification };
}
