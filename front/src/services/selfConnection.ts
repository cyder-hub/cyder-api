import { request } from "./http";
import type { SelfModelConnection } from "./types/selfConnection";

export function getSelfModelConnection(name: string, signal?: AbortSignal): Promise<SelfModelConnection> {
  return request.get("/api/me/models/connection", { params: { name }, signal });
}
