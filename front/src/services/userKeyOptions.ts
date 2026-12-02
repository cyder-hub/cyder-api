import type { UserKeyOption, UserKeyPage, UserPage } from "./types/users";

type LoadUsers = (limit: number, offset: number, signal?: AbortSignal) => Promise<UserPage>;
type LoadKeys = (userId: number, limit: number, offset: number, signal?: AbortSignal) => Promise<UserKeyPage>;

export async function collectUserKeyOptions(
  loadUsers: LoadUsers,
  loadKeys: LoadKeys,
  signal?: AbortSignal,
): Promise<UserKeyOption[]> {
  const pageSize = 100;
  const options: UserKeyOption[] = [];
  let userOffset = 0;
  while (true) {
    signal?.throwIfAborted();
    const users = await loadUsers(pageSize, userOffset, signal);
    for (const user of users.items) {
      let keyOffset = 0;
      while (true) {
        signal?.throwIfAborted();
        const keys = await loadKeys(user.id, pageSize, keyOffset, signal);
        options.push(...keys.items.map((key) => ({
          key,
          owner: { id: user.id, username: user.username, nickname: user.nickname, is_enabled: user.is_enabled },
        })));
        keyOffset += keys.items.length;
        if (keyOffset >= keys.total) break;
        if (keys.items.length === 0) throw new Error("Incomplete User Key page");
      }
    }
    userOffset += users.items.length;
    if (userOffset >= users.total) return options;
    if (users.items.length === 0) throw new Error("Incomplete User page");
  }
}
