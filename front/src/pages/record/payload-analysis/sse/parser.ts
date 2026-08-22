import { boundedPreview, type JsonBoundedPreview } from "../json/tree.ts";

export const SSE_LINE_MAX_BYTES = 4 * 1024 * 1024;
export const SSE_RECORD_MAX_BYTES = 8 * 1024 * 1024;
export const SSE_RETAINED_BUFFER_MAX_BYTES = 16 * 1024 * 1024;
export const SSE_FRAME_MAX_COUNT = 1_000_000;
export const SSE_EVENT_ID_PREVIEW_CODE_POINTS = 256;
export const SSE_DATA_TAIL_PREVIEW_CODE_POINTS = 512;

export type SseAnalysisErrorCode =
  | "invalid-utf8"
  | "line-limit"
  | "record-limit"
  | "buffer-limit"
  | "frame-limit"
  | "feed-after-finish";

export class SseAnalysisError extends Error {
  readonly code: SseAnalysisErrorCode;

  constructor(code: SseAnalysisErrorCode, options: { cause?: unknown } = {}) {
    super(`SSE analysis failed: ${code}`, { cause: options.cause });
    this.name = "SseAnalysisError";
    this.code = code;
  }
}

export interface SseParserLimits {
  lineBytes: number;
  recordBytes: number;
  retainedBufferBytes: number;
  frames: number;
}

export interface SseLogicalRecord {
  order: number;
  rawApplicationByteRange: { start: number; end: number };
  dispatched: boolean;
  event: string | null;
  id: string | null;
  data: string;
  retry: number | null;
}

export interface SseRecordView {
  order: number;
  rawApplicationByteRange: { start: number; end: number };
  dispatched: boolean;
  event: JsonBoundedPreview | null;
  id: JsonBoundedPreview | null;
  data: JsonBoundedPreview;
  retry: number | null;
}

export interface SseEofTail {
  rawApplicationByteRange: { start: number; end: number };
  preview: JsonBoundedPreview;
}

export interface SseParserFinishResult {
  scanRange: { start: 0; end: number };
  recordsScanned: number;
  tail: SseEofTail | null;
  stopped: boolean;
}

const DEFAULT_LIMITS: SseParserLimits = {
  lineBytes: SSE_LINE_MAX_BYTES,
  recordBytes: SSE_RECORD_MAX_BYTES,
  retainedBufferBytes: SSE_RETAINED_BUFFER_MAX_BYTES,
  frames: SSE_FRAME_MAX_COUNT,
};
const textEncoder = new TextEncoder();
const fatalDecoder = () =>
  new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

function validateLimits(limits: SseParserLimits): void {
  if (
    !Number.isSafeInteger(limits.lineBytes) ||
    !Number.isSafeInteger(limits.recordBytes) ||
    !Number.isSafeInteger(limits.retainedBufferBytes) ||
    !Number.isSafeInteger(limits.frames) ||
    limits.lineBytes <= 0 ||
    limits.lineBytes > limits.recordBytes ||
    limits.recordBytes > limits.retainedBufferBytes ||
    limits.frames <= 0
  ) {
    throw new Error("invalid SSE parser limits");
  }
}

function toRecordView(record: SseLogicalRecord): SseRecordView {
  return {
    order: record.order,
    rawApplicationByteRange: { ...record.rawApplicationByteRange },
    dispatched: record.dispatched,
    event:
      record.event === null
        ? null
        : boundedPreview(record.event, SSE_EVENT_ID_PREVIEW_CODE_POINTS),
    id:
      record.id === null
        ? null
        : boundedPreview(record.id, SSE_EVENT_ID_PREVIEW_CODE_POINTS),
    data: boundedPreview(record.data, SSE_DATA_TAIL_PREVIEW_CODE_POINTS),
    retry: record.retry,
  };
}

export { toRecordView as buildSseRecordView };

export class IncrementalSseParser {
  private readonly limits: SseParserLimits;
  private lineBuffer: Uint8Array;
  private lineLength = 0;
  private bomPending: number[] = [];
  private bomResolved = false;
  private pendingCr = false;
  private processedBytes = 0;
  private currentRecordStart = 0;
  private currentRecordBytes = 0;
  private currentLogicalRecordBytes = 0;
  private recordPreview = "";
  private recordPreviewCodePoints = 0;
  private recordCodePoints = 0;
  private currentEvent: string | null = null;
  private currentId: string | null = null;
  private currentRetry: number | null = null;
  private currentDataParts: string[] = [];
  private currentDataBytes = 0;
  private currentHasData = false;
  private frameCount = 0;
  private finished = false;
  private stopped = false;

