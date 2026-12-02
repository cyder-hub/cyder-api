import type {
  DiagnosticExecutionStatus,
  ExecuteModelDiagnosticResponse,
  ModelDiagnosticCaseResult,
} from "@/services/types";

export const MODEL_DIAGNOSTIC_CONCURRENCY = 3;

export interface DiagnosticRunItem {
  id: string;
  providerId: number;
  consumerApiKeyId: number;
  executionCredential: string;
}

export interface DiagnosticRunItemState {
  id: string;
  groupId: string;
  generation: number;
  status: DiagnosticExecutionStatus;
  result: ModelDiagnosticCaseResult | null;
  error: string | null;
}

export interface DiagnosticRunSummary {
  groupId: string;
  generation: number;
  items: DiagnosticRunItemState[];
  knownCostTotals: Array<{ currency: string; amountPicos: string }>;
  unknownCostRequestCount: number;
  requestIds: string[];
}

interface QueuedItem {
  item: DiagnosticRunItem;
  groupId: string;
  generation: number;
}

interface GroupState {
  generation: number;
  remaining: number;
  resolve: (summary: DiagnosticRunSummary) => void;
}

export interface DiagnosticRunnerDependencies {
  execute: (
    item: DiagnosticRunItem,
    signal: AbortSignal,
  ) => Promise<ExecuteModelDiagnosticResponse>;
  onChange?: (state: DiagnosticRunItemState) => void;
  onConnectionError?: () => void;
}

const CONSUMER_FAILURE_CODES = new Set([
  "authentication_error",
  "api_key_disabled_error",
  "api_key_expired_error",
  "rate_limit_error",
  "concurrency_limit_error",
  "quota_exhausted_error",
  "credit_balance_exhausted",
]);
const CONSUMER_FAILURE_SYMBOLS = new Set([
  "MODEL_DIAGNOSTIC_API_KEY_UNAVAILABLE",
]);

const errorFacts = (cause: unknown) => {
  if (typeof cause !== "object" || cause === null || !("response" in cause)) {
    return { message: cause instanceof Error ? cause.message : "Diagnostic request failed" };
  }
  const response = (cause as {
    response?: { data?: { msg?: unknown; symbol?: unknown; error?: { code?: unknown } } };
  }).response;
  return {
    message: typeof response?.data?.msg === "string"
      ? response.data.msg
      : cause instanceof Error ? cause.message : "Diagnostic request failed",
    symbol: typeof response?.data?.symbol === "string" ? response.data.symbol : undefined,
    code: typeof response?.data?.error?.code === "string" ? response.data.error.code : undefined,
  };
};

export class DiagnosticRunner {
  private readonly dependencies: DiagnosticRunnerDependencies;
  private readonly queue: QueuedItem[] = [];
  private readonly active = new Map<string, { controller: AbortController; queued: QueuedItem }>();
  private readonly groups = new Map<string, GroupState>();
  private readonly generations = new Map<string, number>();
  private readonly states = new Map<string, DiagnosticRunItemState>();
  private disposed = false;

  constructor(dependencies: DiagnosticRunnerDependencies) {
    this.dependencies = dependencies;
  }

  startGroup(groupId: string, items: DiagnosticRunItem[]): Promise<DiagnosticRunSummary> {
    if (this.disposed) throw new Error("diagnostic runner is disposed");
    if (new Set(items.map((item) => item.id)).size !== items.length) {
      throw new Error("diagnostic run item ids must be unique within a group");
    }
    this.cancelGroup(groupId);
    const generation = (this.generations.get(groupId) ?? 0) + 1;
    this.generations.set(groupId, generation);
    return new Promise((resolve) => {
      this.groups.set(groupId, { generation, remaining: items.length, resolve });
      for (const item of items) {
        const queued = { item, groupId, generation };
        this.queue.push(queued);
        this.setState(queued, "PENDING", null, null);
      }
      if (items.length === 0) this.finishGroup(groupId, generation);
      this.pump();
    });
  }

  cancelGroup(groupId: string): void {
    const group = this.groups.get(groupId);
    if (!group) return;
    for (let index = this.queue.length - 1; index >= 0; index -= 1) {
      const queued = this.queue[index];
      if (queued.groupId !== groupId || queued.generation !== group.generation) continue;
      this.queue.splice(index, 1);
      this.setState(queued, "NOT_EXECUTED", null, "Cancelled before dispatch");
      this.completeOne(queued);
    }
    for (const { controller, queued } of this.active.values()) {
      if (queued.groupId !== groupId || queued.generation !== group.generation) continue;
      controller.abort();
      if (this.states.get(this.itemKey(queued))?.status === "RUNNING") {
        this.setState(queued, "INTERRUPTED", null, "Cancelled during execution");
      }
      this.completeOne(queued);
    }
  }

  cancelAll(): void {
    for (const groupId of [...this.groups.keys()]) this.cancelGroup(groupId);
  }

