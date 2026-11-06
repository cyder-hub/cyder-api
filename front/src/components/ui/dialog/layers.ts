export type DialogLayer = "base" | "nested" | "system";

export const dialogLayerClasses: Record<
  DialogLayer,
  { overlay: string; content: string }
> = {
  base: {
    overlay: "z-50",
    content: "z-[51]",
  },
  nested: {
    overlay: "z-[60]",
    content: "z-[61]",
  },
  system: {
    overlay: "z-[200]",
    content: "z-[201]",
  },
};

export const dialogPopupLayerClass = "z-[70]";

export function hasOpenPopupLayer(ownerDocument: Document): boolean {
  return Boolean(
    ownerDocument.querySelector(
      '[data-state="open"][data-slot="select-content"], [data-state="open"][data-slot="popover-content"], [data-state="open"][data-slot="dropdown-menu-content"], [data-state="open"][data-slot="combobox-list"]',
    ),
  );
}
