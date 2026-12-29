export function formatTimerHms(totalSecs: number): string {
  const s = Math.max(0, Math.floor(totalSecs));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${pad(h)}:${pad(m)}:${pad(sec)}` : `${pad(m)}:${pad(sec)}`;
}

export function formatDurationHuman(totalSecs: number): string {
  const s = Math.max(0, Math.floor(totalSecs));
  if (s === 0) return "0m";
  if (s < 60) return `${s}s`;
  const totalMins = Math.round(s / 60);
  const h = Math.floor(totalMins / 60);
  const m = totalMins % 60;
  if (h === 0) return `${m}m`;
  if (m === 0) return `${h}h`;
  return `${h}h ${m}m`;
}

export function toLocalDateKey(date: Date): string {
  const y = date.getFullYear();
  const m = String(date.getMonth() + 1).padStart(2, "0");
  const d = String(date.getDate()).padStart(2, "0");
  return `${y}-${m}-${d}`;
}

export function parseLocalDateKey(key: string): Date {
  const [y, m, d] = key.split("-").map(Number);
  return new Date(y, (m || 1) - 1, d || 1);
}

export function shiftDateKey(key: string, deltaDays: number): string {
  const dt = parseLocalDateKey(key);
  dt.setDate(dt.getDate() + deltaDays);
  return toLocalDateKey(dt);
}

/** Whole days from one date key to another. */
export function dayDiff(fromKey: string, toKey: string): number {
  const ms = parseLocalDateKey(toKey).getTime() - parseLocalDateKey(fromKey).getTime();
  return Math.round(ms / 86_400_000);
}

export function formatShortDate(key: string, todayKey?: string): string {
  const today = todayKey ?? toLocalDateKey(new Date());
  if (key === today) return "Today";
  if (key === shiftDateKey(today, -1)) return "Yesterday";
  const dt = parseLocalDateKey(key);
  return dt.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

export function formatWeekRange(startKey: string, endKey: string): string {
  const start = parseLocalDateKey(startKey);
  const end = parseLocalDateKey(endKey);
  const sameMonth = start.getMonth() === end.getMonth() && start.getFullYear() === end.getFullYear();
  const startStr = start.toLocaleDateString(undefined, { month: "short", day: "numeric" });
  const endStr = sameMonth
    ? String(end.getDate())
    : end.toLocaleDateString(undefined, { month: "short", day: "numeric" });
  return `${startStr} – ${endStr}`;
}

export function formatClockRange(startedAtIso: string, endedAtIso: string): string {
  const start = new Date(startedAtIso);
  const end = new Date(endedAtIso);
  if (Number.isNaN(start.getTime()) || Number.isNaN(end.getTime())) return "";
  const opts: Intl.DateTimeFormatOptions = { hour: "2-digit", minute: "2-digit" };
  return `${start.toLocaleTimeString(undefined, opts)}–${end.toLocaleTimeString(undefined, opts)}`;
}

/** `HH:MM` value for an `<input type="time">`. */
export function toTimeInputValue(date: Date): string {
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/**
 * Resolve a wall-clock `HH:MM` to its most recent occurrence at or before
 * `now` (today, or yesterday if that time hasn't come yet today).
 */
export function resolveRecentTime(hhmm: string, now: Date): Date | null {
  const match = /^(\d{1,2}):(\d{2})$/.exec(hhmm.trim());
  if (!match) return null;
  const h = Number(match[1]);
  const m = Number(match[2]);
  if (h > 23 || m > 59) return null;
  const dt = new Date(now.getFullYear(), now.getMonth(), now.getDate(), h, m, 0, 0);
  if (dt.getTime() > now.getTime()) {
    dt.setDate(dt.getDate() - 1);
  }
  return dt;
}

/** Combine `YYYY-MM-DD` and `HH:MM` input values into a local time. */
export function parseLocalDateTime(dateKey: string, hhmm: string): Date | null {
  const time = /^(\d{2}):(\d{2})$/.exec(hhmm);
  if (!/^\d{4}-\d{2}-\d{2}$/.test(dateKey) || !time) return null;
  const dt = parseLocalDateKey(dateKey);
  dt.setHours(Number(time[1]), Number(time[2]), 0, 0);
  return dt;
}

/** Short clock label for a timestamp, prefixed with the day when not today. */
export function formatClockLabel(iso: string, now: Date = new Date()): string {
  const dt = new Date(iso);
  if (Number.isNaN(dt.getTime())) return "";
  const time = dt.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
  const key = toLocalDateKey(dt);
  const today = toLocalDateKey(now);
  return key === today ? time : `${formatShortDate(key, today)} ${time}`;
}

export function escapeHtml(str: string): string {
  return str.replace(/[&<>"']/g, (ch) => {
    switch (ch) {
      case "&":
        return "&amp;";
      case "<":
        return "&lt;";
      case ">":
        return "&gt;";
      case '"':
        return "&quot;";
      default:
        return "&#39;";
    }
  });
}
