// Frozen before phase2 task26; historical V2/V3 golden behavior only.
import type {
  BillingScene,
  ChargeTrigger,
  ImageSpecDimensions,
  PriceBand,
  PriceItem,
  PriceProfile,
  PriceSelector,
  UnitPrice,
  UsageQuantityKey,
} from "../../src/services/types/index";
import {
  formatPicoAmount,
  parsePicoAmount,
  parseSafeInteger,
  RateCardNumberError,
} from "./legacyRateCardNumbers.ts";

export type PricingMode = "STANDARD" | "SCHEDULED";
export type UnitPriceMode = "FLAT" | "SPEC_TABLE";

export interface SelectorOption {
  id: PriceSelectorId;
  selector: PriceSelector;
  scenes: BillingScene[];
  specTableAllowed: boolean;
  operatorSelectable?: boolean;
}

export type PriceSelectorId =
  | "request"
  | "token_input_uncached"
  | "token_input_cache_read"
  | "token_input_cache_write"
  | "token_input_aggregate"
  | "token_output"
  | "token_reasoning"
  | "image_reference"
  | "image_mask"
  | "image_final";

const key = (
  measure: UsageQuantityKey["measure"],
  direction: UsageQuantityKey["direction"],
  modality: UsageQuantityKey["modality"],
  cache: UsageQuantityKey["cache"],
  purpose: UsageQuantityKey["purpose"],
): UsageQuantityKey => ({
  measure,
  direction,
  modality,
  cache,
  purpose,
  scope: "COMPONENT",
});

export const TOTAL_INPUT_TOKENS_TIER_BASIS: UsageQuantityKey = key(
  "TOKEN",
  "INPUT",
  "TEXT",
  "AGGREGATE",
  "STANDARD",
);

export function isTotalInputTokensTierBasis(
  value: UsageQuantityKey | null,
): boolean {
  return (
    value !== null &&
    value.measure === TOTAL_INPUT_TOKENS_TIER_BASIS.measure &&
    value.direction === TOTAL_INPUT_TOKENS_TIER_BASIS.direction &&
    value.modality === TOTAL_INPUT_TOKENS_TIER_BASIS.modality &&
    value.cache === TOTAL_INPUT_TOKENS_TIER_BASIS.cache &&
    value.purpose === TOTAL_INPUT_TOKENS_TIER_BASIS.purpose &&
    value.scope === TOTAL_INPUT_TOKENS_TIER_BASIS.scope
  );
}

const ALL_SCENES: BillingScene[] = [
  "CONVERSATION",
  "IMAGE_GENERATION",
  "IMAGE_EDIT",
  "EMBEDDING",
  "RERANK",
  "COUNT_TOKENS",
];
const TOKEN_INPUT_SCENES: BillingScene[] = [
  "CONVERSATION",
  "IMAGE_GENERATION",
  "IMAGE_EDIT",
  "EMBEDDING",
  "RERANK",
  "COUNT_TOKENS",
  "HOSTED_IMAGE_TOOL",
];
const TOKEN_OUTPUT_SCENES: BillingScene[] = [
  "CONVERSATION",
  "IMAGE_GENERATION",
  "IMAGE_EDIT",
  "HOSTED_IMAGE_TOOL",
];
const IMAGE_SCENES: BillingScene[] = [
  "IMAGE_GENERATION",
  "IMAGE_EDIT",
  "HOSTED_IMAGE_TOOL",
];

