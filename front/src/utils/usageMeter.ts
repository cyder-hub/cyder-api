import type { UsageMeter } from "@/services/types";

type Translate = (key: string) => string;

const usageMeterKeys: Record<UsageMeter, string> = {
  "token.uncached_input": "recordPage.cost.meters.token.uncached_input",
  "token.cache_write": "recordPage.cost.meters.token.cache_write",
  "token.cache_read": "recordPage.cost.meters.token.cache_read",
  "token.output": "recordPage.cost.meters.token.output",
  "request.count": "recordPage.cost.meters.request.count",
  "image.input_count": "recordPage.cost.meters.image.input_count",
  "image.output_count": "recordPage.cost.meters.image.output_count",
};

export function usageMeterLabel(meter: UsageMeter, t: Translate): string {
  return t(usageMeterKeys[meter]);
}
