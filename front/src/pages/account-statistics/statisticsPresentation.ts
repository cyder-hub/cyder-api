/** Fixed calendar display in the query timezone, without a timezone suffix. */
export function statisticsTimestamp(value: number, timezone: string, dateOnly = false): string {
  try {
    const parts = Object.fromEntries(new Intl.DateTimeFormat("en-CA", {
      timeZone: timezone, year: "numeric", month: "2-digit", day: "2-digit",
      hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23",
    }).formatToParts(new Date(value)).map(part => [part.type, part.value]));
    const date = `${parts.year}-${parts.month}-${parts.day}`;
    return dateOnly ? date : `${date} ${parts.hour}:${parts.minute}:${parts.second}`;
  } catch { return "/"; }
}

export function statisticsTrendTooltip(time: string, rows: Array<{ label: string; value: string; color: string }>, note = ""): string {
  const escape = (text: string) => text.replace(/[&<>"']/g, character => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[character]!);
  return `<div data-self-trend-tooltip class="min-w-40"><div data-self-trend-time class="mb-1.5 border-b border-gray-100 pb-1.5 whitespace-nowrap font-mono text-[11px] font-medium text-gray-500">${escape(time)}</div><div class="space-y-1">${rows.map(row => {
    const color = /^#[\da-f]{6}$/i.test(row.color) ? row.color : "#6b7280";
    return `<div data-self-trend-row class="flex items-center justify-between gap-5 text-xs leading-5"><span class="flex items-center gap-1.5 text-gray-600"><span aria-hidden="true" data-self-trend-color="${color}" class="size-2 shrink-0 rounded-full" style="background-color:${color}"></span>${escape(row.label)}</span><span class="text-right font-semibold text-gray-900 tabular-nums">${escape(row.value)}</span></div>`;
  }).join("")}</div>${note ? `<div class="mt-1.5 border-t border-gray-100 pt-1.5 font-mono text-[11px] text-gray-400">${escape(note)}</div>` : ""}</div>`;
}
