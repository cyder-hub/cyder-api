import {
  IncrementalJsonTokenizer,
  JsonTokenizationError,
  type JsonToken,
} from "./tokenizer.ts";

export const JSON_SINGLE_INPUT_MAX_BYTES = 8 * 1024 * 1024;
export const JSON_PAIR_INPUT_MAX_BYTES = 16 * 1024 * 1024;
export const JSON_MAX_NODES_PER_INPUT = 100_000;
export const JSON_MAX_DEPTH = 128;
export const JSON_INLINE_TEXT_MAX_BYTES = 2 * 1024 * 1024;
export const JSON_PATH_PREVIEW_CODE_POINTS = 1_024;
export const JSON_SCALAR_PREVIEW_CODE_POINTS = 256;

export type JsonAnalysisErrorCode =
  | "invalid-utf8"
  | "invalid-grammar"
  | "duplicate-key"
  | "byte-limit"
  | "pair-byte-limit"
  | "node-limit"
  | "depth-limit";

export interface JsonBoundedPreview {
  text: string;
  truncated: boolean;
  originalUtf8Bytes: number;
  originalCodePoints: number;
}

export class JsonAnalysisError extends Error {
  readonly code: JsonAnalysisErrorCode;
  readonly path: JsonBoundedPreview | null;

  constructor(
    code: JsonAnalysisErrorCode,
    options: { cause?: unknown; path?: readonly (string | number)[] } = {},
  ) {
    super(`JSON analysis failed: ${code}`, { cause: options.cause });
    this.name = "JsonAnalysisError";
    this.code = code;
    this.path = options.path
      ? boundedPreview(
          jsonPointer(options.path),
          JSON_PATH_PREVIEW_CODE_POINTS,
        )
      : null;
  }
}

interface JsonEvidenceNodeBase {
  id: number;
  depth: number;
}

export type JsonEvidenceNode =
  | (JsonEvidenceNodeBase & { type: "null" })
  | (JsonEvidenceNodeBase & { type: "boolean"; value: boolean })
  | (JsonEvidenceNodeBase & { type: "number"; lexeme: string })
  | (JsonEvidenceNodeBase & { type: "string"; value: string })
  | (JsonEvidenceNodeBase & {
      type: "array";
      items: JsonEvidenceNode[];
    })
  | (JsonEvidenceNodeBase & {
      type: "object";
      members: Map<string, JsonEvidenceNode>;
    });

type ObjectFrameState =
  | "key-or-end"
  | "key"
  | "colon"
  | "value"
  | "comma-or-end";
type ArrayFrameState = "value-or-end" | "value" | "comma-or-end";

interface ObjectFrame {
  type: "object";
  node: Extract<JsonEvidenceNode, { type: "object" }>;
  path: (string | number)[];
  state: ObjectFrameState;
  currentKey: string | null;
}

interface ArrayFrame {
  type: "array";
  node: Extract<JsonEvidenceNode, { type: "array" }>;
  path: (string | number)[];
  state: ArrayFrameState;
}

type ParserFrame = ObjectFrame | ArrayFrame;

export interface JsonEvidenceTree {
  root: JsonEvidenceNode;
  nodes: JsonEvidenceNode[];
  sourceBytes: number;
  sourceCodePoints: number;
  maxDepth: number;
}

export interface JsonInspectNode {
  id: number;
  type: JsonEvidenceNode["type"];
  depth: number;
  path: JsonBoundedPreview;
  scalar: JsonBoundedPreview | null;
  childIds: number[];
}

export interface JsonInspectResult {
  kind: "json-inspect";
  sourceBytes: number;
  sourceCodePoints: number;
  totalNodes: number;
  maxDepth: number;
  rootNodeId: number;
  canonicalText: string | null;
  canonicalTextUtf8Bytes: number | null;
  nodes: JsonInspectNode[];
}

const textEncoder = new TextEncoder();

function codePointCount(value: string): number {
  return Array.from(value).length;
}