export const PRICE_SELECTOR_OPTIONS: SelectorOption[] = [
  {
    id: "request",
    selector: { kind: "REQUEST_COUNT" },
    scenes: ALL_SCENES,
    specTableAllowed: false,
  },
  {
    id: "token_input_uncached",
    selector: {
      kind: "USAGE",
      key: key("TOKEN", "INPUT", "TEXT", "UNCACHED", "STANDARD"),
    },
    scenes: TOKEN_INPUT_SCENES,
    specTableAllowed: false,
  },
  {
    id: "token_input_cache_read",
    selector: {
      kind: "USAGE",
      key: key("TOKEN", "INPUT", "TEXT", "READ", "STANDARD"),
    },
    scenes: TOKEN_INPUT_SCENES,
    specTableAllowed: false,
  },
  {
    id: "token_input_cache_write",
    selector: {
      kind: "USAGE",
      key: key("TOKEN", "INPUT", "TEXT", "WRITE", "STANDARD"),
    },
    scenes: TOKEN_INPUT_SCENES,
    specTableAllowed: false,
  },
  {
    id: "token_input_aggregate",
    selector: {
      kind: "USAGE",
      key: TOTAL_INPUT_TOKENS_TIER_BASIS,
    },
    scenes: TOKEN_INPUT_SCENES,
    specTableAllowed: false,
    operatorSelectable: false,
  },
  {
    id: "token_output",
    selector: {
      kind: "USAGE",
      key: key("TOKEN", "OUTPUT", "TEXT", "NOT_APPLICABLE", "STANDARD"),
    },
    scenes: TOKEN_OUTPUT_SCENES,
    specTableAllowed: false,
  },
  {
    id: "token_reasoning",
    selector: {
      kind: "USAGE",
      key: key("TOKEN", "OUTPUT", "TEXT", "NOT_APPLICABLE", "REASONING"),
    },
    scenes: TOKEN_OUTPUT_SCENES,
    specTableAllowed: false,
  },
  {
    id: "image_reference",
    selector: {
      kind: "USAGE",
      key: key("IMAGE", "INPUT", "IMAGE", "NOT_APPLICABLE", "REFERENCE_IMAGE"),
    },
    scenes: ["CONVERSATION", ...IMAGE_SCENES],
    specTableAllowed: false,
  },
  {
    id: "image_mask",
    selector: {
      kind: "USAGE",
      key: key("IMAGE", "INPUT", "IMAGE", "NOT_APPLICABLE", "MASK_IMAGE"),
    },
    scenes: ["IMAGE_EDIT"],
    specTableAllowed: false,
  },
  {
    id: "image_final",
    selector: {
      kind: "USAGE",
      key: key("IMAGE", "OUTPUT", "IMAGE", "NOT_APPLICABLE", "FINAL_IMAGE"),
    },
    scenes: ["CONVERSATION", ...IMAGE_SCENES],
    specTableAllowed: true,
  },
];

export interface EditableSpecRow {
  width: string;
  height: string;
  resolutionNamespace: string;
  resolutionValue: string;
  qualityNamespace: string;
  qualityValue: string;
  primaryAmount: string;
  alternateAmount: string;
}

export interface EditablePriceItem {
  selectorId: string;
  mode: UnitPriceMode;
  pricingQuantity: string;
  chargeTrigger: ChargeTrigger | null;
  flatPrimaryAmount: string;
  flatAlternateAmount: string;
  specDimensions: ImageSpecDimensions;
  specRows: EditableSpecRow[];
  specDefaultEnabled: boolean;
  specPrimaryDefaultAmount: string;
  specAlternateDefaultAmount: string;
}

export interface EditablePriceBand {
  threshold: string;
  items: EditablePriceItem[];
}

export interface EditableProfileFields {
  mode: PricingMode;
  tierBasis: UsageQuantityKey | null;
  base: EditablePriceBand;
  tiers: EditablePriceBand[];
}

export interface PricingEditorIssue {
  path: string;
  code: string;
  message: string;
}

export function selectorOption(id: string): SelectorOption | undefined {
  return PRICE_SELECTOR_OPTIONS.find((option) => option.id === id);
}

export function selectorOptionsForScene(scene: BillingScene): SelectorOption[] {
  return PRICE_SELECTOR_OPTIONS.filter(
    (option) =>
      option.operatorSelectable !== false && option.scenes.includes(scene),
  );
}

export function selectorId(selector: PriceSelector): PriceSelectorId | "" {
  if (selector.kind === "REQUEST_COUNT") return "request";
  return PRICE_SELECTOR_OPTIONS.find((option) => {
    if (option.selector.kind !== "USAGE") return false;
    const expected = option.selector.key;
    const actual = selector.key;
    return expected.measure === actual.measure
      && expected.direction === actual.direction
      && expected.modality === actual.modality
      && expected.cache === actual.cache
      && expected.purpose === actual.purpose
      && expected.scope === actual.scope;
  })?.id ?? "";
}

