import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { parseLocalDateKey, shiftDateKey, toLocalDateKey } from "./format";

export interface Project {
  id: number;
  name: string;
  color: string;
  archived: boolean;
  createdAt: string;
}

export type TimerStatus = "idle" | "running" | "paused";

export interface ActiveSession {
  projectId: number;
  projectName: string;
  projectColor: string;
  task: string;
  startedAt: string;
  status: TimerStatus;
  elapsedSecs: number;
}

export interface RecentTask {
  projectId: number;
  projectName: string;
  projectColor: string;
  task: string;
}

export interface AppStateSnapshot {
  projects: Project[];
  activeSession: ActiveSession | null;
  recentTasks: RecentTask[];
}

export interface PopoverBootPayload {
  snapshot: AppStateSnapshot;
  tab: string | null;
}

export interface TimeEntry {
  id: number;
  projectId: number;
  projectName: string;
  projectColor: string;
  projectArchived: boolean;
  task: string;
  startedAt: string;
  endedAt: string;
  durationSecs: number;
  localDate: string;
}

export interface ProjectTotal {
  projectId: number;
  projectName: string;
  projectColor: string;
  projectArchived: boolean;
  totalSecs: number;
}

export interface DailyBucket {
  date: string;
  weekday: string;
  totalSecs: number;
}

export interface Report {
  mode: "daily" | "weekly";
  startDate: string;
  endDate: string;
  totalSecs: number;
  byProject: ProjectTotal[];
  byDay: DailyBucket[];
  entries: TimeEntry[];
}

/** Time within an entry's start–end span that was not tracked. */
export function entryPausedSecs(entry: TimeEntry): number {
  const span = Math.floor((Date.parse(entry.endedAt) - Date.parse(entry.startedAt)) / 1000);
  return Math.max(0, span - entry.durationSecs);
}

const isTauriRuntime = () =>
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