export function boundedPreview(
  value: string,
  maxCodePoints: number,
): JsonBoundedPreview {
  const codePoints = Array.from(value);
  return {
    text:
      codePoints.length > maxCodePoints
        ? codePoints.slice(0, maxCodePoints).join("")
        : value,
    truncated: codePoints.length > maxCodePoints,
    originalUtf8Bytes: textEncoder.encode(value).byteLength,
    originalCodePoints: codePoints.length,
  };
}

export function escapeJsonPointerSegment(value: string): string {
  return value.replaceAll("~", "~0").replaceAll("/", "~1");
}

export function jsonPointer(path: readonly (string | number)[]): string {
  return path.length === 0
    ? ""
    : `/${path
        .map((segment) =>
          typeof segment === "number"
            ? String(segment)
            : escapeJsonPointerSegment(segment),
        )
        .join("/")}`;
}

class JsonEvidenceParser {
  private readonly nodes: JsonEvidenceNode[] = [];
  private readonly stack: ParserFrame[] = [];
  private root: JsonEvidenceNode | null = null;
  private maxDepth = 0;

  get nodeCount(): number {
    return this.nodes.length;
  }

  private currentValuePath(): (string | number)[] {
    const frame = this.stack.at(-1);
    if (!frame) return [];
    if (frame.type === "array") {
      return [...frame.path, frame.node.items.length];
    }
    if (frame.currentKey === null) {
      throw new JsonAnalysisError("invalid-grammar", { path: frame.path });
    }
    return [...frame.path, frame.currentKey];
  }

  private createNode(
    type: JsonEvidenceNode["type"],
    path: readonly (string | number)[],
    value?: boolean | string,
  ): JsonEvidenceNode {
    if (path.length > JSON_MAX_DEPTH) {
      throw new JsonAnalysisError("depth-limit", { path });
    }
    if (this.nodes.length >= JSON_MAX_NODES_PER_INPUT) {
      throw new JsonAnalysisError("node-limit", { path });
    }
    const base = { id: this.nodes.length, depth: path.length };
    let node: JsonEvidenceNode;
    if (type === "object") node = { ...base, type, members: new Map() };
    else if (type === "array") node = { ...base, type, items: [] };
    else if (type === "boolean") node = { ...base, type, value: value as boolean };
    else if (type === "number") node = { ...base, type, lexeme: value as string };
    else if (type === "string") node = { ...base, type, value: value as string };
    else node = { ...base, type };
    this.nodes.push(node);
    this.maxDepth = Math.max(this.maxDepth, path.length);
    return node;
  }

  private attach(node: JsonEvidenceNode): void {
    const frame = this.stack.at(-1);
    if (!frame) {
      if (this.root) throw new JsonAnalysisError("invalid-grammar");
      this.root = node;
      return;
    }
    if (frame.type === "array") {
      if (frame.state !== "value" && frame.state !== "value-or-end") {
        throw new JsonAnalysisError("invalid-grammar", { path: frame.path });
      }
      frame.node.items.push(node);
      frame.state = "comma-or-end";
      return;
    }
    if (frame.state !== "value" || frame.currentKey === null) {
      throw new JsonAnalysisError("invalid-grammar", { path: frame.path });
    }
    frame.node.members.set(frame.currentKey, node);
    frame.currentKey = null;
    frame.state = "comma-or-end";
  }

  private acceptValue(token: JsonToken): void {
    const path = this.currentValuePath();
    if (token.type === "left-brace") {
      const node = this.createNode("object", path) as Extract<
        JsonEvidenceNode,
        { type: "object" }
      >;
      this.attach(node);
      this.stack.push({
        type: "object",
        node,
        path,
        state: "key-or-end",
        currentKey: null,
      });
      return;
    }
    if (token.type === "left-bracket") {
      const node = this.createNode("array", path) as Extract<
        JsonEvidenceNode,
        { type: "array" }
      >;
      this.attach(node);
      this.stack.push({
        type: "array",
        node,
        path,
        state: "value-or-end",
      });
      return;
    }
    if (token.type === "string") {
      this.attach(this.createNode("string", path, token.value));
      return;
    }
    if (token.type === "number") {
      this.attach(this.createNode("number", path, token.lexeme));
      return;
    }
    if (token.type === "boolean") {
      this.attach(this.createNode("boolean", path, token.value));
      return;
    }
    if (token.type === "null") {
      this.attach(this.createNode("null", path));
      return;
    }
    throw new JsonAnalysisError("invalid-grammar", { path });
  }

