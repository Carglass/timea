import "./styles.css";
import { api, type AppStateSnapshot, type Report } from "./api";
import {
  escapeHtml,
  formatClockLabel,
  formatClockRange,
  formatDurationHuman,
  formatShortDate,
  formatTimerHms,
  formatWeekRange,
  resolveRecentTime,
  shiftDateKey,
  toLocalDateKey,
  toTimeInputValue,
} from "./format";
import { dailyProjectSegments } from "./report";

const COLOR_PALETTE = [
  "#ea580c",
  "#2563eb",
  "#16a34a",
  "#9333ea",
  "#db2777",
  "#0891b2",
  "#ca8a04",
  "#4f46e5",
];

type TabId = "timer" | "projects" | "reports";

/** Which timestamp of the active session is being corrected inline. */
type TimeEdit = "start" | "end" | null;

interface UiState {
  tab: TabId;
  snapshot: AppStateSnapshot;
  selectedProjectId: number | null;
  taskDraft: string;
  newProjectName: string;
  newProjectColorIdx: number;
  showArchived: boolean;
  reportMode: "daily" | "weekly";
  reportDate: string;
  report: Report | null;
  toast: string;
  timeEdit: TimeEdit;
  timeDraft: string;
}

const ui: UiState = {
  tab: "timer",
  snapshot: { projects: [], activeSession: null, recentTasks: [] },
  selectedProjectId: null,
  taskDraft: "",
  newProjectName: "",
  newProjectColorIdx: 1,
  showArchived: false,
  reportMode: "daily",
  reportDate: toLocalDateKey(new Date()),
  report: null,
  toast: "",
  timeEdit: null,
  timeDraft: "",
};

let toastTimer: number | null = null;
let refreshInFlight: Promise<void> | null = null;
let refreshQueued = false;

const root = document.getElementById("app")!;
let bodyEl: HTMLElement;
let footerStatusEl: HTMLElement;
let navButtons: NodeListOf<HTMLButtonElement>;

function isTabId(value: string | null | undefined): value is TabId {
  return value === "timer" || value === "projects" || value === "reports";
}

function clearToastTimer() {
  if (toastTimer !== null) {
    window.clearTimeout(toastTimer);
    toastTimer = null;
  }
}

function setToast(message: string) {
  ui.toast = message;
  footerStatusEl.textContent = message;
  footerStatusEl.classList.add("footer-toast");
  clearToastTimer();
  toastTimer = window.setTimeout(() => {
    ui.toast = "";
    toastTimer = null;
    footerStatusEl.textContent = "Esc to close";
    footerStatusEl.classList.remove("footer-toast");
  }, 2400);
}

function applySnapshot(snapshot: AppStateSnapshot) {
  ui.snapshot = snapshot;
  const activeProjects = snapshot.projects.filter((p) => !p.archived);
  if (
    ui.selectedProjectId === null ||
    !activeProjects.some((p) => p.id === ui.selectedProjectId)
  ) {
    ui.selectedProjectId = activeProjects[0]?.id ?? null;
  }
}

async function loadReport() {
  ui.report =
    ui.reportMode === "daily"
      ? await api.getDailyReport(ui.reportDate)
      : await api.getWeeklyReport(ui.reportDate);
}

async function refreshState(): Promise<void> {
  if (refreshInFlight) {
    refreshQueued = true;
    return refreshInFlight;
  }
  refreshInFlight = (async () => {
    do {
      refreshQueued = false;
      applySnapshot(await api.getState());
      if (ui.tab === "reports") {
        await loadReport();
      }
      render();
    } while (refreshQueued);
  })().finally(() => {
    refreshInFlight = null;
  });
  return refreshInFlight;
}

function updateLiveTimerDom(elapsedSecs: number) {
  if (ui.snapshot.activeSession) {
    ui.snapshot.activeSession.elapsedSecs = elapsedSecs;
  }
  const el = document.getElementById("bigTimer");
  if (el) {
    el.textContent = formatTimerHms(elapsedSecs);
  }
}

async function handleStartTask() {
  if (ui.selectedProjectId === null) {
    setToast("Create an active project first");
    return;
  }
  try {
    const session = await api.startTask(ui.selectedProjectId, ui.taskDraft);
    ui.taskDraft = "";
    ui.snapshot.activeSession = session;
    render();
  } catch (err) {
    setToast(String(err));
  }
}