function blankSpecRow(): EditableSpecRow {
  return {
    width: "",
    height: "",
    resolutionNamespace: "",
    resolutionValue: "",
    qualityNamespace: "",
    qualityValue: "",
    primaryAmount: "",
    alternateAmount: "",
  };
}

export function createPriceItem(selectorIdValue: string): EditablePriceItem {
  return {
    selectorId: selectorIdValue,
    mode: "FLAT",
    pricingQuantity: selectorIdValue.startsWith("token_") ? "1000000" : "1",
    chargeTrigger: selectorIdValue === "request" ? "UPSTREAM_SUCCESS" : null,
    flatPrimaryAmount: "",
    flatAlternateAmount: "",
    specDimensions: {
      pixel_size: true,
      resolution_tier: false,
      quality: false,
    },
    specRows: [blankSpecRow()],
    specDefaultEnabled: false,
    specPrimaryDefaultAmount: "",
    specAlternateDefaultAmount: "",
  };
}

export function initialSelectorIds(scene: BillingScene): string[] {
  switch (scene) {
    case "CONVERSATION":
      return [
        "request",
        "token_input_uncached",
        "token_input_cache_read",
        "token_input_cache_write",
        "token_output",
      ];
    case "IMAGE_GENERATION":
      return ["request", "image_final"];
    case "IMAGE_EDIT":
      return ["request", "image_reference", "image_mask", "image_final"];
    case "EMBEDDING":
    case "RERANK":
    case "COUNT_TOKENS":
      return ["request", "token_input_uncached"];
    case "HOSTED_IMAGE_TOOL":
      return ["image_final"];
  }
}

function cloneItem(item: EditablePriceItem): EditablePriceItem {
  return {
    ...item,
    specDimensions: { ...item.specDimensions },
    specRows: item.specRows.map((row) => ({ ...row })),
  };
}

export function addTier(state: EditableProfileFields): boolean {
  if (state.tiers.length >= 32) return false;
  const source = state.tiers.at(-1) ?? state.base;
  state.tiers.push({ threshold: "", items: source.items.map(cloneItem) });
  if (!state.tierBasis)
    state.tierBasis = { ...TOTAL_INPUT_TOKENS_TIER_BASIS };
  return true;
}

export function addSelector(
  state: Pick<EditableProfileFields, "base" | "tiers">,
  id: string,
): boolean {
  if (
    !selectorOption(id) ||
    selectorOption(id)?.operatorSelectable === false ||
    state.base.items.some((item) => item.selectorId === id)
  )
    return false;
  state.base.items.push(createPriceItem(id));
  for (const tier of state.tiers) tier.items.push(createPriceItem(id));
  return true;
}

export function removeSelector(
  state: Pick<EditableProfileFields, "base" | "tiers">,
  id: string,
): void {
  state.base.items = state.base.items.filter((item) => item.selectorId !== id);
  for (const tier of state.tiers)
    tier.items = tier.items.filter((item) => item.selectorId !== id);
}

export function addSpecRow(item: EditablePriceItem): boolean {
  if (item.specRows.length >= 128) return false;
  item.specRows.push(blankSpecRow());
  return true;
}

function pushIssue(
  issues: PricingEditorIssue[],
  path: string,
  code: string,
  error: unknown,
): void {
  issues.push({
    path,
    code,
    message: error instanceof Error ? error.message : String(error),
  });
}

export function parseEffectiveFrom(value: string, now: number): number {
  if (
    !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2}(?:\.\d{1,3})?)?Z$/.test(
      value.trim(),
    )
  ) {
    throw new RateCardNumberError(
      "INVALID_FORMAT",
      "Effective time must be an absolute UTC ISO timestamp ending in Z",
    );
  }
  const parsed = Date.parse(value);
  if (!Number.isSafeInteger(parsed) || parsed < now)
    throw new RateCardNumberError(
      "OUT_OF_RANGE",
      "Effective time cannot be in the past",
    );
  return parsed;
}

