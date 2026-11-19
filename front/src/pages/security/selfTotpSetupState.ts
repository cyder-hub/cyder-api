import { ref } from "vue";
import { accountVerificationState, currentAccountGeneration, onAccountScopeChange } from "../../services/accountScope.ts";
import { watchCredentialDialogVerification } from "../../composables/credentialDialogVerification.ts";
import { authErrorCode } from "../../services/authErrors.ts";
import type { UserTotpSetup, UserTotpLifecycleResult } from "../../services/types/auth.ts";

export type TotpSetupMode = "enroll" | "replace";
type SetupError = "challengeExpired" | "challengeEnded" | "totpInvalid" | "currentPassword" | "stateChanged" | "invalidRequest" | "busy" | "unavailable" | "failed";
interface Dependencies {
  mode: () => TotpSetupMode;
  startEnrollment: (password: string) => Promise<UserTotpSetup>;
  startReplacement: (code: string) => Promise<UserTotpSetup>;
  confirmEnrollment: (challenge: string, code: string) => Promise<UserTotpLifecycleResult>;
  confirmReplacement: (challenge: string, code: string) => Promise<UserTotpLifecycleResult>;
  qr: (uri: string) => boolean[][];
  completed: () => void;
  close: () => void;
  now?: () => number;
}

export function createSelfTotpSetup(deps: Dependencies) {
  const stage = ref<"credentials" | "setup" | "recovery_codes">("credentials");
  const currentPassword = ref("");
  const currentTotpCode = ref("");
  const newTotpCode = ref("");
  const manualSecret = ref("");
  const otpauthUri = ref("");
  const qrMatrix = ref<boolean[][]>([]);
  const recoveryCodes = ref<string[]>([]);
  const recoveryCodesSaved = ref(false);
  const remainingSeconds = ref(0);
  const isLoading = ref(false);
  const error = ref<SetupError | null>(null);
  const now = deps.now ?? Date.now;
  const generation = currentAccountGeneration();
  let challenge = "";
  let expiresAt = 0;
  let failures = 0;
  let version = 0;
  let disposed = false;
  let timer: ReturnType<typeof setInterval> | null = null;
  const current = (started: number) => !disposed && started === version
    && generation === currentAccountGeneration() && !accountVerificationState().pending;

  function clearMaterial(): void {
    if (timer !== null) clearInterval(timer);
    timer = null;
    expiresAt = 0;
    remainingSeconds.value = 0;
    challenge = "";
    manualSecret.value = "";
    otpauthUri.value = "";
    qrMatrix.value = [];
    newTotpCode.value = "";
  }
  function reset(): void {
    version += 1;
    clearMaterial();
    currentPassword.value = "";
    currentTotpCode.value = "";
    recoveryCodes.value = [];
    recoveryCodesSaved.value = false;
    stage.value = "credentials";
    isLoading.value = false;
    error.value = null;
    failures = 0;
  }
  function tick(): void {
    if (!expiresAt) return;
    remainingSeconds.value = Math.max(0, Math.ceil((expiresAt - now()) / 1000));
    // A confirmation admitted before expiry can still finish and deliver its codes.
    if (remainingSeconds.value === 0 && !isLoading.value) {
      reset();
      error.value = "challengeExpired";
    }
  }
  function failure(cause: unknown, mode: TotpSetupMode): void {
    const code = authErrorCode(cause);
    if (code === 1410) {
      error.value = stage.value === "setup" || mode === "replace" ? "totpInvalid" : "currentPassword";
      if (stage.value === "setup" && ++failures >= 5) { reset(); error.value = "challengeEnded"; }
    } else if (code === 1411) { reset(); error.value = "stateChanged"; }
    else error.value = code === 1400 ? "invalidRequest" : code === 1413 ? "busy" : code === 1414 ? "unavailable" : "failed";
  }
  async function start(): Promise<void> {
    if (isLoading.value || !current(version)) return;
    const started = ++version;
    const mode = deps.mode();
    isLoading.value = true;
    error.value = null;
    try {
      const result = mode === "enroll" ? await deps.startEnrollment(currentPassword.value) : await deps.startReplacement(currentTotpCode.value);
      if (!current(started)) return;
      const matrix = deps.qr(result.otpauth_uri);
      currentPassword.value = "";
      currentTotpCode.value = "";
      challenge = result.setup_challenge;
      manualSecret.value = result.manual_secret;
      otpauthUri.value = result.otpauth_uri;
      qrMatrix.value = matrix;
      stage.value = "setup";
      remainingSeconds.value = Math.max(1, Math.floor(result.expires_in));
      expiresAt = now() + remainingSeconds.value * 1000;
      if (timer !== null) clearInterval(timer);
      timer = setInterval(tick, 1000);
      failures = 0;
    } catch (cause) {
      if (current(started)) {
        currentPassword.value = "";
        currentTotpCode.value = "";
        failure(cause, mode);
      }
    } finally { if (current(started)) isLoading.value = false; }
  }
  async function confirm(): Promise<void> {
    tick();
    if (isLoading.value || !challenge || !current(version)) return;
    const started = version;
    const mode = deps.mode();
    isLoading.value = true;
    error.value = null;
    try {
      const result = mode === "enroll" ? await deps.confirmEnrollment(challenge, newTotpCode.value) : await deps.confirmReplacement(challenge, newTotpCode.value);
      if (!current(started)) return;
      clearMaterial();
      recoveryCodes.value = [...(result.recovery_codes ?? [])];
      stage.value = "recovery_codes";
      recoveryCodesSaved.value = false;
      deps.completed();
    } catch (cause) {
      if (current(started)) { newTotpCode.value = ""; failure(cause, mode); }
    } finally { if (current(started)) { isLoading.value = false; tick(); } }
  }
  function finish(): void { if (!recoveryCodesSaved.value) return; reset(); deps.close(); }
  function dispose(): void { disposed = true; reset(); stopScope(); stopVerification(); }
  const stopScope = onAccountScopeChange(() => { dispose(); deps.close(); });
  const { verifying, stopVerification } = watchCredentialDialogVerification(() => !isLoading.value, () => { reset(); deps.close(); });
  return { stage, currentPassword, currentTotpCode, newTotpCode, manualSecret, otpauthUri, qrMatrix, recoveryCodes, recoveryCodesSaved, remainingSeconds, isLoading, verifying, error, reset, tick, start, confirm, finish, dispose };
}
