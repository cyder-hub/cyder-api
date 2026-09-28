import { request } from "./http";
import type { AxiosRequestConfig } from "axios";
import { runWithSecretGovernanceReauth } from "./managerReauth";
import { collectUserKeyOptions } from "./userKeyOptions";
import type {
  CreateUserKeyPayload, CreateUserPayload, UpdateUserKeyPayload,
  UpdateUserPayload, User, UserKeyDetail, UserKeyIssued, UserKeyOption, UserKeyPage,
  UserPage, UserPlan, UserPlanPayload, UserSearch,
  UserWalletAdjustment, UserWalletAdjustmentPayload,
} from "./types/users";

const root = "/ai/manager/api/user";
// A lost response must not cause automatic authentication replay of a credential mutation.
const noCredentialReplay: AxiosRequestConfig & { _skipAuthRetry: boolean } = { _skipAuthRetry: true };
const userPath = (id: number) => `${root}/${id}`;
const keyPath = (userId: number, keyId: number) => `${userPath(userId)}/keys/${keyId}`;

export const listUsers = (params: UserSearch, signal?: AbortSignal): Promise<UserPage> =>
  request.get(root, { params, signal });
export const getUser = (id: number): Promise<User> => request.get(userPath(id));
export const createUser = (payload: CreateUserPayload): Promise<User> =>
  runWithSecretGovernanceReauth(() => request.post(root, payload, noCredentialReplay));
export const updateUser = (id: number, payload: UpdateUserPayload): Promise<User> =>
  request.put(userPath(id), payload);
export const adjustUserWallet = (id: number, payload: UserWalletAdjustmentPayload): Promise<UserWalletAdjustment> =>
  request.post(`${userPath(id)}/wallet/adjustments`, payload);
export const getUserPlan = (id: number): Promise<UserPlan | null> => request.get(`${userPath(id)}/plan`);
export const replaceUserPlan = (id: number, expectedRevision: number, plan: UserPlanPayload): Promise<UserPlan> =>
  request.put(`${userPath(id)}/plan`, { expected_revision: expectedRevision, plan });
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
  runWithSecretGovernanceReauth(() => request.post(`${userPath(id)}/keys`, payload, noCredentialReplay));
export const updateUserKey = (userId: number, keyId: number, payload: UpdateUserKeyPayload): Promise<UserKeyDetail> =>
  runWithSecretGovernanceReauth(() => request.put(keyPath(userId, keyId), payload));
export const rotateUserKey = (userId: number, keyId: number, revision: number): Promise<UserKeyIssued> =>
  runWithSecretGovernanceReauth(() => request.post(`${keyPath(userId, keyId)}/rotate`, { expected_revision: revision }, noCredentialReplay));
export const setUserKeySecret = (userId: number, keyId: number, revision: number, apiKey: string): Promise<UserKeyIssued> =>
  runWithSecretGovernanceReauth(() => request.post(`${keyPath(userId, keyId)}/secret`, { expected_revision: revision, api_key: apiKey }, noCredentialReplay));
export const revealUserKey = (userId: number, keyId: number): Promise<UserKeyIssued> =>
  runWithSecretGovernanceReauth(() => request.post(`${keyPath(userId, keyId)}/reveal`, undefined, noCredentialReplay));
export const revokeUserKey = (userId: number, keyId: number, revision: number): Promise<void> =>
  runWithSecretGovernanceReauth(() => request.post(`${keyPath(userId, keyId)}/revoke`, { expected_revision: revision }));