function dimensionOverlaps<T>(left: T, right: T, aggregate: T): boolean {
  return left === right || left === aggregate || right === aggregate;
}

function selectorsOverlap(left: PriceSelector, right: PriceSelector): boolean {
  if (
    left.kind !== "USAGE" ||
    right.kind !== "USAGE" ||
    left.key.measure !== right.key.measure
  )
    return false;
  return (
    dimensionOverlaps(left.key.direction, right.key.direction, "TOTAL") &&
    dimensionOverlaps(left.key.modality, right.key.modality, "ALL") &&
    dimensionOverlaps(left.key.cache, right.key.cache, "AGGREGATE") &&
    dimensionOverlaps(left.key.purpose, right.key.purpose, "PROVIDER_TOTAL")
  );
}

function label(
  namespace: string,
  value: string,
  path: string,
  issues: PricingEditorIssue[],
) {
  const ns = namespace;
  const val = value;
  if (
    !ns ||
    !val ||
    ns.trim() !== ns ||
    val.trim() !== val ||
    ns.length > 64 ||
    val.length > 64 ||
    /\p{Cc}/u.test(ns + val)
  ) {
    pushIssue(
      issues,
      path,
      "invalid_spec_label",
      "Namespace and value are required, trimmed, control-free, and at most 64 characters",
    );
  }
  return { namespace: ns, value: val };
}

function buildUnitPrice(
  item: EditablePriceItem,
  alternate: boolean,
  scheduled: boolean,
  path: string,
  issues: PricingEditorIssue[],
): UnitPrice {
  let pricingQuantity = 1;
  try {
    pricingQuantity = parseSafeInteger(item.pricingQuantity, { min: 1 });
  } catch (error) {
    pushIssue(issues, `${path}.pricing_quantity`, "invalid_quantity", error);
  }
  if (item.mode === "FLAT") {
    const raw = alternate ? item.flatAlternateAmount : item.flatPrimaryAmount;
    let amount = 0;
    try {
      if (alternate && !scheduled) amount = 0;
      else amount = parsePicoAmount(raw);
    } catch (error) {
      pushIssue(issues, `${path}.amount`, "invalid_amount", error);
    }
    return {
      mode: "FLAT",
      amount_picos: amount,
      pricing_quantity: pricingQuantity,
    };
  }
  const option = selectorOption(item.selectorId);
  if (!option?.specTableAllowed)
    pushIssue(
      issues,
      `${path}.mode`,
      "spec_selector",
      "SPEC_TABLE requires the final image output selector",
    );
  if (
    !item.specDimensions.pixel_size &&
    !item.specDimensions.resolution_tier &&
    !item.specDimensions.quality
  ) {
    pushIssue(
      issues,
      `${path}.dimensions`,
      "missing_dimensions",
      "Select at least one image specification dimension",
    );
  }
  if (!item.specRows.length)
    pushIssue(
      issues,
      `${path}.rows`,
      "missing_rows",
      "Add at least one specification row",
    );
  const rowKeys = new Set<string>();
  const rows = item.specRows.map((row, index) => {
    const rowPath = `${path}.rows[${index}]`;
    let width: number | null = null;
    let height: number | null = null;
    if (item.specDimensions.pixel_size) {
      try {
        width = parseSafeInteger(row.width, { min: 1, max: 4_294_967_295 });
      } catch (error) {
        pushIssue(issues, `${rowPath}.width`, "invalid_width", error);
      }
      try {
        height = parseSafeInteger(row.height, { min: 1, max: 4_294_967_295 });
      } catch (error) {
        pushIssue(issues, `${rowPath}.height`, "invalid_height", error);
      }
    }
    const resolution = item.specDimensions.resolution_tier
      ? label(
          row.resolutionNamespace,
          row.resolutionValue,
          `${rowPath}.resolution_tier`,
          issues,
        )
      : null;
    const quality = item.specDimensions.quality
      ? label(
          row.qualityNamespace,
          row.qualityValue,
          `${rowPath}.quality`,
          issues,
        )
      : null;
    const signature = JSON.stringify({ width, height, resolution, quality });
    if (rowKeys.has(signature))
      pushIssue(
        issues,
        `${rowPath}.spec`,
        "duplicate_spec",
        "Specification rows must be unique",
      );
    rowKeys.add(signature);
    let amount = 0;
    try {
      amount = parsePicoAmount(
        alternate ? row.alternateAmount : row.primaryAmount,
      );
    } catch (error) {
      pushIssue(issues, `${rowPath}.amount`, "invalid_amount", error);
    }
    return {
      spec: { width, height, resolution_tier: resolution, quality },
      amount_picos: amount,
    };
  });
  let defaultPrice: number | null = null;
  if (item.specDefaultEnabled) {
    try {
      defaultPrice = parsePicoAmount(
        alternate
          ? item.specAlternateDefaultAmount
          : item.specPrimaryDefaultAmount,
      );
    } catch (error) {
      pushIssue(
        issues,
        `${path}.unmatched_spec_default_price`,
        "invalid_amount",
        error,
      );
    }
  }
  return {
    mode: "SPEC_TABLE",
    pricing_quantity: pricingQuantity,
    dimensions: { ...item.specDimensions },
    rows,
    unmatched_spec_default_price: defaultPrice,
  };
}

