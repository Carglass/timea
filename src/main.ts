import "./styles.css";
import { api, type ActiveSession, type AppStateSnapshot, type Report } from "./api";
import {
  escapeHtml,
  formatClockRange,
  formatDurationHuman,
  formatShortDate,
  formatTimerHms,
  formatWeekRange,
  shiftDateKey,
  toLocalDateKey,
} from "./format";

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
};

let toastTimer: number | null = null;
const root = document.getElementById("app")!;

function setToast(message: string) {
  ui.toast = message;
  const el = document.getElementById("footerStatus");
  if (el) {
    el.textContent = message;
    el.classList.add("footer-toast");
  }
  if (toastTimer) window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => {
    ui.toast = "";
    const status = document.getElementById("footerStatus");
    if (status) {
      status.textContent = "Esc to close";
      status.classList.remove("footer-toast");
    }
  }, 2400);
}

async function refreshState() {
  ui.snapshot = await api.getState();
  const activeProjects = ui.snapshot.projects.filter((p) => !p.archived);
  if (
    ui.selectedProjectId === null ||
    !activeProjects.some((p) => p.id === ui.selectedProjectId)
  ) {
    ui.selectedProjectId = activeProjects[0]?.id ?? null;
  }
  if (ui.tab === "reports") {
    await loadReport();
  }
  render();
}

async function loadReport() {
  ui.report =
    ui.reportMode === "daily"
      ? await api.getDailyReport(ui.reportDate)
      : await api.getWeeklyReport(ui.reportDate);
}

function updateLiveTimerDom(session: ActiveSession) {
  ui.snapshot.activeSession = session;
  const el = document.getElementById("bigTimer");
  if (el) {
    el.textContent = formatTimerHms(session.elapsedSecs);
  }
}

async function handleStartTask() {
  if (ui.selectedProjectId === null) {
    setToast("Create an active project first");
    return;
  }
  try {
    await api.startTask(ui.selectedProjectId, ui.taskDraft);
    ui.taskDraft = "";
    await refreshState();
  } catch (err) {
    setToast(String(err));
  }
}

async function handleTogglePause() {
  try {
    const updated = await api.togglePause();
    ui.snapshot.activeSession = updated;
    render();
  } catch (err) {
    setToast(String(err));
  }
}

