import {
  accountVerificationState,
  beginAccountVerification,
  currentAccountSubject,
  failAccountVerification,
  invalidateAccountData,
} from "./accountScope.ts";

export const MANAGER_AUTH_CHANNEL_NAME = "cyder-web-auth-v2";
export const MANAGER_AUTH_EVENT_SCHEMA_VERSION = 2;

export type ManagerAuthCoordinationEvent =
  | { schema_version: 2; type: "session_changed"; user_id: number }
  | { schema_version: 2; type: "session_revoked" }
  | { schema_version: 2; type: "authorization_changed" };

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
  if (event.schema_version !== MANAGER_AUTH_EVENT_SCHEMA_VERSION) return false;
  if (event.type === "session_changed") {
    return keys.join(",") === "schema_version,type,user_id" &&
      Number.isSafeInteger(event.user_id) && Number(event.user_id) > 0;
  }
  return keys.join(",") === "schema_version,type" &&
    (event.type === "session_revoked" || event.type === "authorization_changed");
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

  const converge = (verifyVisibleTab = false): void => {
    if (documentTarget?.visibilityState === "hidden") return;
    if (verifyVisibleTab && currentAccountSubject() !== null) {
      if (!accountVerificationState().pending) deps.invalidateAccessRecovery();
      beginAccountVerification();
    }
    void deps.recoverAccess().catch(() => {
      if (accountVerificationState().pending) failAccountVerification();
    });
  };

  const onMessage = (message: MessageEventLike): void => {
    if (!isCoordinationEvent(message.data)) return;
    if (message.data.type === "session_revoked") {
      deps.revokeLocalSession();
      return;
    }
    deps.invalidateAccessRecovery();
    if (message.data.type === "session_changed" &&
        currentAccountSubject()?.user_id !== message.data.user_id) {
      (deps.clearForPeerSessionChange ?? deps.revokeLocalSession)();
    } else if (message.data.type === "authorization_changed") {
      invalidateAccountData();
    }
    converge();
  };
  const onFocus = (): void => converge(true);
  const onVisibilityChange = (): void => {
    if (documentTarget?.visibilityState === "visible") converge(true);
  };

  channel?.addEventListener("message", onMessage);
  windowTarget?.addEventListener("focus", onFocus);
  documentTarget?.addEventListener("visibilitychange", onVisibilityChange);

  const announce = (type: ManagerAuthCoordinationEvent["type"]): void => {
    if (type === "session_changed") {
      const userId = currentAccountSubject()?.user_id;
      if (userId === undefined) return;
      channel?.postMessage({ schema_version: MANAGER_AUTH_EVENT_SCHEMA_VERSION, type, user_id: userId });
    } else {
      channel?.postMessage({ schema_version: MANAGER_AUTH_EVENT_SCHEMA_VERSION, type });
    }
  };

  return {
    announceSessionChanged: () => announce("session_changed"),
    announceSessionRevoked: () => announce("session_revoked"),
    announceAuthorizationChanged: () => announce("authorization_changed"),
    recheck: () => converge(true),
    dispose: () => {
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