function buildBand(
  band: EditablePriceBand,
  scene: BillingScene,
  alternate: boolean,
  scheduled: boolean,
  path: string,
  isBase: boolean,
  issues: PricingEditorIssue[],
): PriceBand {
  let threshold = 0;
  try {
    threshold = parseSafeInteger(band.threshold, { min: isBase ? 0 : 1 });
    if (isBase && threshold !== 0)
      throw new Error("Base threshold must be zero");
  } catch (error) {
    pushIssue(issues, `${path}.min_basis_quantity`, "invalid_threshold", error);
  }
  if (!band.items.length)
    pushIssue(
      issues,
      `${path}.items`,
      "empty",
      "At least one price selector is required",
    );
  const selectors: PriceSelector[] = [];
  const seen = new Set<string>();
  const items: PriceItem[] = [];
  for (const [index, item] of band.items.entries()) {
    const itemPath = `${path}.items[${index}]`;
    const option = selectorOption(item.selectorId);
    if (
      !option ||
      !option.scenes.includes(scene) ||
      seen.has(item.selectorId)
    ) {
      pushIssue(
        issues,
        `${itemPath}.selector`,
        "invalid_selector",
        "Selector is unavailable for this scene or duplicated",
      );
      continue;
    }
    if (
      selectors.some((selector) => selectorsOverlap(selector, option.selector))
    ) {
      pushIssue(
        issues,
        `${itemPath}.selector`,
        "overlapping_selector",
        "This selector overlaps another configured partition",
      );
    }
    seen.add(item.selectorId);
    selectors.push(option.selector);
    const request = option.selector.kind === "REQUEST_COUNT";
    if (request !== Boolean(item.chargeTrigger))
      pushIssue(
        issues,
        `${itemPath}.charge_trigger`,
        "invalid_trigger",
        "Only REQUEST_COUNT has a charge trigger",
      );
    items.push({
      selector: option.selector,
      unit_price: buildUnitPrice(
        item,
        alternate,
        scheduled,
        `${itemPath}.unit_price`,
        issues,
      ),
      charge_trigger: item.chargeTrigger,
    });
  }
  return { min_basis_quantity: threshold, items };
}

