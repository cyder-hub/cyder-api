import { request } from "./http";
import type {
  DefaultUserGroupPolicy,
  GroupDraft,
  GroupUserPage,
  UserGroup,
  UserGroupMembership,
  UserGroupPage,
  UserGroupState,
} from "./types/userGroups";

const GROUPS = "/api/admin/user-groups";

export function listGroupUserOptions(limit = 20, offset = 0, signal?: AbortSignal): Promise<GroupUserPage> {
  return request.get(`${GROUPS}/users`, { params: { limit, offset }, signal });
}

export function listUserGroups(limit = 25, offset = 0, signal?: AbortSignal): Promise<UserGroupPage> {
  return request.get(GROUPS, { params: { limit, offset }, signal });
}

export async function listAllUserGroups(signal?: AbortSignal): Promise<UserGroupState[]> {
  const groups: UserGroupState[] = [];
  for (let offset = 0; offset < 5_000; offset += 100) {
    const page = await listUserGroups(100, offset, signal);
    groups.push(...page.groups);
    if (groups.length >= page.total) return groups;
  }
  throw new Error("group option limit exceeded");
}

export function getUserGroup(id: number, signal?: AbortSignal): Promise<UserGroup> {
  return request.get(`${GROUPS}/${id}`, { signal });
}

export function createUserGroup(draft: GroupDraft): Promise<UserGroup> {
  return request.post(GROUPS, draft);
}

export function updateUserGroup(id: number, revision: number, draft: GroupDraft): Promise<UserGroup> {
  return request.put(`${GROUPS}/${id}`, { expected_revision: revision, ...draft });
}

export function deleteUserGroup(id: number, revision: number): Promise<UserGroupState> {
  return request.delete(`${GROUPS}/${id}`, { data: { expected_revision: revision } });
}

export function getDefaultUserGroup(signal?: AbortSignal): Promise<DefaultUserGroupPolicy> {
  return request.get(`${GROUPS}/default`, { signal });
}

export function setDefaultUserGroup(accessRevision: number, groupId: number | null): Promise<DefaultUserGroupPolicy> {
  return request.put(`${GROUPS}/default`, { expected_access_revision: accessRevision, group_id: groupId });
}

export function getUserGroupMembership(userId: number, signal?: AbortSignal): Promise<UserGroupMembership> {
  return request.get(`/api/admin/user/${userId}/groups`, { signal });
}

export function replaceUserGroupMembership(userId: number, accessRevision: number, groupIds: number[]): Promise<UserGroupMembership> {
  return request.put(`/api/admin/user/${userId}/groups`, {
    expected_access_revision: accessRevision,
    group_ids: groupIds,
  });
}
