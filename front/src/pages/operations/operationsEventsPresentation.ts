import type { AccountSubject } from "../../services/accountScope.ts";
import { mayPerformUserOperation } from "../../router/management-permissions.ts";
import { RouteName } from "../../router/route-names.ts";
import type { OperationsDelivery, OperationsEvent, OperationsScope } from "../../services/types/operations.ts";
type Translate = (key: string) => string;
export function operationsScopeLabel(scope: OperationsScope, t: Translate, providers: Record<string, string> = {}): string {
  switch (scope.type) {
    case "SERVICE": return [providers[scope.provider_id] ?? t("operationsEvents.savedProvider"), t(`operationsSettings.apiLabels.${scope.channel_api}`), t(`operationsSettings.operations.${scope.operation}`), t(`operationsSettings.modes.${scope.response_mode}`)].join(" · ");
    case "CREDENTIAL": return t("operationsEvents.savedCredential");
    case "OWNER": return t(`operationsSettings.owners.${scope.owner}`);
    case "COST_GAP": return t(`operationsSettings.costGaps.${scope.category}`);
  }
}
export function operationsEventMilestones(event: OperationsEvent): Array<{ kind: "occurred" | "lastSeen" | "recovered" | "closed"; at: number }> {
  const milestones: Array<{ kind: "occurred" | "lastSeen" | "recovered" | "closed"; at: number }> = [{ kind: "occurred", at: event.occurred_at_ms }, { kind: "lastSeen", at: event.last_seen_ms }];
  if (event.terminal_at_ms !== null) milestones.push({ kind: event.lifecycle === "RECOVERED" ? "recovered" : "closed", at: event.terminal_at_ms });
  return milestones;
}
export function operationsDeliveryMeaning(delivery: OperationsDelivery): "relayAccepted" | "webhookAccepted" | "possiblyDuplicate" | "notQueued" | "pending" | "failed" {
  if (!delivery.admission.queued) return "notQueued";
  if (delivery.last_outcome === "UNKNOWN" || delivery.attempts.some(a => a.result?.outcome === "UNKNOWN")) return "possiblyDuplicate";
  if (delivery.state === "ACCEPTED") return delivery.channel === "SMTP" ? "relayAccepted" : "webhookAccepted";
  return ["FAILED", "EXPIRED", "CANCELLED", "SUPERSEDED"].includes(delivery.state ?? "") ? "failed" : "pending";
}
export function operationsEvidenceLocation(requestId: string, subject: AccountSubject | null) {
  return mayPerformUserOperation(subject, "OPERATIONS_READ") && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(requestId)
    ? { name: RouteName.Record, query: { request_id: requestId, record_tab: "overview" } } : null;
}
