export const COPY_TEXT_MAX_UTF8_BYTES = 2 * 1024 * 1024;

const textEncoder = new TextEncoder();

export function canCopyText(text: string): boolean {
  return text.length > 0 && textEncoder.encode(text).byteLength <= COPY_TEXT_MAX_UTF8_BYTES;
}

function fallbackCopyWithCopyEvent(text: string): boolean {
  if (typeof document === "undefined") {
    return false;
  }

  let copied = false;
  const handleCopy = (event: ClipboardEvent) => {
    event.preventDefault();
    event.clipboardData?.setData("text/plain", text);
    copied = true;
  };

  document.addEventListener("copy", handleCopy, { capture: true, once: true });

  try {
    copied = document.execCommand("copy") || copied;
  } catch {
    copied = false;
  }

  return copied;
}

function fallbackCopyWithTextarea(text: string): boolean {
  if (typeof document === "undefined") {
    return false;
  }

  const textarea = document.createElement("textarea");
  textarea.value = text;
  textarea.setAttribute("readonly", "");
  textarea.style.position = "fixed";
  textarea.style.top = "0";
  textarea.style.left = "-9999px";
  textarea.style.opacity = "0";
  document.body.appendChild(textarea);

  textarea.focus();
  textarea.select();
  textarea.setSelectionRange(0, textarea.value.length);

  let copied = false;
  try {
    copied = document.execCommand("copy");
  } catch {
    copied = false;
  } finally {
    document.body.removeChild(textarea);
  }

  return copied;
}

export interface CopyTextDependencies {
  writeText?: (text: string) => Promise<void>;
  copyWithCopyEvent: (text: string) => boolean;
  copyWithTextarea: (text: string) => boolean;
}

function browserCopyDependencies(): CopyTextDependencies {
  return {
    writeText:
      typeof navigator !== "undefined" && navigator.clipboard?.writeText
        ? (text) => navigator.clipboard.writeText(text)
        : undefined,
    copyWithCopyEvent: fallbackCopyWithCopyEvent,
    copyWithTextarea: fallbackCopyWithTextarea,
  };
}

export async function copyText(
  text: string,
  dependencies: CopyTextDependencies = browserCopyDependencies(),
): Promise<boolean> {
  if (!canCopyText(text)) {
    return false;
  }

  if (dependencies.writeText) {
    try {
      await dependencies.writeText(text);
      return true;
    } catch {
      // Fall through to legacy copy strategies.
    }
  }

  if (dependencies.copyWithCopyEvent(text)) {
    return true;
  }

  return dependencies.copyWithTextarea(text);
}
