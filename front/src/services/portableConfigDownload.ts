const FALLBACK_PORTABLE_CONFIG_FILENAME = "cyder-portable-config.cyderpc";
const SAFE_PORTABLE_CONFIG_FILENAME =
  /^cyder-portable-config-[0-9]{8}T[0-9]{6}Z\.cyderpc$/;

export function parsePortableConfigExportFilename(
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
  return SAFE_PORTABLE_CONFIG_FILENAME.test(candidate)
    ? candidate
    : FALLBACK_PORTABLE_CONFIG_FILENAME;
}

export interface PortableConfigBlobSaveDependencies {
  createObjectURL(blob: Blob): string;
  revokeObjectURL(url: string): void;
  createAnchor(): {
    href: string;
    download: string;
    rel: string;
    click(): void;
    remove(): void;
  };
  appendAnchor(
    anchor: ReturnType<PortableConfigBlobSaveDependencies["createAnchor"]>,
  ): void;
}

export function savePortableConfigPackage(
  download: { blob: Blob; filename: string },
  dependencies: PortableConfigBlobSaveDependencies = {
    createObjectURL: (blob) => URL.createObjectURL(blob),
    revokeObjectURL: (url) => URL.revokeObjectURL(url),
    createAnchor: () => document.createElement("a"),
    appendAnchor: (anchor) =>
      document.body.appendChild(anchor as HTMLAnchorElement),
  },
): void {
  const objectUrl = dependencies.createObjectURL(download.blob);
  let anchor: ReturnType<PortableConfigBlobSaveDependencies["createAnchor"]> | null =
    null;
  try {
    anchor = dependencies.createAnchor();
    anchor.href = objectUrl;
    anchor.download = parsePortableConfigExportFilename(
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

export const portableConfigFilenamePattern = SAFE_PORTABLE_CONFIG_FILENAME;
