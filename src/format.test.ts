import { describe, expect, it } from "vitest";
import {
  formatDurationHuman,
  formatShortDate,
  formatTimerHms,
  shiftDateKey,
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