  accept(token: JsonToken): void {
    const frame = this.stack.at(-1);
    if (!frame) {
      if (this.root) throw new JsonAnalysisError("invalid-grammar");
      this.acceptValue(token);
      return;
    }
    if (token.type === "right-brace") {
      if (
        frame.type !== "object" ||
        (frame.state !== "key-or-end" && frame.state !== "comma-or-end")
      ) {
        throw new JsonAnalysisError("invalid-grammar", { path: frame.path });
      }
      this.stack.pop();
      return;
    }
    if (token.type === "right-bracket") {
      if (
        frame.type !== "array" ||
        (frame.state !== "value-or-end" && frame.state !== "comma-or-end")
      ) {
        throw new JsonAnalysisError("invalid-grammar", { path: frame.path });
      }
      this.stack.pop();
      return;
    }
    if (frame.type === "object") {
      if (frame.state === "key-or-end" || frame.state === "key") {
        if (token.type !== "string") {
          throw new JsonAnalysisError("invalid-grammar", { path: frame.path });
        }
        const keyPath = [...frame.path, token.value];
        if (frame.node.members.has(token.value)) {
          throw new JsonAnalysisError("duplicate-key", { path: keyPath });
        }
        frame.currentKey = token.value;
        frame.state = "colon";
        return;
      }
      if (frame.state === "colon") {
        if (token.type !== "colon") {
          throw new JsonAnalysisError("invalid-grammar", { path: frame.path });
        }
        frame.state = "value";
        return;
      }
      if (frame.state === "comma-or-end") {
        if (token.type !== "comma") {
          throw new JsonAnalysisError("invalid-grammar", { path: frame.path });
        }
        frame.state = "key";
        return;
      }
      this.acceptValue(token);
      return;
    }
    if (frame.state === "comma-or-end") {
      if (token.type !== "comma") {
        throw new JsonAnalysisError("invalid-grammar", { path: frame.path });
      }
      frame.state = "value";
      return;
    }
    this.acceptValue(token);
  }

  finish(sourceBytes: number, sourceCodePoints: number): JsonEvidenceTree {
    if (!this.root || this.stack.length !== 0) {
      throw new JsonAnalysisError("invalid-grammar", {
        path: this.stack.at(-1)?.path,
      });
    }
    return {
      root: this.root,
      nodes: this.nodes,
      sourceBytes,
      sourceCodePoints,
      maxDepth: this.maxDepth,
    };
  }
}

export class IncrementalJsonTreeBuilder {
  private readonly parser = new JsonEvidenceParser();
  private readonly tokenizer = new IncrementalJsonTokenizer((token) =>
    this.parser.accept(token),
  );
  private readonly decoder = new TextDecoder("utf-8", { fatal: true });
  private sourceBytes = 0;
  private sourceCodePoints = 0;
  private finished = false;

  get retainedNodeCount(): number {
    return this.parser.nodeCount;
  }

  push(chunk: ArrayBuffer): void {
    if (this.finished) throw new JsonAnalysisError("invalid-grammar");
    if (this.sourceBytes + chunk.byteLength > JSON_SINGLE_INPUT_MAX_BYTES) {
      throw new JsonAnalysisError("byte-limit");
    }
    this.sourceBytes += chunk.byteLength;
    let text: string;
    try {
      text = this.decoder.decode(new Uint8Array(chunk), { stream: true });
    } catch (cause: unknown) {
      throw new JsonAnalysisError("invalid-utf8", { cause });
    }
    this.sourceCodePoints += codePointCount(text);
    try {
      this.tokenizer.push(text);
    } catch (cause: unknown) {
      if (cause instanceof JsonAnalysisError) throw cause;
      if (cause instanceof JsonTokenizationError) {
        throw new JsonAnalysisError("invalid-grammar", { cause });
      }
      throw cause;
    }
  }

