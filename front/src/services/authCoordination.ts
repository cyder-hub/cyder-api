import {
  accountVerificationState,
  currentAccountSubject,
  failAccountVerification,
  invalidateAccountData,
} from "./accountScope.ts";

export const MANAGER_AUTH_CHANNEL_NAME = "cyder-web-auth";
export const DEFAULT_FOCUS_VERIFICATION_COOLDOWN_MS = 30_000;

export type ManagerAuthCoordinationEvent =
  | { type: "session_changed"; user_id: number }
  | { type: "session_revoked" }
  | { type: "authorization_changed" };

interface MessageEventLike {
  data: unknown;
}

export interface BroadcastChannelLike {
  addEventListener: (
    type: "message",
    listener: (event: MessageEventLike) => void,
  ) => void;
  removeEventListener: (
    type: "message",
    listener: (event: MessageEventLike) => void,
  ) => void;
  postMessage: (event: ManagerAuthCoordinationEvent) => void;
  close: () => void;
}

interface WindowLifecycleTarget {
  addEventListener: (type: "focus", listener: () => void) => void;
  removeEventListener: (type: "focus", listener: () => void) => void;
}

interface DocumentLifecycleTarget {
  visibilityState: string;
  addEventListener: (
    type: "visibilitychange",
    listener: () => void,
  ) => void;
  removeEventListener: (
    type: "visibilitychange",
    listener: () => void,
  ) => void;
}

export interface AuthCoordinationDependencies {
  recoverAccess: () => Promise<string>;
  invalidateAccessRecovery: () => void;
  revokeLocalSession: () => void;
  clearForPeerSessionChange?: () => void;
}

export interface AuthCoordinationEnvironment {
  createChannel?: () => BroadcastChannelLike | null;
  windowTarget?: WindowLifecycleTarget | null;
  documentTarget?: DocumentLifecycleTarget | null;
  focusCooldownMs?: number;
  now?: () => number;
}

function defaultChannel(): BroadcastChannelLike | null {
  if (typeof BroadcastChannel === "undefined") return null;
  return new BroadcastChannel(
    MANAGER_AUTH_CHANNEL_NAME,
  ) as BroadcastChannelLike;
}

function isCoordinationEvent(
  value: unknown,
): value is ManagerAuthCoordinationEvent {
  if (!value || typeof value !== "object" || Array.isArray(value)) return false;
  const event = value as Record<string, unknown>;
  const keys = Object.keys(event).sort();
  if (event.type === "session_changed") {
    return (
      keys.join(",") === "type,user_id" &&
      Number.isSafeInteger(event.user_id) &&
      Number(event.user_id) > 0
    );
  }
  return (
    keys.join(",") === "type" &&
    (event.type === "session_revoked" || event.type === "authorization_changed")
  );
}

export function createAuthCoordination(
  deps: AuthCoordinationDependencies,
  environment: AuthCoordinationEnvironment = {},
) {
  let channel: BroadcastChannelLike | null = null;
  try {
    channel = (environment.createChannel ?? defaultChannel)();
  } catch {
    channel = null;
  }

  const windowTarget =
    environment.windowTarget === undefined
      ? typeof window === "undefined"
        ? null
        : window
      : environment.windowTarget;
  const documentTarget =
    environment.documentTarget === undefined
      ? typeof document === "undefined"
        ? null
        : document
      : environment.documentTarget;
  const focusCooldownMs =
    environment.focusCooldownMs ?? DEFAULT_FOCUS_VERIFICATION_COOLDOWN_MS;
  const now = environment.now ?? (() => Date.now());

  let lastVerifiedAt = currentAccountSubject() !== null ? now() : 0;
  let inFlight = false;
  let disposed = false;

  const converge = (options: {
    verifyVisibleTab?: boolean;
    respectCooldown?: boolean;
  } = {}): void => {
    const { verifyVisibleTab = false, respectCooldown = false } = options;
    if (disposed || documentTarget?.visibilityState === "hidden") return;
    if (respectCooldown && inFlight) return;
    if (
      respectCooldown &&
      currentAccountSubject() !== null &&
      !accountVerificationState().failed &&
      now() - lastVerifiedAt < focusCooldownMs
    ) {
      return;
    }
    if (verifyVisibleTab && currentAccountSubject() !== null) {
      if (!accountVerificationState().pending) deps.invalidateAccessRecovery();
    }
    inFlight = true;
    void deps
      .recoverAccess()
      .then(() => {
        if (!disposed) lastVerifiedAt = now();
      })
      .catch(() => {
        if (accountVerificationState().pending) failAccountVerification();
      })
      .finally(() => {
        inFlight = false;
      });
  };

  const onMessage = (message: MessageEventLike): void => {
    if (!isCoordinationEvent(message.data)) return;
    if (message.data.type === "session_revoked") {
      lastVerifiedAt = 0;
      deps.revokeLocalSession();
      return;
    }
    lastVerifiedAt = 0;
    deps.invalidateAccessRecovery();
    if (
      message.data.type === "session_changed" &&
      currentAccountSubject()?.user_id !== message.data.user_id
    ) {
      (deps.clearForPeerSessionChange ?? deps.revokeLocalSession)();
    } else if (message.data.type === "authorization_changed") {
      invalidateAccountData();
    }
    converge();
  };
  const onFocus = (): void =>
    converge({ verifyVisibleTab: true, respectCooldown: true });
  const onVisibilityChange = (): void => {
    if (documentTarget?.visibilityState === "visible") {
      converge({ verifyVisibleTab: true, respectCooldown: true });
    }
  };

  channel?.addEventListener("message", onMessage);
  windowTarget?.addEventListener("focus", onFocus);
  documentTarget?.addEventListener("visibilitychange", onVisibilityChange);

  const announce = (type: ManagerAuthCoordinationEvent["type"]): void => {
    if (type === "session_changed") {
      const userId = currentAccountSubject()?.user_id;
      if (userId === undefined) return;
      channel?.postMessage({ type, user_id: userId });
    } else {
      channel?.postMessage({ type });
    }
  };

  return {
    announceSessionChanged: () => announce("session_changed"),
    announceSessionRevoked: () => announce("session_revoked"),
    announceAuthorizationChanged: () => announce("authorization_changed"),
    markVerified: () => {
      if (!disposed) lastVerifiedAt = now();
    },
    recheck: () => converge({ verifyVisibleTab: true, respectCooldown: false }),
    dispose: () => {
      disposed = true;
      channel?.removeEventListener("message", onMessage);
      channel?.close();
      windowTarget?.removeEventListener("focus", onFocus);
      documentTarget?.removeEventListener(
        "visibilitychange",
        onVisibilityChange,
      );
    },
  };
}
