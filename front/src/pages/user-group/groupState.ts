import type { GroupDraft, GroupRule, UserGroup } from "@/services/types/userGroups";

export function emptyGroupDraft(): GroupDraft {
  return { name: "", description: null, default_action: "DENY", is_enabled: true, rules: [] };
}

export function draftFromGroup(group: UserGroup): GroupDraft {
  return {
    name: group.state.name,
    description: group.state.description,
    default_action: group.state.default_action,
    is_enabled: group.state.is_enabled,
    rules: group.rules.map((rule) => ({ effect: rule.effect, target: { ...rule.target } })),
  };
}

export function normalizedGroupDraft(draft: GroupDraft): GroupDraft | null {
  const name = draft.name.trim();
  if (!name || name.length > 120) return null;
  const rules = draft.rules.map((rule) => ({
    effect: rule.effect,
    target: { ...rule.target },
  }));
  const identities = new Set<string>();
  for (const rule of rules) {
    if (!Number.isSafeInteger(rule.target.target_id) || rule.target.target_id <= 0) return null;
    const identity = `${rule.effect}:${rule.target.target_kind}:${rule.target.target_id}`;
    if (identities.has(identity)) return null;
    identities.add(identity);
  }
  return {
    name,
    description: draft.description?.trim() || null,
    default_action: draft.default_action,
    is_enabled: draft.is_enabled,
    rules,
  };
}

export function addGroupRule(draft: GroupDraft, rule: GroupRule): boolean {
  if (draft.rules.some((item) => item.effect === rule.effect &&
    item.target.target_kind === rule.target.target_kind &&
    item.target.target_id === rule.target.target_id)) return false;
  draft.rules.push(rule);
  return true;
}

export function selectedGroupIds(current: readonly number[], id: number, selected: boolean): number[] {
  const ids = new Set(current);
  if (selected) ids.add(id);
  else ids.delete(id);
  return [...ids].sort((a, b) => a - b);
}

export function parseKeyLimit(input: string): number | null {
  if (!/^[1-9]\d*$/.test(input.trim())) return null;
  const value = Number(input.trim());
  return Number.isSafeInteger(value) && value <= 2_147_483_647 ? value : null;
}

export function isRevisionConflict(error: unknown): boolean {
  if (!error || typeof error !== "object" || !("response" in error)) return false;
  const response = error.response;
  return !!response && typeof response === "object" && "status" in response && response.status === 409;
}
