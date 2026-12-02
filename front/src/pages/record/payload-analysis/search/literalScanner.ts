export const SEARCH_QUERY_MAX_UTF8_BYTES = 4 * 1024;
export const SEARCH_MAX_HITS = 200;
export const SEARCH_SNIPPET_MAX_CODE_POINTS = 160;
export const SEARCH_SNIPPET_CONTEXT_CODE_POINTS = 40;

export type SearchCaseMode = "exact" | "ascii-insensitive";
export type SearchQueryErrorCode =
  | "empty-query"
  | "query-byte-limit"
  | "unpaired-surrogate";

export class SearchQueryError extends Error {
  readonly code: SearchQueryErrorCode;

  constructor(code: SearchQueryErrorCode) {
    super(`invalid literal search query: ${code}`);
    this.name = "SearchQueryError";
    this.code = code;
  }
}

export class SearchBodyUtf8Error extends Error {
  constructor(options: { cause?: unknown } = {}) {
    super("literal search body is not valid UTF-8", { cause: options.cause });
    this.name = "SearchBodyUtf8Error";
  }
}

export interface SearchSnippet {
  text: string;
  truncated: boolean;
  originalUtf8Bytes: number;
  originalCodePoints: number;
  matchStartCodePoint: number;
  matchEndCodePoint: number;
  rightContextComplete: boolean;
}

export interface LiteralSearchHit {
  occurrence: number;
  applicationByteRange: { start: number; end: number };
  line: number;
  snippet: SearchSnippet;
}

export interface LiteralSearchScannerResult {
  hits: LiteralSearchHit[];
  scanRange: { start: 0; end: number };
  hitCapReached: boolean;
}

interface CodePointEvidence {
  text: string;
  utf8Bytes: number;
  startByte: number;
  endByte: number;
  line: number;
}

interface PendingHit {
  occurrence: number;
  applicationByteRange: { start: number; end: number };
  line: number;
  preview: string[];
  previewCodePoints: number;
  originalUtf8Bytes: number;
  originalCodePoints: number;
  matchStartCodePoint: number;
  matchEndCodePoint: number;
  rightContextCodePoints: number;
}

const encoder = new TextEncoder();

export function hasUnpairedSurrogate(value: string): boolean {
  for (let index = 0; index < value.length; index += 1) {
    const unit = value.charCodeAt(index);
    if (unit >= 0xd800 && unit <= 0xdbff) {
      const next = value.charCodeAt(index + 1);
      if (!(next >= 0xdc00 && next <= 0xdfff)) return true;
      index += 1;
    } else if (unit >= 0xdc00 && unit <= 0xdfff) {
      return true;
    }
  }
  return false;
}

function foldAscii(value: string): string {
  const code = value.charCodeAt(0);
  return code >= 0x41 && code <= 0x5a
    ? String.fromCharCode(code + 0x20)
    : value;
}

export function validateSearchQuery(value: string): {
  utf8Bytes: number;
  codePoints: number;
} {
  if (hasUnpairedSurrogate(value)) {
    throw new SearchQueryError("unpaired-surrogate");
  }
  const utf8Bytes = encoder.encode(value).byteLength;
  if (utf8Bytes === 0) throw new SearchQueryError("empty-query");
  if (utf8Bytes > SEARCH_QUERY_MAX_UTF8_BYTES) {
    throw new SearchQueryError("query-byte-limit");
  }
  return { utf8Bytes, codePoints: Array.from(value).length };
}

function buildPrefixTable(pattern: readonly string[]): number[] {
  const table = Array(pattern.length).fill(0);
  let matched = 0;
  for (let index = 1; index < pattern.length; index += 1) {
    while (matched > 0 && pattern[index] !== pattern[matched]) {
      matched = table[matched - 1]!;
    }
    if (pattern[index] === pattern[matched]) matched += 1;
    table[index] = matched;
  }
  return table;
}

export class IncrementalLiteralScanner {
  private readonly decoder = new TextDecoder("utf-8", {
    fatal: true,
    ignoreBOM: true,
  });
  private readonly queryUtf8Bytes: number;
  private readonly pattern: string[];
  private readonly prefixTable: number[];
  private readonly caseMode: SearchCaseMode;
  private readonly maxHits: number;
  private readonly ring: CodePointEvidence[] = [];
  private readonly hits: PendingHit[] = [];
  private matchedCodePoints = 0;
  private processedBytes = 0;
  private receivedBytes = 0;
  private line = 1;
  private pendingCr = false;
  private finished = false;
  private hitCapReached = false;

  constructor(query: string, caseMode: SearchCaseMode, maxHits = SEARCH_MAX_HITS) {
    const validated = validateSearchQuery(query);
    if (!Number.isSafeInteger(maxHits) || maxHits <= 0 || maxHits > SEARCH_MAX_HITS) {
      throw new Error("invalid literal search hit limit");
    }
    this.queryUtf8Bytes = validated.utf8Bytes;
    this.caseMode = caseMode;
    this.pattern = Array.from(query, (codePoint) =>
      caseMode === "ascii-insensitive" ? foldAscii(codePoint) : codePoint,
    );
    this.prefixTable = buildPrefixTable(this.pattern);
    this.maxHits = maxHits;
  }

  private currentLine(codePoint: string): number {
    if (this.pendingCr) {
      if (codePoint === "\n") return this.line;
      this.line += 1;
      this.pendingCr = false;
    }
    return this.line;
  }

