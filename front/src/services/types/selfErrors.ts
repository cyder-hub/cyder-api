/** Closed codes only. Provider text and console messages are never UI inputs. */
export type SelfErrorCategory = "CREDENTIAL" | "ACCESS" | "LIMIT" | "BALANCE" | "REQUEST"
  | "UPSTREAM_TIMEOUT" | "UPSTREAM_LIMIT" | "UPSTREAM" | "GATEWAY" | "CANCELLED";
export type SelfErrorAction = "CHECK_KEYS" | "VIEW_MODELS" | "VIEW_CREDIT"
  | "CHECK_REQUEST" | "WAIT_AND_RETRY" | "CONTACT_ADMIN";
export interface SelfRecordError {
  category: SelfErrorCategory;
  description: string;
  actions: SelfErrorAction[];
}
export type SelfQueryReason = "CREDENTIAL" | "ACCESS" | "INVALID" | "NOT_FOUND"
  | "BUSY" | "TIMEOUT" | "UNAVAILABLE";
export interface SelfQueryError { reason: SelfQueryReason; actions: SelfErrorAction[] }