// Browser fallback store so `pnpm dev` can also be previewed/tested outside Tauri.
// Lazily instantiated so Tauri production builds allocate nothing for it.
function createBrowserFallback() {
  const today = toLocalDateKey(new Date());
  const yesterday = shiftDateKey(today, -1);
  let nextProjId = 4;
  let nextEntryId = 10;

  const projects: Project[] = [
    { id: 1, name: "Timea", color: "#ea580c", archived: false, createdAt: new Date().toISOString() },
    { id: 2, name: "Client Portal", color: "#2563eb", archived: false, createdAt: new Date().toISOString() },
    { id: 3, name: "Internal Ops", color: "#16a34a", archived: false, createdAt: new Date().toISOString() },
  ];

  const entries: TimeEntry[] = [
    {
      id: 1,
      projectId: 1,
      projectName: "Timea",
      projectColor: "#ea580c",
      projectArchived: false,
      task: "Menu bar tray prototype",
      startedAt: new Date(Date.now() - 5400_000).toISOString(),
      endedAt: new Date(Date.now() - 1800_000).toISOString(),
      durationSecs: 3600,
      localDate: today,
    },
    {
      id: 2,
      projectId: 2,
      projectName: "Client Portal",
      projectColor: "#2563eb",
      projectArchived: false,
      task: "Invoice layout fix",
      startedAt: new Date(Date.now() - 90000_000).toISOString(),
      endedAt: new Date(Date.now() - 86400_000).toISOString(),
      durationSecs: 2700,
      localDate: yesterday,
    },
  ];

  let active: {
    projectId: number;
    task: string;
    startedAt: string;
    accumSecs: number;
    resumedAtMs: number | null;
  } | null = null;

  const snapshotActive = (): ActiveSession | null => {
    if (!active) return null;
    const p = projects.find((x) => x.id === active!.projectId) ?? projects[0];
    const extra = active.resumedAtMs ? Math.max(0, Math.floor((Date.now() - active.resumedAtMs) / 1000)) : 0;
    return {
      projectId: p.id,
      projectName: p.name,
      projectColor: p.color,
      task: active.task,
      startedAt: active.startedAt,
      status: active.resumedAtMs ? "running" : "paused",
      elapsedSecs: active.accumSecs + extra,
    };
  };

  const buildReport = (mode: "daily" | "weekly", dateStr: string): Report => {
    let startDate = dateStr;
    let endDate = dateStr;
    const byDay: DailyBucket[] = [];

    if (mode === "weekly") {
      const dt = parseLocalDateKey(dateStr);
      const day = dt.getDay();
      const diffToMon = (day + 6) % 7;
      dt.setDate(dt.getDate() - diffToMon);
      startDate = toLocalDateKey(dt);
      endDate = shiftDateKey(startDate, 6);
      const labels = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
      for (let i = 0; i < 7; i++) {
        const key = shiftDateKey(startDate, i);
        const total = entries.filter((e) => e.localDate === key).reduce((a, b) => a + b.durationSecs, 0);
        byDay.push({ date: key, weekday: labels[i], totalSecs: total });
      }
    }

    const filtered = entries.filter((e) => e.localDate >= startDate && e.localDate <= endDate);
    const map = new Map<number, ProjectTotal>();
    let totalSecs = 0;
    for (const e of filtered) {
      totalSecs += e.durationSecs;
      const p = projects.find((x) => x.id === e.projectId);
      const existing = map.get(e.projectId);
      if (existing) {
        existing.totalSecs += e.durationSecs;
      } else {
        map.set(e.projectId, {
          projectId: e.projectId,
          projectName: p?.name ?? e.projectName,
          projectColor: p?.color ?? e.projectColor,
          projectArchived: p?.archived ?? e.projectArchived,
          totalSecs: e.durationSecs,
        });
      }
    }

    return {
      mode,
      startDate,
      endDate,
      totalSecs,
      byProject: Array.from(map.values()).sort((a, b) => b.totalSecs - a.totalSecs),
      byDay,
      entries: filtered
        .sort((a, b) => Date.parse(b.startedAt) - Date.parse(a.startedAt))
        .map((e) => {
          const p = projects.find((x) => x.id === e.projectId);
          return {
            ...e,
            projectColor: p?.color ?? e.projectColor,
            projectArchived: p?.archived ?? e.projectArchived,
          };
        }),
    };
  };

  const entrySpanSecs = (startedAt: string, endedAt: string): number => {
    if (Date.parse(endedAt) > Date.now()) throw new Error("End time cannot be in the future");
    const secs = Math.floor((Date.parse(endedAt) - Date.parse(startedAt)) / 1000);
    if (secs <= 0) throw new Error("End time must be after the start time");
    return secs;
  };

  return {
    async getState(): Promise<AppStateSnapshot> {
      const recentSeen = new Set<string>();
      const recentTasks: RecentTask[] = [];
      for (const e of entries) {
        const p = projects.find((x) => x.id === e.projectId);
        if (!p || p.archived) continue;
        const k = `${e.projectId}:${e.task}`;
        if (recentSeen.has(k)) continue;
        recentSeen.add(k);
        recentTasks.push({
          projectId: p.id,
          projectName: p.name,
          projectColor: p.color,
          task: e.task,
        });
        if (recentTasks.length >= 5) break;
      }
      return {
        projects: [...projects].sort((a, b) => Number(a.archived) - Number(b.archived) || a.id - b.id),
        activeSession: snapshotActive(),
        recentTasks,
      };
    },
    async createProject(name: string, color: string): Promise<Project> {
      const p: Project = {
        id: nextProjId++,
        name: name.trim(),
        color,
        archived: false,
        createdAt: new Date().toISOString(),
      };
      projects.push(p);
      return p;
    },
    async setProjectArchived(id: number, archived: boolean): Promise<void> {
      const p = projects.find((x) => x.id === id);
      if (p) p.archived = archived;
    },
    async setProjectColor(id: number, color: string): Promise<void> {
      const p = projects.find((x) => x.id === id);
      if (p) p.color = color;
    },
    async startTask(projectId: number, task: string, startedAt?: string): Promise<ActiveSession> {
      const startMs = startedAt ? Date.parse(startedAt) : Date.now();
      if (startMs > Date.now()) throw new Error("Start time cannot be in the future");
      active = {
        projectId,
        task: task.trim() || "General work",
        startedAt: new Date(startMs).toISOString(),
        accumSecs: 0,
        resumedAtMs: startMs,
      };
      return snapshotActive()!;
    },
    async togglePause(): Promise<ActiveSession | null> {
      if (!active) return null;
      if (active.resumedAtMs) {
        active.accumSecs += Math.max(0, Math.floor((Date.now() - active.resumedAtMs) / 1000));
        active.resumedAtMs = null;
      } else {
        active.resumedAtMs = Date.now();
      }
      return snapshotActive();
    },
    async setStartTime(startedAt: string): Promise<ActiveSession | null> {
      if (!active) return null;
      const deltaSecs = Math.round((Date.parse(active.startedAt) - Date.parse(startedAt)) / 1000);
      if (Date.parse(startedAt) > Date.now()) throw new Error("Start time cannot be in the future");
      active.startedAt = new Date(startedAt).toISOString();
      active.accumSecs = Math.max(0, active.accumSecs + deltaSecs);
      return snapshotActive();
    },
    async finishTask(endedAt?: string): Promise<TimeEntry | null> {
      const snap = snapshotActive();
      if (!snap) return null;
      const p = projects.find((x) => x.id === snap.projectId)!;
      const endMs = endedAt ? Date.parse(endedAt) : Date.now();
      const spanSecs = Math.floor((endMs - Date.parse(snap.startedAt)) / 1000);
      if (spanSecs <= 0) throw new Error("End time must be after the start time");
      const entry: TimeEntry = {
        id: nextEntryId++,
        projectId: snap.projectId,
        projectName: snap.projectName,
        projectColor: snap.projectColor,
        projectArchived: p.archived,
        task: snap.task,
        startedAt: snap.startedAt,
        endedAt: new Date(endMs).toISOString(),
        durationSecs: Math.max(1, Math.min(snap.elapsedSecs, spanSecs)),
        localDate: toLocalDateKey(new Date()),
      };
      entries.unshift(entry);
      active = null;
      return entry;
    },
    async discardTask(): Promise<void> {
      active = null;
    },
    async addEntry(projectId: number, task: string, startedAt: string, endedAt: string): Promise<TimeEntry> {
      const durationSecs = entrySpanSecs(startedAt, endedAt);
      const p = projects.find((x) => x.id === projectId)!;
      const entry: TimeEntry = {
        id: nextEntryId++,
        projectId,
        projectName: p.name,
        projectColor: p.color,
        projectArchived: p.archived,
        task: task.trim() || "General work",
        startedAt,
        endedAt,
        durationSecs,
        localDate: toLocalDateKey(new Date(startedAt)),
      };
      entries.unshift(entry);
      return entry;
    },
    async updateEntryTimes(id: number, startedAt: string, endedAt: string): Promise<TimeEntry> {
      const spanSecs = entrySpanSecs(startedAt, endedAt);
      const entry = entries.find((e) => e.id === id);
      if (!entry) throw new Error("This session no longer exists");
      const durationSecs = spanSecs - entryPausedSecs(entry);
      if (durationSecs <= 0) throw new Error("Session must be longer than its paused time");
      return Object.assign(entry, {
        startedAt,
        endedAt,
        durationSecs,
        localDate: toLocalDateKey(new Date(startedAt)),
      });
    },
    async deleteEntry(id: number): Promise<void> {
      const idx = entries.findIndex((e) => e.id === id);
      if (idx >= 0) entries.splice(idx, 1);
    },
    async getDailyReport(date: string): Promise<Report> {
      return buildReport("daily", date);
    },
    async getWeeklyReport(date: string): Promise<Report> {
      return buildReport("weekly", date);
    },
    async hideWindow(): Promise<void> {},
    async quitApp(): Promise<void> {},
  };
}