async function handleTogglePause() {
  try {
    ui.snapshot.activeSession = await api.togglePause();
    render();
  } catch (err) {
    setToast(String(err));
  }
}

function openTimeEdit(kind: Exclude<TimeEdit, null>) {
  const active = ui.snapshot.activeSession;
  if (!active) return;
  ui.timeEdit = kind;
  ui.timeDraft = toTimeInputValue(kind === "start" ? new Date(active.startedAt) : new Date());
  render();
  const input = document.getElementById("timeEditInput") as HTMLInputElement | null;
  input?.focus();
}

function closeTimeEdit() {
  ui.timeEdit = null;
  ui.timeDraft = "";
  render();
}

async function handleSaveTimeEdit() {
  const at = resolveRecentTime(ui.timeDraft, new Date());
  if (!at) {
    setToast("Enter a time like 09:30");
    return;
  }
  if (ui.timeEdit === "end") {
    await handleFinishTask(at.toISOString());
    return;
  }
  try {
    ui.snapshot.activeSession = await api.setStartTime(at.toISOString());
    ui.timeEdit = null;
    render();
    setToast(`Start moved to ${formatClockLabel(at.toISOString())}`);
  } catch (err) {
    setToast(String(err));
  }
}

async function handleFinishTask(endedAt?: string) {
  try {
    const entry = await api.finishTask(endedAt);
    ui.timeEdit = null;
    ui.tab = "reports";
    ui.reportMode = "daily";
    ui.reportDate = toLocalDateKey(new Date());
    await refreshState();
    if (entry) {
      setToast(`Logged ${formatDurationHuman(entry.durationSecs)}`);
    }
  } catch (err) {
    setToast(String(err));
  }
}

async function handleDiscardTask() {
  try {
    await api.discardTask();
    ui.snapshot.activeSession = null;
    render();
    setToast("Session discarded");
  } catch (err) {
    setToast(String(err));
  }
}

async function handleCreateProject() {
  const name = ui.newProjectName.trim();
  if (!name) return;
  try {
    const color = COLOR_PALETTE[ui.newProjectColorIdx % COLOR_PALETTE.length];
    const proj = await api.createProject(name, color);
    ui.newProjectName = "";
    ui.newProjectColorIdx = (ui.newProjectColorIdx + 1) % COLOR_PALETTE.length;
    ui.selectedProjectId = proj.id;
    await refreshState();
    setToast(`Added "${proj.name}"`);
  } catch (err) {
    setToast(String(err));
  }
}

