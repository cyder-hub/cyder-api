export type JsonToken =
  | { type: "left-brace" }
  | { type: "right-brace" }
  | { type: "left-bracket" }
  | { type: "right-bracket" }
  | { type: "colon" }
  | { type: "comma" }
  | { type: "string"; value: string }
  | { type: "number"; lexeme: string }
  | { type: "boolean"; value: boolean }
  | { type: "null" };

export class JsonTokenizationError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "JsonTokenizationError";
  }
}

type TokenizerMode =
  | "idle"
  | "string"
  | "escape"
  | "unicode"
  | "number"
  | "literal";

const JSON_NUMBER = /^-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?$/;
const HEX = /^[0-9a-fA-F]$/;

function isJsonWhitespace(character: string): boolean {
  return (
    character === " " ||
    character === "\t" ||
    character === "\n" ||
    character === "\r"
  );
}

export class IncrementalJsonTokenizer {
  private mode: TokenizerMode = "idle";
  private stringValue = "";
  private unicodeDigits = "";
  private numberLexeme = "";
  private literalExpected = "";
  private literalOffset = 0;
  private readonly emit: (token: JsonToken) => void;

  constructor(emit: (token: JsonToken) => void) {
    this.emit = emit;
  }

  private emitNumber(): void {
    if (!JSON_NUMBER.test(this.numberLexeme)) {
      throw new JsonTokenizationError("invalid JSON number");
    }
    this.emit({ type: "number", lexeme: this.numberLexeme });
    this.numberLexeme = "";
    this.mode = "idle";
  }

  private emitLiteral(): void {
    if (this.literalExpected === "true") {
      this.emit({ type: "boolean", value: true });
    } else if (this.literalExpected === "false") {
      this.emit({ type: "boolean", value: false });
    } else {
      this.emit({ type: "null" });
    }
    this.literalExpected = "";
    this.literalOffset = 0;
    this.mode = "idle";
  }

  push(text: string): void {
    let index = 0;
    while (index < text.length) {
      const character = text[index]!;
      if (this.mode === "string") {
        if (character === '"') {
          this.emit({ type: "string", value: this.stringValue });
          this.stringValue = "";
          this.mode = "idle";
        } else if (character === "\\") {
          this.mode = "escape";
        } else if (character.charCodeAt(0) <= 0x1f) {
          throw new JsonTokenizationError(
            "unescaped control character in JSON string",
          );
        } else {
          this.stringValue += character;
        }
        index += 1;
        continue;
      }
      if (this.mode === "escape") {
        const escapes: Record<string, string> = {
          '"': '"',
          "\\": "\\",
          "/": "/",
          b: "\b",
          f: "\f",
          n: "\n",
          r: "\r",
          t: "\t",
        };
        if (character === "u") {
          this.unicodeDigits = "";
          this.mode = "unicode";
        } else if (character in escapes) {
          this.stringValue += escapes[character];
          this.mode = "string";
        } else {
          throw new JsonTokenizationError("invalid JSON string escape");
        }
        index += 1;
        continue;
      }
      if (this.mode === "unicode") {
        if (!HEX.test(character)) {
          throw new JsonTokenizationError("invalid JSON Unicode escape");
        }
        this.unicodeDigits += character;
        index += 1;
        if (this.unicodeDigits.length === 4) {
          this.stringValue += String.fromCharCode(
            Number.parseInt(this.unicodeDigits, 16),
          );
          this.unicodeDigits = "";
          this.mode = "string";
        }
        continue;
      }
      if (this.mode === "number") {
        if (isJsonWhitespace(character) || "{}[],:".includes(character)) {
          this.emitNumber();
          continue;
        }
        this.numberLexeme += character;
        index += 1;
        continue;
      }
      if (this.mode === "literal") {
        if (character !== this.literalExpected[this.literalOffset]) {
          throw new JsonTokenizationError("invalid JSON literal");
        }
        this.literalOffset += 1;
        index += 1;
        if (this.literalOffset === this.literalExpected.length) {
          this.emitLiteral();
        }
        continue;
      }

      if (isJsonWhitespace(character)) {
        index += 1;
        continue;
      }
      const punctuation: Record<string, JsonToken["type"]> = {
        "{": "left-brace",
        "}": "right-brace",
        "[": "left-bracket",
        "]": "right-bracket",
        ":": "colon",
        ",": "comma",
      };
      if (character in punctuation) {
        this.emit({ type: punctuation[character]! } as JsonToken);
        index += 1;
        continue;
      }
      if (character === '"') {
        this.stringValue = "";
        this.mode = "string";
        index += 1;
        continue;
      }
      if (character === "-" || /[0-9]/.test(character)) {
        this.numberLexeme = character;
        this.mode = "number";
        index += 1;
        continue;
      }
      if (character === "t" || character === "f" || character === "n") {
        this.literalExpected =
          character === "t" ? "true" : character === "f" ? "false" : "null";
        this.literalOffset = 1;
        this.mode = "literal";
        index += 1;
        continue;
      }
      throw new JsonTokenizationError("unexpected JSON character");
    }
  }

  finish(): void {
    if (this.mode === "number") this.emitNumber();
    if (this.mode !== "idle") {
      throw new JsonTokenizationError("incomplete JSON token");
    }
  }
}
