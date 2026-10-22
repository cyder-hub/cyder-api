import { request } from "./http";
import type { AxiosRequestConfig } from "axios";
import { approvalRequestConfig, runWithManagerReauth, runWithSecretGovernanceReauth } from "./managerReauth";
import { collectUserKeyOptions } from "./userKeyOptions";
import type {
  CreatedUser, CreateUserKeyPayload, CreateUserPayload, ResetUserPasswordResult, UpdateUserKeyPayload, UserDefaults,
  ExpectedUserSecurityRevisions, UserSecurityMutationResult,
  UpdateUserPayload, User, UserKeyDetail, UserKeyIssued, UserKeyOption, UserKeyPage,
  UserPage, UserPlan, UserPlanPayload, UserSearch,
  UserWalletAdjustment, UserWalletAdjustmentPayload,
} from "./types/users";

const root = "/api/admin/user";
// A lost response must not cause automatic authentication replay of a credential mutation.
const noCredentialReplay: AxiosRequestConfig & { _skipAuthRetry: boolean } = { _skipAuthRetry: true };
const userPath = (id: number) => `${root}/${id}`;
const keyPath = (userId: number, keyId: number) => `${userPath(userId)}/keys/${keyId}`;

export const listUsers = (params: UserSearch, signal?: AbortSignal): Promise<UserPage> =>
  request.get(root, { params, signal });
export const getUser = (id: number, signal?: AbortSignal): Promise<User> => request.get(userPath(id), { signal });
export const getUserDefaults = (): Promise<UserDefaults> => request.get(`${root}/defaults`);
export const createUser = (payload: CreateUserPayload): Promise<CreatedUser> =>
  runWithManagerReauth("user_create", (ticket) => request.post(root, { ...payload, approval_ticket: ticket }, noCredentialReplay));
export const resetUserPassword = (id: number, expectedCredentialRevision: number): Promise<ResetUserPasswordResult> =>
  runWithManagerReauth("user_password_reset", (ticket) => request.post(`${userPath(id)}/password/reset`, {
    expected_credential_revision: expectedCredentialRevision, approval_ticket: ticket,
  }, noCredentialReplay));
export const updateUser = (id: number, payload: UpdateUserPayload): Promise<User> =>
  request.put(userPath(id), payload);
export const changeUserRole = (id: number, role: "manager" | "user", expected: ExpectedUserSecurityRevisions): Promise<UserSecurityMutationResult> =>
  runWithManagerReauth("user_role_change", (ticket) => request.post(`${userPath(id)}/role`, {
    ...expected, role, approval_ticket: ticket,
  }, noCredentialReplay));
export const clearUserTotp = (id: number, expected: ExpectedUserSecurityRevisions): Promise<UserSecurityMutationResult> =>
  runWithManagerReauth("user_totp_clear", (ticket) => request.post(`${userPath(id)}/totp/clear`, {
    ...expected, approval_ticket: ticket,
  }, noCredentialReplay));
export const adjustUserWallet = (id: number, payload: UserWalletAdjustmentPayload): Promise<UserWalletAdjustment> =>
  request.post(`${userPath(id)}/wallet/adjustments`, payload);
export const getUserPlan = (id: number, signal?: AbortSignal): Promise<UserPlan | null> => request.get(`${userPath(id)}/plan`, { signal });
export const replaceUserPlan = (id: number, expectedRevision: number | null, plan: UserPlanPayload, initialEnabled = false): Promise<UserPlan> =>
  request.put(`${userPath(id)}/plan`, { expected_revision: expectedRevision, ...(expectedRevision === null ? { initial_enabled: initialEnabled } : {}), plan });
export const enableUserPlan = (id: number, expectedRevision: number): Promise<UserPlan> =>
  request.post(`${userPath(id)}/plan/enable`, { expected_revision: expectedRevision });
export const disableUserPlan = (id: number, expectedRevision: number): Promise<UserPlan> =>
  request.post(`${userPath(id)}/plan/disable`, { expected_revision: expectedRevision });
export const listUserKeys = (id: number, limit: number, offset: number, signal?: AbortSignal): Promise<UserKeyPage> =>
  request.get(`${userPath(id)}/keys`, { params: { limit, offset }, signal });

// Selectors span Users, while every Key read stays under its owning User.
export const listUserKeyOptions = (signal?: AbortSignal): Promise<UserKeyOption[]> =>
  collectUserKeyOptions(
    (limit, offset, requestSignal) => listUsers({ limit, offset }, requestSignal),
    listUserKeys,
    signal,
  );
export const getUserKey = (userId: number, keyId: number): Promise<UserKeyDetail> =>
  request.get(keyPath(userId, keyId));
export const getUserKeyOwner = (keyId: number): Promise<number> =>
  request.get(`${root}/keys/${keyId}/owner`);
export const issueUserKey = (id: number, payload: CreateUserKeyPayload): Promise<UserKeyIssued> =>
  runWithSecretGovernanceReauth((ticket) => request.post(`${userPath(id)}/keys`, payload, approvalRequestConfig(ticket)));
export const updateUserKey = (userId: number, keyId: number, payload: UpdateUserKeyPayload): Promise<UserKeyDetail> =>
  runWithSecretGovernanceReauth((ticket) => request.put(keyPath(userId, keyId), payload, approvalRequestConfig(ticket)));
export const rotateUserKey = (userId: number, keyId: number, revision: number): Promise<UserKeyIssued> =>
  runWithSecretGovernanceReauth((ticket) => request.post(`${keyPath(userId, keyId)}/rotate`, { expected_revision: revision }, approvalRequestConfig(ticket)));
export const setUserKeySecret = (userId: number, keyId: number, revision: number, apiKey: string): Promise<UserKeyIssued> =>
  runWithSecretGovernanceReauth((ticket) => request.post(`${keyPath(userId, keyId)}/secret`, { expected_revision: revision, api_key: apiKey }, approvalRequestConfig(ticket)));
export const revealUserKey = (userId: number, keyId: number): Promise<UserKeyIssued> =>
  runWithSecretGovernanceReauth((ticket) => request.post(`${keyPath(userId, keyId)}/reveal`, undefined, approvalRequestConfig(ticket)));
export const revokeUserKey = (userId: number, keyId: number, revision: number): Promise<void> =>
  runWithSecretGovernanceReauth((ticket) => request.post(`${keyPath(userId, keyId)}/revoke`, { expected_revision: revision }, approvalRequestConfig(ticket)));