  finish(): JsonEvidenceTree {
    if (this.finished) throw new JsonAnalysisError("invalid-grammar");
    this.finished = true;
    let tail: string;
    try {
      tail = this.decoder.decode();
    } catch (cause: unknown) {
      throw new JsonAnalysisError("invalid-utf8", { cause });
    }
    this.sourceCodePoints += codePointCount(tail);
    try {
      this.tokenizer.push(tail);
      this.tokenizer.finish();
    } catch (cause: unknown) {
      if (cause instanceof JsonAnalysisError) throw cause;
      if (cause instanceof JsonTokenizationError) {
        throw new JsonAnalysisError("invalid-grammar", { cause });
      }
      throw cause;
    }
    return this.parser.finish(this.sourceBytes, this.sourceCodePoints);
  }
}

function scalarPreview(node: JsonEvidenceNode): JsonBoundedPreview | null {
  if (node.type === "string") {
    return boundedPreview(node.value, JSON_SCALAR_PREVIEW_CODE_POINTS);
  }
  if (node.type === "number") {
    return boundedPreview(node.lexeme, JSON_SCALAR_PREVIEW_CODE_POINTS);
  }
  if (node.type === "boolean") {
    return boundedPreview(String(node.value), JSON_SCALAR_PREVIEW_CODE_POINTS);
  }
  if (node.type === "null") {
    return boundedPreview("null", JSON_SCALAR_PREVIEW_CODE_POINTS);
  }
  return null;
}

function canonicalJson(node: JsonEvidenceNode): string {
  if (node.type === "null") return "null";
  if (node.type === "boolean") return node.value ? "true" : "false";
  if (node.type === "number") return node.lexeme;
  if (node.type === "string") return JSON.stringify(node.value);
  if (node.type === "array") {
    return `[${node.items.map(canonicalJson).join(",")}]`;
  }
  return `{${[...node.members.entries()]
    .map(([key, value]) => `${JSON.stringify(key)}:${canonicalJson(value)}`)
    .join(",")}}`;
}

export function buildJsonInspectResult(tree: JsonEvidenceTree): JsonInspectResult {
  const nodes: JsonInspectNode[] = [];
  const pending: Array<{
    node: JsonEvidenceNode;
    path: (string | number)[];
  }> = [{ node: tree.root, path: [] }];
  while (pending.length > 0) {
    const current = pending.pop()!;
    const children: Array<{
      node: JsonEvidenceNode;
      path: (string | number)[];
    }> = [];
    if (current.node.type === "array") {
      current.node.items.forEach((node, index) =>
        children.push({ node, path: [...current.path, index] }),
      );
    } else if (current.node.type === "object") {
      for (const [key, node] of current.node.members) {
        children.push({ node, path: [...current.path, key] });
      }
    }
    nodes.push({
      id: current.node.id,
      type: current.node.type,
      depth: current.node.depth,
      path: boundedPreview(
        jsonPointer(current.path),
        JSON_PATH_PREVIEW_CODE_POINTS,
      ),
      scalar: scalarPreview(current.node),
      childIds: children.map((child) => child.node.id),
    });
    for (let index = children.length - 1; index >= 0; index -= 1) {
      pending.push(children[index]!);
    }
  }
  nodes.sort((left, right) => left.id - right.id);
  let canonicalText: string | null = null;
  let canonicalTextUtf8Bytes: number | null = null;
  if (tree.sourceBytes <= JSON_INLINE_TEXT_MAX_BYTES) {
    const candidate = canonicalJson(tree.root);
    const candidateBytes = textEncoder.encode(candidate).byteLength;
    if (candidateBytes <= JSON_INLINE_TEXT_MAX_BYTES) {
      canonicalText = candidate;
      canonicalTextUtf8Bytes = candidateBytes;
    }
  }
  return {
    kind: "json-inspect",
    sourceBytes: tree.sourceBytes,
    sourceCodePoints: tree.sourceCodePoints,
    totalNodes: tree.nodes.length,
    maxDepth: tree.maxDepth,
    rootNodeId: tree.root.id,
    canonicalText,
    canonicalTextUtf8Bytes,
    nodes,
  };
}
