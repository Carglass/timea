import type { Report } from "./api";

export interface DaySegment {
  projectId: number;
  projectName: string;
  color: string;
  secs: number;
}

/**
 * Returns a copy of `report` restricted to a single project, recalculating
 * totals, project breakdown, and weekly daily buckets. Returns `report` as-is
 * when `projectId` is `null`.
 */
export function filterReportByProject(report: Report, projectId: number | null): Report {
  if (projectId === null) return report;

  const entries = report.entries.filter((e) => e.projectId === projectId);
  const totalSecs = entries.reduce((sum, e) => sum + e.durationSecs, 0);
  const byProject = report.byProject.filter((p) => p.projectId === projectId);

  const dayTotals = new Map<string, number>();
  for (const e of entries) {
    dayTotals.set(e.localDate, (dayTotals.get(e.localDate) ?? 0) + e.durationSecs);
  }
  const byDay = report.byDay.map((d) => ({
    ...d,
    totalSecs: dayTotals.get(d.date) ?? 0,
  }));

  return {
    ...report,
    totalSecs,
    byProject,
    byDay,
    entries,
  };
}

/**
 * Splits each day of a weekly report into per-project segments, ordered like
 * `report.byProject` (largest first) so colors stack consistently across days.
 */
export function dailyProjectSegments(report: Report): Map<string, DaySegment[]> {
  const order = new Map(report.byProject.map((p, i) => [p.projectId, i]));
  const colors = new Map(report.byProject.map((p) => [p.projectId, p.projectColor]));
  const byDay = new Map<string, Map<number, DaySegment>>();

  for (const e of report.entries) {
    let day = byDay.get(e.localDate);
    if (!day) byDay.set(e.localDate, (day = new Map()));
    const seg = day.get(e.projectId);
    if (seg) seg.secs += e.durationSecs;
    else
      day.set(e.projectId, {
        projectId: e.projectId,
        projectName: e.projectName,
        color: colors.get(e.projectId) ?? e.projectColor,
        secs: e.durationSecs,
      });
  }

  const rank = (id: number) => order.get(id) ?? Number.MAX_SAFE_INTEGER;
  const result = new Map<string, DaySegment[]>();
  for (const [date, segs] of byDay) {
    result.set(
      date,
      [...segs.values()].filter((s) => s.secs > 0).sort((a, b) => rank(a.projectId) - rank(b.projectId)),
    );
  }
  return result;
}