function renderTimerTab(): string {
  const active = ui.snapshot.activeSession;
  if (active) {
    const isRunning = active.status === "running";
    const editing = ui.timeEdit;
    const editRow = editing
      ? `
        <div class="time-edit">
          <label class="time-edit-label" for="timeEditInput">${editing === "start" ? "Started at" : "Finished at"}</label>
          <input id="timeEditInput" class="input time-input" type="time" value="${escapeHtml(ui.timeDraft)}" />
          <button type="button" class="btn-secondary" id="btnSaveTime">${editing === "start" ? "Save" : "Log"}</button>
          <button type="button" class="mini-btn" id="btnCancelTime">Cancel</button>
        </div>`
      : "";
    return `
      <div class="active-card">
        <div class="active-top">
          <span class="proj-left">
            <span class="dot" style="background:${escapeHtml(active.projectColor)}"></span>
            <span class="proj-name">${escapeHtml(active.projectName)}</span>
          </span>
          <span class="status-pill ${isRunning ? "running" : "paused"}">${isRunning ? "Running" : "Paused"}</span>
        </div>
        <div class="active-task">${escapeHtml(active.task)}</div>
        <div class="big-timer" id="bigTimer">${formatTimerHms(active.elapsedSecs)}</div>
        <button type="button" class="mini-btn started-btn" id="btnEditStart" title="Change when this timer started">
          Started ${escapeHtml(formatClockLabel(active.startedAt))} ✎
        </button>
      </div>
      ${editRow}
      <div class="btn-row">
        <button class="btn-secondary" id="btnTogglePause" type="button">
          ${isRunning ? "❚❚ Pause" : "▶ Resume"}
        </button>
        <button class="btn-primary" id="btnFinish" type="button">✓ Finish</button>
      </div>
      <div class="secondary-actions">
        <button class="mini-btn" id="btnFinishEarlier" type="button" title="Forgot to stop? Log it as ending earlier">
          Finish at an earlier time…
        </button>
        <button class="btn-danger-ghost" id="btnDiscard" type="button">Discard session</button>
      </div>
    `;
  }

  const activeProjects = ui.snapshot.projects.filter((p) => !p.archived);
  const recent = ui.snapshot.recentTasks;

  return `
    <div>
      <span class="section-label">Project</span>
      ${
        activeProjects.length === 0
          ? `<div class="empty-state">No active projects. Add or restore one in Projects.</div>`
          : `<div class="project-list">
              ${activeProjects
                .map(
                  (p) => `
                <button type="button" class="project-item ${p.id === ui.selectedProjectId ? "selected" : ""}" data-select-project="${p.id}">
                  <span class="proj-left">
                    <span class="dot" style="background:${escapeHtml(p.color)}"></span>
                    <span class="proj-name">${escapeHtml(p.name)}</span>
                  </span>
                  ${p.id === ui.selectedProjectId ? '<span class="check">✓</span>' : ""}
                </button>`
                )
                .join("")}
            </div>`
      }
    </div>
    <div>
      <label class="section-label" for="taskInput">Task</label>
      <input
        id="taskInput"
        class="input"
        type="text"
        placeholder="What are you working on?"
        value="${escapeHtml(ui.taskDraft)}"
        autocomplete="off"
      />
    </div>
    <button class="btn-primary" id="btnStart" type="button" ${activeProjects.length === 0 ? "disabled" : ""}>
      ▶ Start Timer
    </button>
    ${
      recent.length > 0
        ? `<div>
            <span class="section-label">Recent</span>
            <div class="recent-list">
              ${recent
                .slice(0, 3)
                .map(
                  (r, i) => `
                <button type="button" class="recent-chip" data-recent-idx="${i}">
                  <span class="proj-left">
                    <span class="dot" style="background:${escapeHtml(r.projectColor)}"></span>
                    <span class="proj-name">${escapeHtml(r.task)}</span>
                  </span>
                  <span class="recent-proj">${escapeHtml(r.projectName)}</span>
                </button>`
                )
                .join("")}
            </div>
          </div>`
        : ""
    }
  `;
}

function renderProjectsTab(): string {
  const active = ui.snapshot.projects.filter((p) => !p.archived);
  const archived = ui.snapshot.projects.filter((p) => p.archived);
  const swatchColor = COLOR_PALETTE[ui.newProjectColorIdx % COLOR_PALETTE.length];

  return `
    <div>
      <span class="section-label">Add Project</span>
      <div class="add-row">
        <button type="button" class="color-btn" id="btnCycleColor" title="Change project color">
          <span class="dot" style="width:12px;height:12px;background:${swatchColor}"></span>
        </button>
        <input
          id="newProjInput"
          class="input"
          type="text"
          placeholder="New project name..."
          value="${escapeHtml(ui.newProjectName)}"
          autocomplete="off"
        />
        <button type="button" class="btn-secondary" id="btnAddProject" style="white-space:nowrap;">+ Add</button>
      </div>
    </div>
    <div>
      <span class="section-label">Active (${active.length})</span>
      <div class="project-list" style="max-height:172px;">
        ${
          active.length === 0
            ? `<div class="empty-state">No active projects</div>`
            : active
                .map(
                  (p) => `
              <div class="manage-row">
                <span class="proj-left">
                  <span class="dot" style="background:${escapeHtml(p.color)}"></span>
                  <span class="proj-name">${escapeHtml(p.name)}</span>
                </span>
                <button type="button" class="mini-btn" data-archive="${p.id}">Archive</button>
              </div>`
                )
                .join("")
        }
      </div>
    </div>
    <div>
      <button type="button" class="mini-btn" id="btnToggleArchived" style="padding-left:0;">
        ${ui.showArchived ? "▾" : "▸"} Archived (${archived.length})
      </button>
      ${
        ui.showArchived
          ? `<div class="project-list" style="margin-top:5px;max-height:110px;">
              ${
                archived.length === 0
                  ? `<div class="empty-state">No archived projects</div>`
                  : archived
                      .map(
                        (p) => `
                    <div class="manage-row archived">
                      <span class="proj-left">
                        <span class="dot" style="background:${escapeHtml(p.color)}"></span>
                        <span class="proj-name">${escapeHtml(p.name)}</span>
                      </span>
                      <button type="button" class="mini-btn" data-restore="${p.id}">Restore</button>
                    </div>`
                      )
                      .join("")
              }
            </div>`
          : ""
      }
    </div>
  `;
}

