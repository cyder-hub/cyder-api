export const PAYLOAD_ANALYSIS_MAX_CHUNK_BYTES = 64 * 1024;
export const PAYLOAD_ANALYSIS_MAX_APPLICATION_BYTES = 512 * 1024 * 1024;
export const PAYLOAD_ANALYSIS_DEADLINE_MS = 120 * 1000;

export type PayloadAnalysisBudgetStopReason = "deadline" | "byte-cap";

export interface PayloadAnalysisBudgetSnapshot {
  startedAtMonotonicMs: number;
  deadlineAtMonotonicMs: number;
  applicationBytes: number;
  maxApplicationBytes: number;
}

export class PayloadAnalysisBudget {
  readonly startedAtMonotonicMs: number;
  readonly deadlineAtMonotonicMs: number;
  readonly maxApplicationBytes: number;
  private applicationBytes = 0;

  constructor(
    startedAtMonotonicMs: number,
    maxApplicationBytes = PAYLOAD_ANALYSIS_MAX_APPLICATION_BYTES,
    deadlineMs = PAYLOAD_ANALYSIS_DEADLINE_MS,
  ) {
    if (
      !Number.isFinite(startedAtMonotonicMs) ||
      !Number.isSafeInteger(maxApplicationBytes) ||
      maxApplicationBytes < 0 ||
      !Number.isFinite(deadlineMs) ||
      deadlineMs < 0
    ) {
      throw new Error("invalid Payload analysis budget");
    }
    this.startedAtMonotonicMs = startedAtMonotonicMs;
    this.deadlineAtMonotonicMs = startedAtMonotonicMs + deadlineMs;
    this.maxApplicationBytes = maxApplicationBytes;
  }

  stopReason(nowMonotonicMs: number): PayloadAnalysisBudgetStopReason | null {
    if (nowMonotonicMs >= this.deadlineAtMonotonicMs) return "deadline";
    if (this.applicationBytes >= this.maxApplicationBytes) return "byte-cap";
    return null;
  }

  reserve(
    applicationBytes: number,
    nowMonotonicMs: number,
  ): PayloadAnalysisBudgetStopReason | null {
    if (!Number.isSafeInteger(applicationBytes) || applicationBytes < 0) {
      throw new Error("invalid Payload analysis application byte count");
    }
    if (nowMonotonicMs >= this.deadlineAtMonotonicMs) return "deadline";
    if (
      applicationBytes >
      this.maxApplicationBytes - this.applicationBytes
    ) {
      return "byte-cap";
    }
    this.applicationBytes += applicationBytes;
    return null;
  }

  remainingDeadlineMs(nowMonotonicMs: number): number {
    return Math.max(0, this.deadlineAtMonotonicMs - nowMonotonicMs);
  }

  snapshot(): PayloadAnalysisBudgetSnapshot {
    return {
      startedAtMonotonicMs: this.startedAtMonotonicMs,
      deadlineAtMonotonicMs: this.deadlineAtMonotonicMs,
      applicationBytes: this.applicationBytes,
      maxApplicationBytes: this.maxApplicationBytes,
    };
  }
}
