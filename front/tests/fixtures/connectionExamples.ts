import type { SelfConnectionCell } from "../../src/services/types/selfConnection";
import type { ConnectionExampleInput } from "../../src/pages/account-model/connectionExamples";

export function connectionCells(): SelfConnectionCell[] {
  const specs = [
    ["OPENAI", "CONVERSATION", "/ai/openai", "/chat/completions", "TEXT", true],
    ["RESPONSES", "CONVERSATION", "/ai/openai", "/responses", "TEXT", true],
    ["ANTHROPIC", "CONVERSATION", "/ai/anthropic", "/messages", "TEXT", true],
    ["GEMINI", "CONVERSATION", "/ai/gemini", "/models/{model}:generateContent", "TEXT", true],
    ["OPENAI", "EMBEDDING", "/ai/openai", "/embeddings", "TEXT", false],
    ["OPENAI", "RERANK", "/ai/openai", "/rerank", "TEXT_DOCUMENTS", false],
    ["OPENAI", "IMAGE_GENERATION", "/ai/openai", "/images/generations", "IMAGE_PROMPT", true],
    ["OPENAI", "IMAGE_EDIT", "/ai/openai", "/images/edits", "LOCAL_IMAGE", true],
    ["GEMINI", "COUNT_TOKENS", "/ai/gemini", "/models/{model}:countTokens", "TEXT", false],
  ] as const;
  return specs.map(([protocol, operation, root_path, path, kind, stream]) => ({ protocol, operation, root_path, path,
    stream_path: stream ? protocol === "GEMINI" ? "/models/{model}:streamGenerateContent" : path : null,
    sdk_api_version: protocol === "GEMINI" ? "v1beta" : "v1", non_stream: true, stream,
    shapes: [{ kind, non_stream: true, stream }, ...(protocol === "GEMINI" && operation === "CONVERSATION" ? [{ kind: "GEMINI_IMAGE" as const, non_stream: true, stream: true }] : [])],
    body_planning_required: true, image_resource_limits: operation === "IMAGE_GENERATION" || operation === "IMAGE_EDIT" || protocol === "GEMINI" && operation === "CONVERSATION",
  }));
}
export function connectionCases(name = "provider/org/model", origin = "http://127.0.0.1:32300"): ConnectionExampleInput[] {
  return connectionCells().flatMap((cell) => cell.shapes.flatMap((shape) => [false, true]
    .filter((stream) => stream ? shape.stream : shape.non_stream)
    .map((stream) => ({ cell, name, origin, mode: { stream, shape: shape.kind } }))));
}
