import { request } from "./http";
import type { UserKeyPolicy } from "./types/userGroups";

const POLICY = "/api/admin/user-key-policy";

export function getUserKeyPolicy(signal?: AbortSignal): Promise<UserKeyPolicy> {
  return request.get(POLICY, { signal });
}

export function updateUserKeyPolicy(revision: number, maxKeysPerUser: number): Promise<UserKeyPolicy> {
  return request.put(POLICY, {
    expected_revision: revision,
    max_keys_per_user: maxKeysPerUser,
  });
}
