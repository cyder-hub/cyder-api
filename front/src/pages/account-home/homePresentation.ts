export const BASE_KINDS = ["aggregate", "openai", "anthropic", "gemini"] as const;
export type BaseKind = typeof BASE_KINDS[number];

export function selfBaseUrls(configuredOrigin: string | null, locationOrigin: string):
  Array<{ kind: BaseKind; url: string }> {
  const validOrigin = (candidate: string): string | null => {
    try {
      const url = new URL(candidate);
      return ["http:", "https:"].includes(url.protocol) ? url.origin : null;
    } catch { return null; }
  };
  const origin = validOrigin(configuredOrigin ?? "") ?? validOrigin(locationOrigin);
  if (!origin) return [];
  return BASE_KINDS.map((kind) => ({
    kind,
    url: `${origin}/ai${kind === "aggregate" ? "" : `/${kind}`}`,
  }));
}
