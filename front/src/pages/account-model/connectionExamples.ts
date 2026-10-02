import type { SelfConnectionCell, SelfConnectionShapeKind } from "../../services/types/selfConnection";
import { curlTemplate, pythonTemplate, typescriptTemplate } from "./connectionExampleTemplates.ts";

export const CONNECTION_SDK_VERSIONS = {
  python: { openai: "3.23.0", anthropic: "1.11.0", "google-genai": "2.27.0" },
  typescript: { openai: "7.27.0", "@anthropic-ai/sdk": "0.131.0", "@google/genai": "2.25.0" },
} as const;
export interface ConnectionExampleMode { stream: boolean; shape: SelfConnectionShapeKind }
export interface ConnectionExampleInput { cell: SelfConnectionCell; name: string; origin: string; mode: ConnectionExampleMode }
export interface ConnectionExample { code: string; install: string; run: string; filename: string; inputFiles: string[] }
export interface ConnectionExamples { curl: ConnectionExample; python: ConnectionExample; typescript: ConnectionExample }
export interface TemplateInput {
  cell: SelfConnectionCell; name: string; root: string; url: string; stream: boolean;
  shape: SelfConnectionShapeKind; payload: Record<string, unknown>; sdkModel: string;
}

const ROOTS = { OPENAI: "/ai/openai", RESPONSES: "/ai/openai", ANTHROPIC: "/ai/anthropic", GEMINI: "/ai/gemini" } as const;
const PATHS: Record<string, [string, string | null, SelfConnectionShapeKind]> = {
  "OPENAI:CONVERSATION": ["/chat/completions", "/chat/completions", "TEXT"],
  "RESPONSES:CONVERSATION": ["/responses", "/responses", "TEXT"],
  "ANTHROPIC:CONVERSATION": ["/messages", "/messages", "TEXT"],
  "GEMINI:CONVERSATION": ["/models/{model}:generateContent", "/models/{model}:streamGenerateContent", "TEXT"],
  "OPENAI:EMBEDDING": ["/embeddings", null, "TEXT"],
  "OPENAI:RERANK": ["/rerank", null, "TEXT_DOCUMENTS"],
  "OPENAI:IMAGE_GENERATION": ["/images/generations", "/images/generations", "IMAGE_PROMPT"],
  "OPENAI:IMAGE_EDIT": ["/images/edits", "/images/edits", "LOCAL_IMAGE"],
  "GEMINI:COUNT_TOKENS": ["/models/{model}:countTokens", null, "TEXT"],
};
// The SDK rejects '..', '?' and '&' in raw model resources. Encode the entire
// name as one path component before adding the SDK-owned models/ prefix. This
// also preserves a public Provider named models or tunedModels.
function modelComponent(name: string): string {
  return encodeURIComponent(name).replace(/[.!'()*]/g, (value) => `%${value.charCodeAt(0).toString(16).toUpperCase()}`);
}

/** Pure text generation. The selected cell and shape come from connection;
 * this function does not calculate permissions, inspect Keys, or make requests. */
export function generateConnectionExamples(input: ConnectionExampleInput): ConnectionExamples {
  const { cell, name, mode } = input;
  const spec = PATHS[`${cell.protocol}:${cell.operation}`];
  if (!spec || cell.root_path !== ROOTS[cell.protocol] || cell.path !== spec[0]
      || (cell.stream_path !== null && cell.stream_path !== spec[1])
      || cell.sdk_api_version !== (cell.protocol === "GEMINI" ? "v1beta" : "v1")) {
    throw new TypeError("Unsupported connection route contract");
  }
  if (!name || /[\u0000-\u001f\u007f-\u009f]/.test(name) || new TextEncoder().encode(name).length > 2048) throw new TypeError("Invalid public name");
  const origin = new URL(input.origin);
  if (!["http:", "https:"].includes(origin.protocol) || origin.username || origin.password
      || origin.pathname !== "/" || origin.search || origin.hash) throw new TypeError("Invalid gateway origin");
  const shape = cell.shapes.find((value) => value.kind === mode.shape);
  const nativeImage = cell.protocol === "GEMINI" && cell.operation === "CONVERSATION" && mode.shape === "GEMINI_IMAGE";
  if (!shape || (mode.shape !== spec[2] && !nativeImage)
      || (mode.stream ? !cell.stream || !shape.stream || !cell.stream_path : !cell.non_stream || !shape.non_stream)) {
    throw new TypeError("Unavailable connection mode or shape");
  }
  let payload: Record<string, unknown>;
  if (cell.protocol === "GEMINI") {
    payload = { contents: [{ role: "user", parts: [{ text: nativeImage ? "Draw a small black square on a white background." : "Say hello in one short sentence." }] }] };
    if (cell.operation === "CONVERSATION") payload.generationConfig = { responseModalities: nativeImage ? ["TEXT", "IMAGE"] : ["TEXT"] };
  } else if (cell.operation === "EMBEDDING") {
    payload = { model: name, input: ["A short text to embed."] };
  } else if (cell.operation === "RERANK") {
    payload = { model: name, query: "Which animal can fly?", documents: ["Birds can fly.", "Fish live in water."], top_n: 2 };
  } else if (cell.operation === "IMAGE_GENERATION" || cell.operation === "IMAGE_EDIT") {
    payload = { model: name, prompt: cell.operation === "IMAGE_EDIT" ? "Add a thin black border." : "Draw a small black square on a white background.", n: 1 };
    if (mode.stream) payload.stream = true;
  } else if (cell.protocol === "RESPONSES") {
    payload = { model: name, input: "Say hello in one short sentence." };
    if (mode.stream) payload.stream = true;
  } else {
    payload = { model: name, messages: [{ role: "user", content: "Say hello in one short sentence." }] };
    if (cell.protocol === "ANTHROPIC") payload.max_tokens = 256;
    if (mode.stream) payload.stream = true;
  }
  const component = modelComponent(name);
  const suffix = (mode.stream ? cell.stream_path! : cell.path).replace("{model}", component);
  const root = origin.origin + cell.root_path;
  const template: TemplateInput = { cell, name, root, url: root + suffix + (mode.stream && cell.protocol === "GEMINI" ? "?alt=sse" : ""), stream: mode.stream, shape: mode.shape, payload, sdkModel: "models/" + component };
  const inputFiles = cell.operation === "IMAGE_EDIT" ? ["input.png"] : [];
  const sdk = cell.protocol === "ANTHROPIC" ? "anthropic" : cell.protocol === "GEMINI" ? "google-genai" : "openai";
  const tsSdk = sdk === "anthropic" ? "@anthropic-ai/sdk" : sdk === "google-genai" ? "@google/genai" : "openai";
  const rerank = cell.operation === "RERANK";
  return {
    curl: { code: curlTemplate(template), install: "", run: "sh example.sh", filename: "example.sh", inputFiles: [...inputFiles] },
    python: { code: pythonTemplate(template), install: rerank ? "" : `python3 -m pip install ${sdk}==${CONNECTION_SDK_VERSIONS.python[sdk]}`, run: "python3 example.py", filename: "example.py", inputFiles: [...inputFiles] },
    typescript: { code: typescriptTemplate(template), install: (rerank ? "" : `npm install ${tsSdk}@${CONNECTION_SDK_VERSIONS.typescript[tsSdk]}\n`) + "npm install --save-dev typescript@6.0.2 @types/node@24.10.0", run: "npx tsc example.mts --target es2022 --module nodenext --moduleResolution nodenext --strict --skipLibCheck --types node --outDir dist\nnode dist/example.mjs", filename: "example.mts", inputFiles: [...inputFiles] },
  };
}