function renderReportsTab(): string {
  const report = ui.report;
  const isDaily = ui.reportMode === "daily";
  const today = toLocalDateKey(new Date());
  const periodText = report
    ? isDaily
      ? formatShortDate(report.startDate, today)
      : formatWeekRange(report.startDate, report.endDate)
    : formatShortDate(ui.reportDate, today);

  const isFutureBlocked = report ? report.endDate >= today : ui.reportDate >= today;

  const weekChartHtml =
    !isDaily && report && report.byDay.length === 7
      ? (() => {
          const maxSecs = Math.max(1, ...report.byDay.map((d) => d.totalSecs));
          const segmentsByDay = dailyProjectSegments(report);
          return `
            <div class="week-chart">
              ${report.byDay
                .map((d) => {
                  const pct = d.totalSecs > 0 ? Math.max(8, Math.round((d.totalSecs / maxSecs) * 100)) : 0;
                  const segs = segmentsByDay.get(d.date) ?? [];
                  const segSum = segs.reduce((a, s) => a + s.secs, 0);
                  const title = [
                    `${d.date}: ${formatDurationHuman(d.totalSecs)}`,
                    ...segs.map((s) => `${s.projectName}: ${formatDurationHuman(s.secs)}`),
                  ].join("\n");
                  const segHtml = segs
                    .map(
                      (s) =>
                        `<div class="week-bar-seg" style="flex-grow:${segSum > 0 ? s.secs / segSum : 0};background:${escapeHtml(s.color)}"></div>`,
                    )
                    .join("");
                  return `
                    <div class="week-col" title="${escapeHtml(title)}">
                      <div class="week-bar-track">
                        <div class="week-bar-fill" style="height:${pct}%">${segHtml}</div>
                      </div>
                      <span class="week-day-lbl">${d.weekday}</span>
                    </div>`;
                })
                .join("")}
            </div>`;
        })()
      : "";

  return `
    <div class="report-toolbar">
      <div class="tabs">
        <button type="button" class="tab-btn ${isDaily ? "active" : ""}" data-report-mode="daily">Daily</button>
        <button type="button" class="tab-btn ${!isDaily ? "active" : ""}" data-report-mode="weekly">Weekly</button>
      </div>
      <div class="stepper">
        <button type="button" class="step-btn" id="btnPrevPeriod" title="Previous">‹</button>
        <div class="date-picker-wrap" title="Pick a date">
          <span class="period-btn">${escapeHtml(periodText)}</span>
          <input id="reportDateInput" class="hidden-date-input" type="date" value="${ui.reportDate}" max="${today}" />
        </div>
        <button type="button" class="step-btn" id="btnNextPeriod" title="Next" ${isFutureBlocked ? "disabled" : ""}>›</button>
      </div>
    </div>

    ${
      !report
        ? `<div class="empty-state">Loading report…</div>`
        : `
      <div class="summary-card">
        <div class="summary-top">
          <span class="section-label" style="margin:0;">Total Tracked</span>
          <span class="total-val">${formatDurationHuman(report.totalSecs)}</span>
        </div>
        <div class="stacked-bar">
          ${
            report.totalSecs > 0
              ? report.byProject
                  .map(
                    (g) =>
                      `<div class="bar-seg" style="width:${(g.totalSecs / report.totalSecs) * 100}%;background:${escapeHtml(g.projectColor)}"></div>`
                  )
                  .join("")
              : ""
          }
        </div>
        ${weekChartHtml}
        ${
          report.byProject.length > 0
            ? `<div class="breakdown">
                ${report.byProject
                  .map(
                    (g) => `
                  <div class="breakdown-row">
                    <span class="proj-left">
                      <span class="dot" style="background:${escapeHtml(g.projectColor)}"></span>
                      <span class="proj-name">${escapeHtml(g.projectName)}${
                      g.projectArchived ? ' <em style="opacity:0.6">(archived)</em>' : ""
                    }</span>
                    </span>
                    <span class="mono-dur">${formatDurationHuman(g.totalSecs)}</span>
                  </div>`
                  )
                  .join("")}
              </div>`
            : ""
        }
      </div>

      <div>
        <span class="section-label">Entries (${report.entries.length})</span>
        ${
          report.entries.length === 0
            ? `<div class="empty-state">No tasks logged for this period</div>`
            : `<div class="entry-list">
                ${report.entries
                  .map((e) => {
                    const range = formatClockRange(e.startedAt, e.endedAt);
                    return `
                      <div class="entry-row">
                        <div class="entry-main">
                          <div class="entry-task">${escapeHtml(e.task)}</div>
                          <div class="entry-meta">
                            <span class="dot" style="width:6px;height:6px;background:${escapeHtml(e.projectColor)}"></span>
                            <span>${escapeHtml(e.projectName)}</span>
                            ${!isDaily ? `<span>· ${escapeHtml(formatShortDate(e.localDate, today))}</span>` : ""}
                            ${range ? `<span>· ${escapeHtml(range)}</span>` : ""}
                          </div>
                        </div>
                        <div class="entry-right">
                          <span class="mono-dur">${formatDurationHuman(e.durationSecs)}</span>
                          <button type="button" class="del-btn" data-delete-entry="${e.id}" title="Delete entry">×</button>
                        </div>
                      </div>`;
                  })
                  .join("")}
              </div>`
        }
      </div>`
    }
  `;
}