  private advanceLine(codePoint: string): void {
    if (codePoint === "\r") {
      this.pendingCr = true;
    } else if (codePoint === "\n") {
      this.line += 1;
      this.pendingCr = false;
    }
  }

  private appendRightContext(evidence: CodePointEvidence): void {
    for (const hit of this.hits) {
      if (hit.rightContextCodePoints >= SEARCH_SNIPPET_CONTEXT_CODE_POINTS) {
        continue;
      }
      hit.rightContextCodePoints += 1;
      hit.originalCodePoints += 1;
      hit.originalUtf8Bytes += evidence.utf8Bytes;
      if (hit.previewCodePoints < SEARCH_SNIPPET_MAX_CODE_POINTS) {
        hit.preview.push(evidence.text);
        hit.previewCodePoints += 1;
      }
    }
  }

  private createHit(): void {
    const matchStartIndex = this.ring.length - this.pattern.length;
    const beforeStart = Math.max(
      0,
      matchStartIndex - SEARCH_SNIPPET_CONTEXT_CODE_POINTS,
    );
    const evidence = this.ring.slice(beforeStart);
    const beforeCodePoints = matchStartIndex - beforeStart;
    const matchStart = this.processedBytes - this.queryUtf8Bytes;
    const preview = evidence
      .slice(0, SEARCH_SNIPPET_MAX_CODE_POINTS)
      .map((entry) => entry.text);
    this.hits.push({
      occurrence: this.hits.length + 1,
      applicationByteRange: {
        start: matchStart,
        end: this.processedBytes,
      },
      line: this.ring[matchStartIndex]!.line,
      preview,
      previewCodePoints: preview.length,
      originalUtf8Bytes: evidence.reduce(
        (total, entry) => total + entry.utf8Bytes,
        0,
      ),
      originalCodePoints: evidence.length,
      matchStartCodePoint: beforeCodePoints,
      matchEndCodePoint: beforeCodePoints + this.pattern.length,
      rightContextCodePoints: 0,
    });
    if (this.hits.length === this.maxHits) this.hitCapReached = true;
  }

  private processText(text: string): void {
    for (const codePoint of text) {
      if (this.hitCapReached) return;
      const utf8Bytes = encoder.encode(codePoint).byteLength;
      const evidence: CodePointEvidence = {
        text: codePoint,
        utf8Bytes,
        startByte: this.processedBytes,
        endByte: this.processedBytes + utf8Bytes,
        line: this.currentLine(codePoint),
      };
      this.appendRightContext(evidence);
      this.processedBytes = evidence.endByte;
      this.ring.push(evidence);
      const maxRing = this.pattern.length + SEARCH_SNIPPET_CONTEXT_CODE_POINTS;
      if (this.ring.length > maxRing) this.ring.shift();

      const candidate =
        this.caseMode === "ascii-insensitive" ? foldAscii(codePoint) : codePoint;
      while (
        this.matchedCodePoints > 0 &&
        candidate !== this.pattern[this.matchedCodePoints]
      ) {
        this.matchedCodePoints = this.prefixTable[this.matchedCodePoints - 1]!;
      }
      if (candidate === this.pattern[this.matchedCodePoints]) {
        this.matchedCodePoints += 1;
      }
      if (this.matchedCodePoints === this.pattern.length) {
        this.createHit();
        this.matchedCodePoints = this.prefixTable[this.matchedCodePoints - 1]!;
      }
      this.advanceLine(codePoint);
    }
  }

  push(chunk: ArrayBuffer): { hitCapReached: boolean } {
    if (this.finished) throw new Error("literal scanner already finished");
    this.receivedBytes += chunk.byteLength;
    try {
      this.processText(
        this.decoder.decode(new Uint8Array(chunk), { stream: true }),
      );
    } catch (cause: unknown) {
      throw new SearchBodyUtf8Error({ cause });
    }
    return { hitCapReached: this.hitCapReached };
  }

  finish(): LiteralSearchScannerResult {
    if (this.finished) throw new Error("literal scanner already finished");
    this.finished = true;
    try {
      this.processText(this.decoder.decode());
    } catch (cause: unknown) {
      throw new SearchBodyUtf8Error({ cause });
    }
    if (!this.hitCapReached && this.processedBytes !== this.receivedBytes) {
      throw new SearchBodyUtf8Error();
    }
    return this.result();
  }

  result(): LiteralSearchScannerResult {
    return {
      hits: this.hits.map((hit) => ({
        occurrence: hit.occurrence,
        applicationByteRange: { ...hit.applicationByteRange },
        line: hit.line,
        snippet: {
          text: hit.preview.join(""),
          truncated:
            hit.originalCodePoints > SEARCH_SNIPPET_MAX_CODE_POINTS,
          originalUtf8Bytes: hit.originalUtf8Bytes,
          originalCodePoints: hit.originalCodePoints,
          matchStartCodePoint: hit.matchStartCodePoint,
          matchEndCodePoint: hit.matchEndCodePoint,
          rightContextComplete:
            hit.rightContextCodePoints === SEARCH_SNIPPET_CONTEXT_CODE_POINTS ||
            this.finished,
        },
      })),
      scanRange: { start: 0, end: this.processedBytes },
      hitCapReached: this.hitCapReached,
    };
  }

  retainedCodePoints(): number {
    return (
      this.ring.length +
      this.hits.reduce((total, hit) => total + hit.previewCodePoints, 0)
    );
  }

  dispose(): void {
    this.finished = true;
    this.ring.length = 0;
    this.hits.length = 0;
    this.matchedCodePoints = 0;
  }
}
