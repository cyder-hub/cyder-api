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
  return `<div data-self-trend-tooltip><div data-self-trend-time class="mb-2 whitespace-nowrap text-xs text-gray-500">${escape(time)}</div>${rows.map(row => {
    const color = /^#[\da-f]{6}$/i.test(row.color) ? row.color : "#6b7280";
    return `<div data-self-trend-row class="flex items-center justify-between gap-6 py-1 text-sm"><span class="flex items-center gap-2 text-gray-600"><span aria-hidden="true" data-self-trend-color="${color}" class="size-2 shrink-0 rounded-full" style="background-color:${color}"></span>${escape(row.label)}</span><span class="text-right font-medium tabular-nums">${escape(row.value)}</span></div>`;
  }).join("")}${note ? `<div class="mt-2 text-xs text-gray-500">${escape(note)}</div>` : ""}</div>`;
}