/** Mount the static header/main/footer shell once and bind delegated listeners. */
function mountShell() {
  root.innerHTML = `
    <header class="header" data-tauri-drag-region>
      <div class="brand" data-tauri-drag-region>
        <svg width="20" height="20" viewBox="0 0 64 64" aria-hidden="true">
          <rect width="64" height="64" rx="14" fill="#ea580c"/>
          <text x="32" y="32" dy="0.35em" text-anchor="middle" font-family="ui-sans-serif, system-ui, -apple-system, sans-serif" font-size="34" font-weight="700" fill="#ffffff">T</text>
        </svg>
        <span>Timea</span>
      </div>
      <nav class="tabs" role="tablist">
        <button type="button" class="tab-btn" data-tab="timer">Timer</button>
        <button type="button" class="tab-btn" data-tab="projects">Projects</button>
        <button type="button" class="tab-btn" data-tab="reports">Reports</button>
      </nav>
    </header>
    <main class="body" id="mainBody"></main>
    <footer class="footer">
      <span id="footerStatus">Esc to close</span>
      <button type="button" class="mini-btn" id="btnQuit">Quit</button>
    </footer>
  `;

  bodyEl = document.getElementById("mainBody")!;
  footerStatusEl = document.getElementById("footerStatus")!;
  navButtons = root.querySelectorAll<HTMLButtonElement>("[data-tab]");

  root.addEventListener("click", (e) => {
    const target = (e.target as HTMLElement | null)?.closest<HTMLElement>(
      "button, [data-tab], [data-select-project], [data-recent-idx], [data-archive], [data-restore], [data-report-mode], [data-delete-entry]"
    );
    if (!target) return;

    if (target.dataset.tab) {
      const nextTab = target.dataset.tab as TabId;
      ui.tab = nextTab;
      if (nextTab === "reports") {
        void loadReport().then(render);
      } else {
        ui.report = null;
        render();
      }
      return;
    }

    if (target.id === "btnQuit") {
      void api.quitApp();
      return;
    }

    if (target.dataset.selectProject) {
      ui.selectedProjectId = Number(target.dataset.selectProject);
      render();
      document.getElementById("taskInput")?.focus();
      return;
    }

    if (target.id === "btnStart") {
      void handleStartTask();
      return;
    }

    if (target.dataset.recentIdx !== undefined) {
      const item = ui.snapshot.recentTasks[Number(target.dataset.recentIdx)];
      if (!item) return;
      ui.selectedProjectId = item.projectId;
      ui.taskDraft = item.task;
      void handleStartTask();
      return;
    }

    if (target.id === "btnTogglePause") {
      void handleTogglePause();
      return;
    }

    if (target.id === "btnFinish") {
      void handleFinishTask();
      return;
    }

    if (target.id === "btnEditStart") {
      openTimeEdit("start");
      return;
    }

    if (target.id === "btnFinishEarlier") {
      openTimeEdit("end");
      return;
    }

    if (target.id === "btnSaveTime") {
      void handleSaveTimeEdit();
      return;
    }

    if (target.id === "btnCancelTime") {
      closeTimeEdit();
      return;
    }

    if (target.id === "btnDiscard") {
      void handleDiscardTask();
      return;
    }

    if (target.id === "btnCycleColor") {
      ui.newProjectColorIdx = (ui.newProjectColorIdx + 1) % COLOR_PALETTE.length;
      render();
      return;
    }

    if (target.id === "btnAddProject") {
      void handleCreateProject();
      return;
    }

    if (target.dataset.archive) {
      const id = Number(target.dataset.archive);
      void api.setProjectArchived(id, true).then(async () => {
        await refreshState();
        setToast("Project archived");
      });
      return;
    }

    if (target.dataset.restore) {
      const id = Number(target.dataset.restore);
      void api.setProjectArchived(id, false).then(async () => {
        await refreshState();
        setToast("Project restored");
      });
      return;
    }

    if (target.id === "btnToggleArchived") {
      ui.showArchived = !ui.showArchived;
      render();
      return;
    }

    if (target.dataset.reportMode) {
      ui.reportMode = target.dataset.reportMode as "daily" | "weekly";
      ui.reportDate = toLocalDateKey(new Date());
      void loadReport().then(render);
      return;
    }

    if (target.id === "btnPrevPeriod") {
      const step = ui.reportMode === "daily" ? -1 : -7;
      ui.reportDate = shiftDateKey(ui.reportDate, step);
      void loadReport().then(render);
      return;
    }

    if (target.id === "btnNextPeriod") {
      const today = toLocalDateKey(new Date());
      const step = ui.reportMode === "daily" ? 1 : 7;
      const next = shiftDateKey(ui.reportDate, step);
      ui.reportDate = next > today ? today : next;
      void loadReport().then(render);
      return;
    }

    if (target.dataset.deleteEntry) {
      const id = Number(target.dataset.deleteEntry);
      void api.deleteEntry(id).then(async () => {
        await refreshState();
        setToast("Entry removed");
      });
    }
  });

  root.addEventListener("input", (e) => {
    const el = e.target as HTMLInputElement | null;
    if (!el) return;
    if (el.id === "taskInput") {
      ui.taskDraft = el.value;
    } else if (el.id === "newProjInput") {
      ui.newProjectName = el.value;
    } else if (el.id === "timeEditInput") {
      ui.timeDraft = el.value;
    }
  });

  root.addEventListener("keydown", (e) => {
    if (e.key !== "Enter") return;
    const el = e.target as HTMLElement | null;
    if (!el) return;
    if (el.id === "taskInput") {
      void handleStartTask();
    } else if (el.id === "newProjInput") {
      void handleCreateProject();
    } else if (el.id === "timeEditInput") {
      void handleSaveTimeEdit();
    }
  });

  root.addEventListener("change", (e) => {
    const el = e.target as HTMLInputElement | null;
    if (el?.id === "reportDateInput" && el.value) {
      ui.reportDate = el.value;
      void loadReport().then(render);
    }
  });
}

