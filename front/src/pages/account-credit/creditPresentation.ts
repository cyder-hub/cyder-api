import type { SelfCreditCurrency, SelfCreditSummary, SelfCreditTransaction } from "../../services/types/selfCredit";
import { formatPicoAmountString } from "../../utils/exactAmounts.ts";

export function creditMoney(picos: string, currency: SelfCreditCurrency, signed: boolean, unknown: string): string {
  const exact = formatPicoAmountString(picos, currency);
  if (exact === null) return `${currency} ${unknown}`;
  return signed && BigInt(picos) > 0n ? exact.replace(`${currency} `, `${currency} +`) : exact;
}

export function creditNegative(summary: SelfCreditSummary): boolean {
  try { return BigInt(summary.balance_picos) < 0n; } catch { return false; }
}

export function creditRecordQuery(row: SelfCreditTransaction): Record<string, string> | null {
  return row.request_id && /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(row.request_id) ? { request_id: row.request_id.toLowerCase() } : null;
}

export function creditScheduledTime(value: number, timezone: string, locale?: string): string | null {
  try { return new Intl.DateTimeFormat(locale, { timeZone: timezone, dateStyle: "medium", timeStyle: "short" }).format(new Date(value)); } catch { return null; }
}