  dispose(): void {
    this.disposed = true;
    this.cancelAll();
  }

  snapshot(groupId: string): DiagnosticRunItemState[] {
    const generation = this.generations.get(groupId);
    if (!generation) return [];
    return [...this.states.values()]
      .filter((state) => state.groupId === groupId && state.generation === generation)
      .map((state) => ({ ...state }));
  }

  private pump(): void {
    while (!this.disposed && this.active.size < MODEL_DIAGNOSTIC_CONCURRENCY && this.queue.length) {
      const queued = this.queue.shift()!;
      if (!this.isCurrent(queued)) continue;
      const key = this.itemKey(queued);
      const controller = new AbortController();
      this.active.set(key, { controller, queued });
      this.setState(queued, "RUNNING", null, null);
      void this.dependencies.execute(queued.item, controller.signal)
        .then((response) => {
          if (!this.isCurrent(queued)) return;
          this.setState(
            queued,
            response.result.status,
            response.result,
            response.result.error ?? null,
          );
          if (response.result.failure_code && CONSUMER_FAILURE_CODES.has(response.result.failure_code)) {
            this.stopQueuedConsumer(queued.item.consumerApiKeyId);
          }
        })
        .catch((cause: unknown) => {
          if (!this.isCurrent(queued)) return;
          const facts = errorFacts(cause);
          this.setState(
            queued,
            controller.signal.aborted ? "INTERRUPTED" : "FAILED",
            null,
            facts.message,
          );
          if (!(cause && typeof cause === "object" && "response" in cause && cause.response)) {
            // The failed call is settled; stop every remaining page-session call.
            this.active.delete(key);
            this.completeOne(queued);
            this.cancelAll();
            this.dependencies.onConnectionError?.();
          } else if ((facts.symbol && CONSUMER_FAILURE_SYMBOLS.has(facts.symbol))
            || (facts.code && CONSUMER_FAILURE_CODES.has(facts.code))) {
            this.stopQueuedConsumer(queued.item.consumerApiKeyId);
          }
        })
        .finally(() => {
          this.active.delete(key);
          if (this.isCurrent(queued)) this.completeOne(queued);
          this.pump();
        });
    }
  }

  private stopQueuedConsumer(consumerApiKeyId: number): void {
    for (let index = this.queue.length - 1; index >= 0; index -= 1) {
      const queued = this.queue[index];
      if (queued.item.consumerApiKeyId !== consumerApiKeyId) continue;
      this.queue.splice(index, 1);
      if (!this.isCurrent(queued)) continue;
      this.setState(queued, "NOT_EXECUTED", null, "Consumer identity can no longer start diagnostics");
      this.completeOne(queued);
    }
  }

  private completeOne(queued: QueuedItem): void {
    const group = this.groups.get(queued.groupId);
    if (!group || group.generation !== queued.generation) return;
    group.remaining -= 1;
    if (group.remaining === 0) this.finishGroup(queued.groupId, queued.generation);
  }

  private finishGroup(groupId: string, generation: number): void {
    const group = this.groups.get(groupId);
    if (!group || group.generation !== generation) return;
    this.groups.delete(groupId);
    const items = this.snapshot(groupId);
    const totals = new Map<string, bigint>();
    let unknownCostRequestCount = 0;
    const requestIds: string[] = [];
    for (const item of items) {
      if (!item.result) {
        if (item.status === "FAILED" || item.status === "INTERRUPTED") {
          unknownCostRequestCount += 1;
        }
        continue;
      }
      unknownCostRequestCount += item.result.unknown_cost_request_count;
      requestIds.push(...item.result.request_ids);
      for (const cost of item.result.known_costs) {
        const amount = BigInt(cost.amount_picos);
        totals.set(cost.currency, (totals.get(cost.currency) ?? 0n) + amount);
      }
    }
    group.resolve({
      groupId,
      generation,
      items,
      knownCostTotals: [...totals]
        .sort(([left], [right]) => left.localeCompare(right))
        .map(([currency, amount]) => ({ currency, amountPicos: amount.toString() })),
      unknownCostRequestCount,
      requestIds,
    });
  }

  private setState(
    queued: QueuedItem,
    status: DiagnosticExecutionStatus,
    result: ModelDiagnosticCaseResult | null,
    error: string | null,
  ): void {
    const state = {
      id: queued.item.id,
      groupId: queued.groupId,
      generation: queued.generation,
      status,
      result,
      error,
    } satisfies DiagnosticRunItemState;
    this.states.set(this.itemKey(queued), state);
    this.dependencies.onChange?.({ ...state });
  }

  private isCurrent(queued: QueuedItem): boolean {
    return this.generations.get(queued.groupId) === queued.generation
      && this.groups.get(queued.groupId)?.generation === queued.generation;
  }

  private itemKey(queued: QueuedItem): string {
    return `${queued.groupId}:${queued.generation}:${queued.item.id}`;
  }
}
