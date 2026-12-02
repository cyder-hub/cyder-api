export type PayloadAnalysisUnsupportedReason =
  | "module-worker-unavailable"
  | "fetch-stream-unavailable"
  | "abort-controller-unavailable"
  | "fatal-text-decoder-unavailable"
  | "transferable-array-buffer-unavailable";

export type PayloadAnalysisCapabilityResult =
  | { supported: true }
  | {
      supported: false;
      reason: PayloadAnalysisUnsupportedReason;
    };

interface PayloadAnalysisCapabilityEnvironment {
  Worker?: unknown;
  fetch?: unknown;
  Response?: { prototype?: object };
  ReadableStream?: unknown;
  AbortController?: unknown;
  TextDecoder?: new (
    label?: string,
    options?: TextDecoderOptions,
  ) => TextDecoder;
  structuredClone?: (
    value: unknown,
    options?: StructuredSerializeOptions,
  ) => unknown;
}

export function detectPayloadAnalysisCapabilities(
  environment: PayloadAnalysisCapabilityEnvironment = globalThis,
): PayloadAnalysisCapabilityResult {
  if (typeof environment.Worker !== "function") {
    return { supported: false, reason: "module-worker-unavailable" };
  }
  if (
    typeof environment.fetch !== "function" ||
    typeof environment.ReadableStream !== "function" ||
    !environment.Response?.prototype ||
    !("body" in environment.Response.prototype)
  ) {
    return { supported: false, reason: "fetch-stream-unavailable" };
  }
  if (typeof environment.AbortController !== "function") {
    return { supported: false, reason: "abort-controller-unavailable" };
  }
  if (typeof environment.TextDecoder !== "function") {
    return { supported: false, reason: "fatal-text-decoder-unavailable" };
  }
  try {
    new environment.TextDecoder("utf-8", { fatal: true }).decode(
      new Uint8Array([0xff]),
    );
    return { supported: false, reason: "fatal-text-decoder-unavailable" };
  } catch {
    // Fatal decoding is supported only when invalid UTF-8 throws.
  }
  if (typeof environment.structuredClone !== "function") {
    return {
      supported: false,
      reason: "transferable-array-buffer-unavailable",
    };
  }
  try {
    const probe = new ArrayBuffer(1);
    environment.structuredClone(probe, { transfer: [probe] });
    if (probe.byteLength !== 0) {
      return {
        supported: false,
        reason: "transferable-array-buffer-unavailable",
      };
    }
  } catch {
    return {
      supported: false,
      reason: "transferable-array-buffer-unavailable",
    };
  }
  return { supported: true };
}
