import { describe, expect, it } from "vitest";
import type { Report, TimeEntry } from "./api";
import { dailyProjectSegments } from "./report";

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