let fallbackInstance: ReturnType<typeof createBrowserFallback> | null = null;
const getFallback = () => (fallbackInstance ??= createBrowserFallback());

export const api = {
  popoverBoot: async (): Promise<PopoverBootPayload> =>
    isTauriRuntime()
      ? invoke("popover_boot")
      : { snapshot: await getFallback().getState(), tab: null },

  popoverReady: (): Promise<void> =>
    isTauriRuntime() ? invoke("popover_ready") : Promise.resolve(),

  getState: (): Promise<AppStateSnapshot> =>
    isTauriRuntime() ? invoke("get_state") : getFallback().getState(),

  createProject: (name: string, color: string): Promise<Project> =>
    isTauriRuntime()
      ? invoke("create_project", { name, color })
      : getFallback().createProject(name, color),

  setProjectArchived: (id: number, archived: boolean): Promise<void> =>
    isTauriRuntime()
      ? invoke("set_project_archived", { id, archived })
      : getFallback().setProjectArchived(id, archived),

  setProjectColor: (id: number, color: string): Promise<void> =>
    isTauriRuntime()
      ? invoke("set_project_color", { id, color })
      : getFallback().setProjectColor(id, color),

  /** Start a timer, optionally as of an earlier start time (ISO 8601). */
  startTask: (projectId: number, task: string, startedAt?: string): Promise<ActiveSession> =>
    isTauriRuntime()
      ? invoke("start_task", { projectId, task, startedAt: startedAt ?? null })
      : getFallback().startTask(projectId, task, startedAt),

  togglePause: (): Promise<ActiveSession | null> =>
    isTauriRuntime() ? invoke("toggle_pause") : getFallback().togglePause(),

  setStartTime: (startedAt: string): Promise<ActiveSession | null> =>
    isTauriRuntime()
      ? invoke("set_start_time", { startedAt })
      : getFallback().setStartTime(startedAt),

  /** Finish the active timer, optionally as of an earlier end time (ISO 8601). */
  finishTask: (endedAt?: string): Promise<TimeEntry | null> =>
    isTauriRuntime()
      ? invoke("finish_task", { endedAt: endedAt ?? null })
      : getFallback().finishTask(endedAt),

  discardTask: (): Promise<void> =>
    isTauriRuntime() ? invoke("discard_task") : getFallback().discardTask(),

  /** Log a full session after the fact (ISO 8601 times). */
  addEntry: (projectId: number, task: string, startedAt: string, endedAt: string): Promise<TimeEntry> =>
    isTauriRuntime()
      ? invoke("add_entry", { projectId, task, startedAt, endedAt })
      : getFallback().addEntry(projectId, task, startedAt, endedAt),

  /** Change a logged session's start and end (ISO 8601); paused time is kept. */
  updateEntryTimes: (id: number, startedAt: string, endedAt: string): Promise<TimeEntry> =>
    isTauriRuntime()
      ? invoke("update_entry_times", { id, startedAt, endedAt })
      : getFallback().updateEntryTimes(id, startedAt, endedAt),

  deleteEntry: (id: number): Promise<void> =>
    isTauriRuntime() ? invoke("delete_entry", { id }) : getFallback().deleteEntry(id),

  getDailyReport: (date: string): Promise<Report> =>
    isTauriRuntime()
      ? invoke("get_daily_report", { date })
      : getFallback().getDailyReport(date),

  getWeeklyReport: (date: string): Promise<Report> =>
    isTauriRuntime()
      ? invoke("get_weekly_report", { date })
      : getFallback().getWeeklyReport(date),

  hideWindow: (): Promise<void> =>
    isTauriRuntime() ? invoke("hide_window") : getFallback().hideWindow(),

  quitApp: (): Promise<void> =>
    isTauriRuntime() ? invoke("quit_app") : getFallback().quitApp(),

  onTimerTick: async (cb: (elapsedSecs: number) => void): Promise<UnlistenFn> => {
    if (!isTauriRuntime()) {
      const id = window.setInterval(async () => {
        if (document.hidden) return;
        const s = await getFallback().getState();
        if (s.activeSession && s.activeSession.status === "running") {
          cb(s.activeSession.elapsedSecs);
        }
      }, 1000);
      return () => window.clearInterval(id);
    }
    return listen<number>("timer-tick", (event) => cb(event.payload));
  },

  onStateChanged: async (cb: () => void): Promise<UnlistenFn> => {
    if (!isTauriRuntime()) return () => {};
    return listen("state-changed", () => cb());
  },

  onPopoverOpen: async (cb: (tab: string) => void): Promise<UnlistenFn> => {
    if (!isTauriRuntime()) return () => {};
    return listen<string>("popover-open", (event) => cb(event.payload));
  },
};
