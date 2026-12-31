import { describe, expect, it } from "vitest";
import type { Report, TimeEntry } from "./api";
import { dailyProjectSegments, filterReportByProject } from "./report";

const entry = (id: number, projectId: number, localDate: string, durationSecs: number): TimeEntry => ({
  id,
  projectId,
  projectName: `P${projectId}`,
  projectColor: `#00000${projectId}`,
  projectArchived: false,
  task: "",
  startedAt: "",
  endedAt: "",
  durationSecs,
  localDate,
});

describe("dailyProjectSegments", () => {
  it("groups entries per day and project, ordered like byProject", () => {
    const report: Report = {
      mode: "weekly",
      startDate: "2026-12-14",
      endDate: "2026-12-20",
      totalSecs: 100,
      byProject: [
        { projectId: 2, projectName: "P2", projectColor: "#222", projectArchived: false, totalSecs: 70 },
        { projectId: 1, projectName: "P1", projectColor: "#111", projectArchived: false, totalSecs: 30 },
      ],
      byDay: [],
      entries: [
        entry(1, 1, "2026-12-19", 10),
        entry(2, 2, "2026-12-19", 40),
        entry(3, 1, "2026-12-19", 20),
        entry(4, 2, "2026-12-20", 30),
      ],
    };
    const segs = dailyProjectSegments(report);
    expect(segs.get("2026-12-19")).toEqual([
      { projectId: 2, projectName: "P2", color: "#222", secs: 40 },
      { projectId: 1, projectName: "P1", color: "#111", secs: 30 },
    ]);
    expect(segs.get("2026-12-20")).toEqual([{ projectId: 2, projectName: "P2", color: "#222", secs: 30 }]);
    expect(segs.get("2026-12-14")).toBeUndefined();
  });
});

describe("filterReportByProject", () => {
  const weeklyReport: Report = {
    mode: "weekly",
    startDate: "2026-12-14",
    endDate: "2026-12-20",
    totalSecs: 100,
    byProject: [
      { projectId: 2, projectName: "P2", projectColor: "#222", projectArchived: false, totalSecs: 70 },
      { projectId: 1, projectName: "P1", projectColor: "#111", projectArchived: true, totalSecs: 30 },
    ],
    byDay: [
      { date: "2026-12-14", weekday: "Mon", totalSecs: 0 },
      { date: "2026-12-15", weekday: "Tue", totalSecs: 0 },
      { date: "2026-12-16", weekday: "Wed", totalSecs: 0 },
      { date: "2026-12-17", weekday: "Thu", totalSecs: 0 },
      { date: "2026-12-18", weekday: "Fri", totalSecs: 0 },
      { date: "2026-12-19", weekday: "Sat", totalSecs: 70 },
      { date: "2026-12-20", weekday: "Sun", totalSecs: 30 },
    ],
    entries: [
      entry(1, 1, "2026-12-19", 10),
      entry(2, 2, "2026-12-19", 40),
      entry(3, 1, "2026-12-19", 20),
      entry(4, 2, "2026-12-20", 30),
    ],
  };

  it("returns the original report when projectId is null", () => {
    expect(filterReportByProject(weeklyReport, null)).toBe(weeklyReport);
  });

  it("filters entries, totals, byProject, and weekly byDay buckets", () => {
    const filtered = filterReportByProject(weeklyReport, 1);
    expect(filtered.totalSecs).toBe(30);
    expect(filtered.byProject).toEqual([
      { projectId: 1, projectName: "P1", projectColor: "#111", projectArchived: true, totalSecs: 30 },
    ]);
    expect(filtered.entries.map((e) => e.id)).toEqual([1, 3]);
    expect(filtered.byDay.find((d) => d.date === "2026-12-19")?.totalSecs).toBe(30);
    expect(filtered.byDay.find((d) => d.date === "2026-12-20")?.totalSecs).toBe(0);

    const segs = dailyProjectSegments(filtered);
    expect(segs.get("2026-12-19")).toEqual([{ projectId: 1, projectName: "P1", color: "#111", secs: 30 }]);
    expect(segs.get("2026-12-20")).toBeUndefined();
  });

  it("returns an empty filtered report when the project has no entries in the period", () => {
    const filtered = filterReportByProject(weeklyReport, 99);
    expect(filtered.totalSecs).toBe(0);
    expect(filtered.byProject).toEqual([]);
    expect(filtered.entries).toEqual([]);
    expect(filtered.byDay).toHaveLength(7);
    expect(filtered.byDay.every((d) => d.totalSecs === 0)).toBe(true);
  });

  it("filters a daily report without adding weekly buckets", () => {
    const dailyReport: Report = {
      mode: "daily",
      startDate: "2026-12-19",
      endDate: "2026-12-19",
      totalSecs: 70,
      byProject: [
        { projectId: 2, projectName: "P2", projectColor: "#222", projectArchived: false, totalSecs: 40 },
        { projectId: 1, projectName: "P1", projectColor: "#111", projectArchived: false, totalSecs: 30 },
      ],
      byDay: [],
      entries: [entry(1, 1, "2026-12-19", 10), entry(2, 2, "2026-12-19", 40), entry(3, 1, "2026-12-19", 20)],
    };

    const filtered = filterReportByProject(dailyReport, 2);
    expect(filtered.totalSecs).toBe(40);
    expect(filtered.byDay).toEqual([]);
    expect(filtered.entries.map((e) => e.id)).toEqual([2]);
    expect(filtered.byProject).toEqual([
      { projectId: 2, projectName: "P2", projectColor: "#222", projectArchived: false, totalSecs: 40 },
    ]);
  });
});
