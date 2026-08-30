import type { LogicalModelDetail } from "@/services/types";

export interface LogicalModelPageState {
  items: LogicalModelDetail[];
  isPageEmpty: boolean;
  isSearchEmpty: boolean;
}

export function buildLogicalModelPageState(
  items: LogicalModelDetail[],
  query: string,
): LogicalModelPageState {
  const hasQuery = query.trim().length > 0;
  return {
    items,
    isPageEmpty: !hasQuery && items.length === 0,
    isSearchEmpty: hasQuery && items.length === 0,
  };
}