function render() {
  navButtons.forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.tab === ui.tab);
  });

  bodyEl.innerHTML =
    ui.tab === "timer"
      ? renderTimerTab()
      : ui.tab === "projects"
      ? renderProjectsTab()
      : renderReportsTab();
}

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    if (ui.timeEdit) {
      closeTimeEdit();
      return;
    }
    void api.hideWindow();
  }
});

document.addEventListener("visibilitychange", () => {
  if (document.hidden) {
    clearToastTimer();
    ui.toast = "";
    footerStatusEl.textContent = "Esc to close";
    footerStatusEl.classList.remove("footer-toast");
    ui.report = null;
    ui.timeEdit = null;
  }
});

async function boot() {
  mountShell();

  await api.onTimerTick((elapsedSecs) => updateLiveTimerDom(elapsedSecs));
  await api.onStateChanged(() => {
    if (!document.hidden) {
      void refreshState();
    }
  });
  await api.onPopoverOpen(async (tab) => {
    if (isTabId(tab)) {
      ui.tab = tab;
      if (tab !== "reports") {
        ui.report = null;
      }
    }
    await refreshState();
    if (ui.tab === "timer" && !ui.snapshot.activeSession) {
      document.getElementById("taskInput")?.focus();
    }
  });

  const bootData = await api.popoverBoot();
  if (isTabId(bootData.tab)) {
    ui.tab = bootData.tab;
  }
  applySnapshot(bootData.snapshot);
  if (ui.tab === "reports") {
    await loadReport();
  }
  render();
  await api.popoverReady();

  if (ui.tab === "timer" && !ui.snapshot.activeSession) {
    document.getElementById("taskInput")?.focus();
  }
}

void boot();