async function handleFinishTask() {
  try {
    const entry = await api.finishTask();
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
    await refreshState();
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
      </div>
      <div class="btn-row">
        <button class="btn-secondary" id="btnTogglePause" type="button">
          ${isRunning ? "❚❚ Pause" : "▶ Resume"}
        </button>
        <button class="btn-primary" id="btnFinish" type="button">✓ Finish</button>
      </div>
      <button class="btn-danger-ghost" id="btnDiscard" type="button">Discard session</button>
      <div class="hint">Left-click tray icon to pause/resume · Right-click for menu</div>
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
          return `
            <div class="week-chart">
              ${report.byDay
                .map((d) => {
                  const pct = d.totalSecs > 0 ? Math.max(8, Math.round((d.totalSecs / maxSecs) * 100)) : 0;
                  return `
                    <div class="week-col" title="${d.date}: ${formatDurationHuman(d.totalSecs)}">
                      <div class="week-bar-track">
                        <div class="week-bar-fill" style="height:${pct}%"></div>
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

function render() {
  const bodyHtml =
    ui.tab === "timer"
      ? renderTimerTab()
      : ui.tab === "projects"
      ? renderProjectsTab()
      : renderReportsTab();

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
        <button type="button" class="tab-btn ${ui.tab === "timer" ? "active" : ""}" data-tab="timer">Timer</button>
        <button type="button" class="tab-btn ${ui.tab === "projects" ? "active" : ""}" data-tab="projects">Projects</button>
        <button type="button" class="tab-btn ${ui.tab === "reports" ? "active" : ""}" data-tab="reports">Reports</button>
      </nav>
    </header>
    <main class="body">${bodyHtml}</main>
    <footer class="footer">
      <span id="footerStatus" class="${ui.toast ? "footer-toast" : ""}">${escapeHtml(
        ui.toast || "Esc to close"
      )}</span>
      <button type="button" class="mini-btn" id="btnQuit">Quit</button>
    </footer>
  `;

  bindEvents();
}

function bindEvents() {
  root.querySelectorAll<HTMLButtonElement>("[data-tab]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      ui.tab = btn.dataset.tab as TabId;
      if (ui.tab === "reports") {
        await loadReport();
      }
      render();
    });
  });

  document.getElementById("btnQuit")?.addEventListener("click", () => {
    void api.quitApp();
  });

  // Timer tab bindings
  root.querySelectorAll<HTMLButtonElement>("[data-select-project]").forEach((btn) => {
    btn.addEventListener("click", () => {
      ui.selectedProjectId = Number(btn.dataset.selectProject);
      render();
      document.getElementById("taskInput")?.focus();
    });
  });

  const taskInput = document.getElementById("taskInput") as HTMLInputElement | null;
  if (taskInput) {
    taskInput.addEventListener("input", () => {
      ui.taskDraft = taskInput.value;
    });
    taskInput.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        void handleStartTask();
      }
    });
  }

  document.getElementById("btnStart")?.addEventListener("click", () => {
    void handleStartTask();
  });

  root.querySelectorAll<HTMLButtonElement>("[data-recent-idx]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const item = ui.snapshot.recentTasks[Number(btn.dataset.recentIdx)];
      if (!item) return;
      ui.selectedProjectId = item.projectId;
      ui.taskDraft = item.task;
      await handleStartTask();
    });
  });

  document.getElementById("btnTogglePause")?.addEventListener("click", () => {
    void handleTogglePause();
  });
  document.getElementById("btnFinish")?.addEventListener("click", () => {
    void handleFinishTask();
  });
  document.getElementById("btnDiscard")?.addEventListener("click", () => {
    void handleDiscardTask();
  });

  // Projects tab bindings
  document.getElementById("btnCycleColor")?.addEventListener("click", () => {
    ui.newProjectColorIdx = (ui.newProjectColorIdx + 1) % COLOR_PALETTE.length;
    render();
  });

  const newProjInput = document.getElementById("newProjInput") as HTMLInputElement | null;
  if (newProjInput) {
    newProjInput.addEventListener("input", () => {
      ui.newProjectName = newProjInput.value;
    });
    newProjInput.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        void handleCreateProject();
      }
    });
  }

  document.getElementById("btnAddProject")?.addEventListener("click", () => {
    void handleCreateProject();
  });

  root.querySelectorAll<HTMLButtonElement>("[data-archive]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const id = Number(btn.dataset.archive);
      await api.setProjectArchived(id, true);
      await refreshState();
      setToast("Project archived");
    });
  });

  root.querySelectorAll<HTMLButtonElement>("[data-restore]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const id = Number(btn.dataset.restore);
      await api.setProjectArchived(id, false);
      await refreshState();
      setToast("Project restored");
    });
  });

  document.getElementById("btnToggleArchived")?.addEventListener("click", () => {
    ui.showArchived = !ui.showArchived;
    render();
  });

  // Reports tab bindings
  root.querySelectorAll<HTMLButtonElement>("[data-report-mode]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      ui.reportMode = btn.dataset.reportMode as "daily" | "weekly";
      ui.reportDate = toLocalDateKey(new Date());
      await loadReport();
      render();
    });
  });

  document.getElementById("btnPrevPeriod")?.addEventListener("click", async () => {
    const step = ui.reportMode === "daily" ? -1 : -7;
    ui.reportDate = shiftDateKey(ui.reportDate, step);
    await loadReport();
    render();
  });

  document.getElementById("btnNextPeriod")?.addEventListener("click", async () => {
    const today = toLocalDateKey(new Date());
    const step = ui.reportMode === "daily" ? 1 : 7;
    const next = shiftDateKey(ui.reportDate, step);
    ui.reportDate = next > today ? today : next;
    await loadReport();
    render();
  });

  const dateInput = document.getElementById("reportDateInput") as HTMLInputElement | null;
  if (dateInput) {
    dateInput.addEventListener("change", async () => {
      if (dateInput.value) {
        ui.reportDate = dateInput.value;
        await loadReport();
        render();
      }
    });
  }

  root.querySelectorAll<HTMLButtonElement>("[data-delete-entry]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const id = Number(btn.dataset.deleteEntry);
      await api.deleteEntry(id);
      await refreshState();
      setToast("Entry removed");
    });
  });
}

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape") {
    void api.hideWindow();
  }
});

async function boot() {
  await api.onTimerTick((session) => updateLiveTimerDom(session));
  await api.onStateChanged(() => {
    void refreshState();
  });
  await api.onNavigate(async (tab) => {
    if (tab === "timer" || tab === "projects" || tab === "reports") {
      ui.tab = tab;
      await refreshState();
      if (tab === "timer" && !ui.snapshot.activeSession) {
        document.getElementById("taskInput")?.focus();
      }
    }
  });
  await refreshState();
}

void boot();