  constructor(overrides: Partial<SseParserLimits> = {}) {
    this.limits = { ...DEFAULT_LIMITS, ...overrides };
    validateLimits(this.limits);
    this.lineBuffer = new Uint8Array(Math.min(1_024, this.limits.lineBytes));
  }

  private appendRecordPreview(text: string): void {
    const codePoints = Array.from(text);
    this.recordCodePoints += codePoints.length;
    const remaining =
      SSE_DATA_TAIL_PREVIEW_CODE_POINTS - this.recordPreviewCodePoints;
    if (remaining > 0) {
      const retained = codePoints.slice(0, remaining);
      this.recordPreview += retained.join("");
      this.recordPreviewCodePoints += retained.length;
    }
  }

  private appendLineByte(byte: number): void {
    if (this.lineLength >= this.limits.lineBytes) {
      throw new SseAnalysisError("line-limit");
    }
    if (this.lineLength === this.lineBuffer.byteLength) {
      const capacity = Math.min(
        this.limits.lineBytes,
        Math.max(this.lineBuffer.byteLength * 2, 1),
      );
      const next = new Uint8Array(capacity);
      next.set(this.lineBuffer.subarray(0, this.lineLength));
      this.lineBuffer = next;
    }
    this.lineBuffer[this.lineLength] = byte;
    this.lineLength += 1;
  }

  private decodeLine(): string {
    try {
      return fatalDecoder().decode(this.lineBuffer.subarray(0, this.lineLength));
    } catch (cause: unknown) {
      throw new SseAnalysisError("invalid-utf8", { cause });
    }
  }

  private parseLine(line: string): void {
    if (line.startsWith(":")) return;
    const colon = line.indexOf(":");
    const field = colon === -1 ? line : line.slice(0, colon);
    let value = colon === -1 ? "" : line.slice(colon + 1);
    if (value.startsWith(" ")) value = value.slice(1);
    if (field === "event") {
      this.currentEvent = value;
    } else if (field === "data") {
      if (this.currentHasData) this.currentDataBytes += 1;
      this.currentHasData = true;
      this.currentDataParts.push(value);
      this.currentDataBytes += textEncoder.encode(value).byteLength;
    } else if (field === "id") {
      if (!value.includes("\0")) this.currentId = value;
    } else if (field === "retry") {
      const candidate = value.trim();
      if (/^\+?[0-9]+$/.test(candidate)) {
        const retry = Number(candidate);
        if (Number.isSafeInteger(retry) && retry <= 0xffff_ffff) {
          this.currentRetry = retry;
        }
      }
    }
  }

  private resetRecord(): void {
    this.currentRecordStart = this.processedBytes;
    this.currentRecordBytes = 0;
    this.currentLogicalRecordBytes = 0;
    this.recordPreview = "";
    this.recordPreviewCodePoints = 0;
    this.recordCodePoints = 0;
    this.currentEvent = null;
    this.currentId = null;
    this.currentRetry = null;
    this.currentDataParts = [];
    this.currentDataBytes = 0;
    this.currentHasData = false;
  }

  private finishLine(
    terminator: "\n" | "\r" | "\r\n",
    onRecord: (record: SseLogicalRecord) => boolean,
  ): boolean {
    const terminatorBytes = terminator.length;
    const nextRecordBytes =
      this.currentLogicalRecordBytes + this.lineLength + terminatorBytes;
    if (nextRecordBytes > this.limits.recordBytes) {
      throw new SseAnalysisError("record-limit");
    }
    const line = this.decodeLine();
    this.currentLogicalRecordBytes = nextRecordBytes;
    this.appendRecordPreview(line);
    this.appendRecordPreview(terminator);
    this.lineLength = 0;
    if (line.length !== 0) {
      this.parseLine(line);
      return true;
    }

    this.frameCount += 1;
    if (this.frameCount > this.limits.frames) {
      throw new SseAnalysisError("frame-limit");
    }
    const record: SseLogicalRecord = {
      order: this.frameCount,
      rawApplicationByteRange: {
        start: this.currentRecordStart,
        end: this.processedBytes,
      },
      dispatched: this.currentHasData,
      event: this.currentEvent,
      id: this.currentId,
      data: this.currentDataParts.join("\n"),
      retry: this.currentRetry,
    };
    this.resetRecord();
    if (!onRecord(record)) {
      this.stopped = true;
      return false;
    }
    return true;
  }

  private acceptRawByte(byte: number): void {
    this.processedBytes += 1;
    this.currentRecordBytes += 1;
    if (this.currentRecordBytes > this.limits.retainedBufferBytes) {
      throw new SseAnalysisError("buffer-limit");
    }
    void byte;
  }