export function buildProfile(
  state: EditableProfileFields,
  scene: BillingScene,
  alternate: boolean,
  issues: PricingEditorIssue[],
): PriceProfile {
  const scheduled = state.mode === "SCHEDULED";
  const base = buildBand(
    state.base,
    scene,
    alternate,
    scheduled,
    alternate ? "alternate.base" : "default.base",
    true,
    issues,
  );
  const tiers = state.tiers.map((band, index) =>
    buildBand(
      band,
      scene,
      alternate,
      scheduled,
      `${alternate ? "alternate" : "default"}.tiers[${index}]`,
      false,
      issues,
    ),
  );
  let previous = 0;
  for (const [index, tier] of tiers.entries()) {
    if (tier.min_basis_quantity <= previous)
      pushIssue(
        issues,
        `tiers[${index}].min_basis_quantity`,
        "tier_order",
        "Tier thresholds must strictly increase",
      );
    previous = tier.min_basis_quantity;
    const shape = (band: PriceBand) =>
      JSON.stringify(
        band.items.map((item) => ({
          selector: item.selector,
          mode: item.unit_price.mode,
          quantity: item.unit_price.pricing_quantity,
          dimensions:
            item.unit_price.mode === "SPEC_TABLE"
              ? item.unit_price.dimensions
              : null,
          rows:
            item.unit_price.mode === "SPEC_TABLE"
              ? item.unit_price.rows.map((row) => row.spec)
              : null,
          default:
            item.unit_price.mode === "SPEC_TABLE"
              ? item.unit_price.unmatched_spec_default_price !== null
              : null,
          trigger: item.charge_trigger,
        })),
      );
    if (shape(tier) !== shape(base))
      pushIssue(
        issues,
        `tiers[${index}].items`,
        "tier_shape",
        "Every tier must keep the base selector and specification shape",
      );
  }
  let tierBasis: UsageQuantityKey | null = null;
  if (tiers.length) {
    if (state.tierBasis?.measure === "TOKEN")
      tierBasis = { ...state.tierBasis };
    else
      pushIssue(
        issues,
        "tier_basis",
        "invalid_tier_basis",
        "Tiers require an explicit token quantity basis",
      );
  }
  return { tier_basis: tierBasis, base, tiers };
}

function editableSpecRows(
  primary: Extract<UnitPrice, { mode: "SPEC_TABLE" }>,
  alternate?: Extract<UnitPrice, { mode: "SPEC_TABLE" }>,
): EditableSpecRow[] {
  return primary.rows.map((row, index) => ({
    width: row.spec.width === null ? "" : String(row.spec.width),
    height: row.spec.height === null ? "" : String(row.spec.height),
    resolutionNamespace: row.spec.resolution_tier?.namespace ?? "",
    resolutionValue: row.spec.resolution_tier?.value ?? "",
    qualityNamespace: row.spec.quality?.namespace ?? "",
    qualityValue: row.spec.quality?.value ?? "",
    primaryAmount: formatPicoAmount(row.amount_picos),
    alternateAmount: alternate?.rows[index]
      ? formatPicoAmount(alternate.rows[index]!.amount_picos)
      : "",
  }));
}

function editableItem(
  primary: PriceItem,
  alternate?: PriceItem,
): EditablePriceItem {
  const id = selectorId(primary.selector);
  const value = createPriceItem(id);
  value.mode = primary.unit_price.mode;
  value.pricingQuantity = String(primary.unit_price.pricing_quantity);
  value.chargeTrigger = primary.charge_trigger;
  if (primary.unit_price.mode === "FLAT") {
    value.flatPrimaryAmount = formatPicoAmount(primary.unit_price.amount_picos);
    value.flatAlternateAmount =
      alternate?.unit_price.mode === "FLAT"
        ? formatPicoAmount(alternate.unit_price.amount_picos)
        : "";
  } else {
    const alternateSpec =
      alternate?.unit_price.mode === "SPEC_TABLE"
        ? alternate.unit_price
        : undefined;
    value.specDimensions = { ...primary.unit_price.dimensions };
    value.specRows = editableSpecRows(primary.unit_price, alternateSpec);
    value.specDefaultEnabled =
      primary.unit_price.unmatched_spec_default_price !== null;
    value.specPrimaryDefaultAmount =
      primary.unit_price.unmatched_spec_default_price === null
        ? ""
        : formatPicoAmount(primary.unit_price.unmatched_spec_default_price);
    value.specAlternateDefaultAmount =
      alternateSpec?.unmatched_spec_default_price === null ||
      alternateSpec?.unmatched_spec_default_price === undefined
        ? ""
        : formatPicoAmount(alternateSpec.unmatched_spec_default_price);
  }
  return value;
}

export function editableBand(
  primary: PriceBand,
  alternate?: PriceBand,
): EditablePriceBand {
  return {
    threshold: String(primary.min_basis_quantity),
    items: primary.items.map((item, index) =>
      editableItem(item, alternate?.items[index]),
    ),
  };
}
