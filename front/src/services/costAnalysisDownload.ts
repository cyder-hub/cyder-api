const FALLBACK_EXPORT_FILENAME = "cyder-cost-analysis.csv";
const SAFE_EXPORT_FILENAME =
  /^cyder-cost-analysis-[0-9]{8}T[0-9]{6}Z\.csv$/;

export function parseCostAnalysisExportFilename(
  contentDisposition: string,
): string {
  const utf8 = /filename\*=UTF-8''([^;]+)/i.exec(contentDisposition)?.[1];
  const quoted = /filename="([^"]+)"/i.exec(contentDisposition)?.[1];
  let candidate = quoted ?? "";
  if (utf8) {
    try {
      candidate = decodeURIComponent(utf8);
    } catch {
      candidate = "";
    }
  }
  return SAFE_EXPORT_FILENAME.test(candidate)
    ? candidate
    : FALLBACK_EXPORT_FILENAME;
}

export interface CostAnalysisBlobSaveDependencies {
  createObjectURL(blob: Blob): string;
  revokeObjectURL(url: string): void;
  createAnchor(): {
    href: string;
    download: string;
    rel: string;
    click(): void;
    remove(): void;
  };
  appendAnchor(anchor: ReturnType<CostAnalysisBlobSaveDependencies["createAnchor"]>): void;
}

export function saveCostAnalysisCsv(
  download: { blob: Blob; filename: string },
  dependencies: CostAnalysisBlobSaveDependencies = {
    createObjectURL: (blob) => URL.createObjectURL(blob),
    revokeObjectURL: (url) => URL.revokeObjectURL(url),
    createAnchor: () => document.createElement("a"),
    appendAnchor: (anchor) => document.body.appendChild(anchor as HTMLAnchorElement),
  },
): void {
  const objectUrl = dependencies.createObjectURL(download.blob);
  let anchor: ReturnType<CostAnalysisBlobSaveDependencies["createAnchor"]> | null = null;
  try {
    anchor = dependencies.createAnchor();
    anchor.href = objectUrl;
    anchor.download = parseCostAnalysisExportFilename(
      `attachment; filename="${download.filename}"`,
    );
    anchor.rel = "noopener";
    dependencies.appendAnchor(anchor);
    anchor.click();
  } finally {
    anchor?.remove();
    dependencies.revokeObjectURL(objectUrl);
  }
}
