import {
  JSON_PATH_PREVIEW_CODE_POINTS,
  JSON_SCALAR_PREVIEW_CODE_POINTS,
  boundedPreview,
  jsonPointer,
  type JsonBoundedPreview,
  type JsonEvidenceNode,
  type JsonEvidenceTree,
} from "./tree.ts";

export const JSON_DIFF_MAX_ENTRIES = 2_000;

export type JsonDiffKind =
  | "type-change"
  | "value-change"
  | "added"
  | "removed"
  | "indeterminate";

export interface JsonDiffValueSummary {
  type: JsonEvidenceNode["type"];
  scalar: JsonBoundedPreview | null;
}

export interface JsonDiffEntry {
  kind: JsonDiffKind;
  path: JsonBoundedPreview;
  left: JsonDiffValueSummary | null;
  right: JsonDiffValueSummary | null;
  uncertainty: "left-partial" | "right-partial" | null;
}

export interface JsonDiffResult {
  entries: JsonDiffEntry[];
  truncated: boolean;
  differencesReturned: number;
  moreDifferencesExist: boolean;
}

function valueSummary(node: JsonEvidenceNode): JsonDiffValueSummary {
  let scalar: JsonBoundedPreview | null = null;
  if (node.type === "null") {
    scalar = boundedPreview("null", JSON_SCALAR_PREVIEW_CODE_POINTS);
  } else if (node.type === "boolean") {
    scalar = boundedPreview(String(node.value), JSON_SCALAR_PREVIEW_CODE_POINTS);
  } else if (node.type === "number") {
    scalar = boundedPreview(node.lexeme, JSON_SCALAR_PREVIEW_CODE_POINTS);
  } else if (node.type === "string") {
    scalar = boundedPreview(node.value, JSON_SCALAR_PREVIEW_CODE_POINTS);
  }
  return { type: node.type, scalar };
}

function scalarEquals(left: JsonEvidenceNode, right: JsonEvidenceNode): boolean {
  if (left.type !== right.type) return false;
  if (left.type === "null") return true;
  if (left.type === "boolean" && right.type === "boolean") {
    return left.value === right.value;
  }
  if (left.type === "number" && right.type === "number") {
    return left.lexeme === right.lexeme;
  }
  if (left.type === "string" && right.type === "string") {
    return left.value === right.value;
  }
  return true;
}

export function diffJsonTrees(
  left: JsonEvidenceTree,
  right: JsonEvidenceTree,
  options: {
    leftPartial: boolean;
    rightPartial: boolean;
    maxEntries?: number;
  },
): JsonDiffResult {
  const maxEntries = options.maxEntries ?? JSON_DIFF_MAX_ENTRIES;
  if (!Number.isSafeInteger(maxEntries) || maxEntries <= 0) {
    throw new Error("invalid JSON diff entry limit");
  }
  const entries: JsonDiffEntry[] = [];
  let moreDifferencesExist = false;

  const record = (
    kind: JsonDiffKind,
    path: readonly (string | number)[],
    leftNode: JsonEvidenceNode | null,
    rightNode: JsonEvidenceNode | null,
    uncertainty: JsonDiffEntry["uncertainty"] = null,
  ): boolean => {
    if (entries.length >= maxEntries) {
      moreDifferencesExist = true;
      return false;
    }
    entries.push({
      kind,
      path: boundedPreview(jsonPointer(path), JSON_PATH_PREVIEW_CODE_POINTS),
      left: leftNode ? valueSummary(leftNode) : null,
      right: rightNode ? valueSummary(rightNode) : null,
      uncertainty,
    });
    return true;
  };

  const compare = (
    leftNode: JsonEvidenceNode,
    rightNode: JsonEvidenceNode,
    path: readonly (string | number)[],
  ): boolean => {
    if (leftNode.type !== rightNode.type) {
      return record("type-change", path, leftNode, rightNode);
    }
    if (leftNode.type === "object" && rightNode.type === "object") {
      const keys = new Set([
        ...leftNode.members.keys(),
        ...rightNode.members.keys(),
      ]);
      for (const key of [...keys].sort()) {
        const leftChild = leftNode.members.get(key) ?? null;
        const rightChild = rightNode.members.get(key) ?? null;
        const childPath = [...path, key];
        if (!leftChild && rightChild) {
          if (
            !record(
              options.leftPartial ? "indeterminate" : "added",
              childPath,
              null,
              rightChild,
              options.leftPartial ? "left-partial" : null,
            )
          ) {
            return false;
          }
        } else if (leftChild && !rightChild) {
          if (
            !record(
              options.rightPartial ? "indeterminate" : "removed",
              childPath,
              leftChild,
              null,
              options.rightPartial ? "right-partial" : null,
            )
          ) {
            return false;
          }
        } else if (leftChild && rightChild) {
          if (!compare(leftChild, rightChild, childPath)) return false;
        }
      }
      return true;
    }
    if (leftNode.type === "array" && rightNode.type === "array") {
      const length = Math.max(leftNode.items.length, rightNode.items.length);
      for (let index = 0; index < length; index += 1) {
        const leftChild = leftNode.items[index] ?? null;
        const rightChild = rightNode.items[index] ?? null;
        const childPath = [...path, index];
        if (!leftChild && rightChild) {
          if (
            !record(
              options.leftPartial ? "indeterminate" : "added",
              childPath,
              null,
              rightChild,
              options.leftPartial ? "left-partial" : null,
            )
          ) {
            return false;
          }
        } else if (leftChild && !rightChild) {
          if (
            !record(
              options.rightPartial ? "indeterminate" : "removed",
              childPath,
              leftChild,
              null,
              options.rightPartial ? "right-partial" : null,
            )
          ) {
            return false;
          }
        } else if (leftChild && rightChild) {
          if (!compare(leftChild, rightChild, childPath)) return false;
        }
      }
      return true;
    }
    if (!scalarEquals(leftNode, rightNode)) {
      return record("value-change", path, leftNode, rightNode);
    }
    return true;
  };

  compare(left.root, right.root, []);
  return {
    entries,
    truncated: moreDifferencesExist,
    differencesReturned: entries.length,
    moreDifferencesExist,
  };
}