  private processByte(
    byte: number,
    onRecord: (record: SseLogicalRecord) => boolean,
  ): boolean {
    if (this.pendingCr) {
      if (byte === 0x0a) {
        this.acceptRawByte(byte);
        this.pendingCr = false;
        return this.finishLine("\r\n", onRecord);
      }
      this.pendingCr = false;
      if (!this.finishLine("\r", onRecord)) return false;
    }
    this.acceptRawByte(byte);
    if (byte === 0x0d) {
      this.pendingCr = true;
    } else if (byte === 0x0a) {
      return this.finishLine("\n", onRecord);
    } else {
      this.appendLineByte(byte);
    }
    return true;
  }

  private resolveBom(
    eof: boolean,
    onRecord: (record: SseLogicalRecord) => boolean,
  ): boolean {
    if (this.bomResolved) return true;
    const bom = [0xef, 0xbb, 0xbf];
    const isPrefix = this.bomPending.every((byte, index) => byte === bom[index]);
    if (!eof && isPrefix && this.bomPending.length < bom.length) return true;
    this.bomResolved = true;
    if (isPrefix && this.bomPending.length === bom.length) {
      for (const byte of this.bomPending) this.acceptRawByte(byte);
      this.appendRecordPreview("\ufeff");
    } else {
      for (const byte of this.bomPending) {
        if (!this.processByte(byte, onRecord)) return false;
      }
    }
    this.bomPending = [];
    return true;
  }

  push(
    chunk: ArrayBuffer,
    onRecord: (record: SseLogicalRecord) => boolean,
  ): { stopped: boolean; scanEnd: number } {
    if (this.finished || this.stopped) {
      throw new SseAnalysisError("feed-after-finish");
    }
    if (
      this.currentRecordBytes + this.bomPending.length + chunk.byteLength >
      this.limits.retainedBufferBytes
    ) {
      throw new SseAnalysisError("buffer-limit");
    }
    for (const byte of new Uint8Array(chunk)) {
      if (!this.bomResolved) {
        this.bomPending.push(byte);
        const bom = [0xef, 0xbb, 0xbf];
        const isPrefix = this.bomPending.every(
          (entry, index) => entry === bom[index],
        );
        if (isPrefix && this.bomPending.length < bom.length) continue;
        if (!this.resolveBom(false, onRecord) || this.stopped) break;
        continue;
      }
      if (!this.processByte(byte, onRecord)) break;
    }
    return { stopped: this.stopped, scanEnd: this.processedBytes };
  }

  finish(
    onRecord: (record: SseLogicalRecord) => boolean,
  ): SseParserFinishResult {
    if (this.finished || this.stopped) {
      throw new SseAnalysisError("feed-after-finish");
    }
    this.resolveBom(true, onRecord);
    if (this.pendingCr && !this.stopped) {
      this.pendingCr = false;
      this.finishLine("\r", onRecord);
    }
    let tail: SseEofTail | null = null;
    if (!this.stopped && this.currentRecordBytes > 0) {
      if (this.lineLength > 0) {
        const line = this.decodeLine();
        this.appendRecordPreview(line);
        this.lineLength = 0;
      }
      tail = {
        rawApplicationByteRange: {
          start: this.currentRecordStart,
          end: this.processedBytes,
        },
        preview: {
          text: this.recordPreview,
          truncated:
            this.recordCodePoints > SSE_DATA_TAIL_PREVIEW_CODE_POINTS,
          originalUtf8Bytes: this.currentRecordBytes,
          originalCodePoints: this.recordCodePoints,
        },
      };
    }
    this.finished = true;
    return {
      scanRange: { start: 0, end: this.processedBytes },
      recordsScanned: this.frameCount,
      tail,
      stopped: this.stopped,
    };
  }

  snapshot(): {
    retainedInputBytes: number;
    retainedLineBytes: number;
    retainedDataBytes: number;
    recordsScanned: number;
  } {
    return {
      retainedInputBytes: this.currentRecordBytes + this.bomPending.length,
      retainedLineBytes: this.lineLength,
      retainedDataBytes: this.currentDataBytes,
      recordsScanned: this.frameCount,
    };
  }

  dispose(): void {
    this.finished = true;
    this.stopped = true;
    this.lineBuffer = new Uint8Array(0);
    this.lineLength = 0;
    this.bomPending = [];
    this.currentDataParts = [];
    this.recordPreview = "";
    this.currentEvent = null;
    this.currentId = null;
    this.currentRecordBytes = 0;
    this.currentDataBytes = 0;
  }
}
