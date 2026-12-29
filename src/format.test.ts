import { describe, expect, it } from "vitest";
import {
  dayDiff,
  formatClockLabel,
  formatDurationHuman,
  formatShortDate,
  formatTimerHms,
  parseLocalDateTime,
  resolveRecentTime,
  shiftDateKey,
  toTimeInputValue,
} from "./format";

describe("formatTimerHms", () => {
  it("formats sub-hour durations as MM:SS", () => {
    expect(formatTimerHms(0)).toBe("00:00");
    expect(formatTimerHms(9)).toBe("00:09");
    expect(formatTimerHms(65)).toBe("01:05");
    expect(formatTimerHms(3599)).toBe("59:59");
  });

  it("formats hour+ durations as HH:MM:SS", () => {
    expect(formatTimerHms(3600)).toBe("01:00:00");
    expect(formatTimerHms(3661)).toBe("01:01:01");
  });
});

describe("formatDurationHuman", () => {
  it("formats seconds, minutes, and hours cleanly", () => {
    expect(formatDurationHuman(0)).toBe("0m");
    expect(formatDurationHuman(42)).toBe("42s");
    expect(formatDurationHuman(600)).toBe("10m");
    expect(formatDurationHuman(3600)).toBe("1h");
    expect(formatDurationHuman(5400)).toBe("1h 30m");
  });
});

describe("date helpers", () => {
  it("shifts dates across month boundaries", () => {
    expect(shiftDateKey("2026-12-31", 1)).toBe("2027-01-01");
    expect(shiftDateKey("2026-03-01", -1)).toBe("2026-02-28");
  });

  it("labels Today and Yesterday relative to reference date", () => {
    expect(formatShortDate("2026-12-19", "2026-12-19")).toBe("Today");
    expect(formatShortDate("2026-12-18", "2026-12-19")).toBe("Yesterday");
  });
});

describe("resolveRecentTime", () => {
  const now = new Date(2026, 11, 20, 9, 30, 0);

  it("resolves earlier times to today", () => {
    expect(resolveRecentTime("08:15", now)).toEqual(new Date(2026, 11, 20, 8, 15, 0));
    expect(resolveRecentTime("09:30", now)).toEqual(new Date(2026, 11, 20, 9, 30, 0));
  });

  it("resolves times later than now to yesterday", () => {
    expect(resolveRecentTime("17:45", now)).toEqual(new Date(2026, 11, 19, 17, 45, 0));
  });

  it("rejects malformed input", () => {
    expect(resolveRecentTime("", now)).toBeNull();
    expect(resolveRecentTime("25:00", now)).toBeNull();
    expect(resolveRecentTime("9h30", now)).toBeNull();
  });
});

describe("dayDiff", () => {
  it("counts days across months and DST changes", () => {
    expect(dayDiff("2026-12-31", "2027-01-01")).toBe(1);
    expect(dayDiff("2026-03-01", "2026-04-30")).toBe(60);
    expect(dayDiff("2026-12-20", "2026-12-20")).toBe(0);
  });
});

describe("parseLocalDateTime", () => {
  it("combines date and time inputs in local time", () => {
    expect(parseLocalDateTime("2026-12-20", "08:05")).toEqual(new Date(2026, 11, 20, 8, 5));
  });

  it("rejects incomplete input", () => {
    expect(parseLocalDateTime("", "08:05")).toBeNull();
    expect(parseLocalDateTime("2026-12-20", "")).toBeNull();
  });
});

describe("time labels", () => {
  it("formats time input values with zero padding", () => {
    expect(toTimeInputValue(new Date(2026, 0, 1, 7, 5))).toBe("07:05");
  });

  it("prefixes the day only when not today", () => {
    const now = new Date(2026, 11, 20, 9, 30, 0);
    expect(formatClockLabel(new Date(2026, 11, 20, 8, 0).toISOString(), now)).not.toMatch(/Yesterday/);
    expect(formatClockLabel(new Date(2026, 11, 19, 16, 0).toISOString(), now)).toMatch(/^Yesterday /);
  });
});
