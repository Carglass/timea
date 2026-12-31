import "./styles.css";
import { api, entryPausedSecs, type AppStateSnapshot, type Report, type TimeEntry } from "./api";
import { DEFAULT_NEW_PROJECT_COLOR, nextProjectColor, PROJECT_COLORS } from "./colors";
import {
  dayDiff,
  escapeHtml,
  formatClockLabel,
  formatClockRange,
  formatDurationHuman,
  formatShortDate,
  formatTimerHms,
  formatWeekRange,
  parseLocalDateTime,
  resolveRecentTime,
  shiftDateKey,
  toLocalDateKey,
  toTimeInputValue,
} from "./format";
import { dailyProjectSegments, filterReportByProject } from "./report";

const COLOR_MENU_COLUMNS = 6;

/** Prefill for "Started earlier…". */
const DEFAULT_LATE_START_MS = 10 * 60_000;

type TabId = "timer" | "projects" | "reports";

/**
 * Which time is being entered inline on the Timer tab: the active session's
 * start or end, or an earlier start for a timer that isn't running yet.
 */
type TimeEdit = "start" | "end" | "new" | null;

/** Draft of a logged session being added (`entry` is null) or edited. */
interface EntryForm {
  entry: TimeEntry | null;
  projectId: number | null;
  task: string;
  startDate: string;
  startTime: string;
  endDate: string;
  endTime: string;
  /** Days between start and end date, so moving the start moves the end too. */
  daySpan: number;
  /** Tab to go back to on cancel. */
  returnTab: TabId;
}

interface UiState {
  tab: TabId;
  snapshot: AppStateSnapshot;
  selectedProjectId: number | null;
  taskDraft: string;
  newProjectName: string;
  newProjectColor: string;
  showArchived: boolean;
  reportMode: "daily" | "weekly";
  reportDate: string;
  reportProjectId: number | null;
  report: Report | null;
  toast: string;
  timeEdit: TimeEdit;
  timeDraft: string;
  entryForm: EntryForm | null;
}

const ui: UiState = {
  tab: "timer",
  snapshot: { projects: [], activeSession: null, recentTasks: [] },
  selectedProjectId: null,
  taskDraft: "",
  newProjectName: "",
  newProjectColor: DEFAULT_NEW_PROJECT_COLOR,
  showArchived: false,
  reportMode: "daily",
  reportDate: toLocalDateKey(new Date()),
  reportProjectId: null,
  report: null,
  toast: "",
  timeEdit: null,
  timeDraft: "",
  entryForm: null,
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
  // The timer may have been started or finished elsewhere (e.g. the tray menu).
  if (ui.timeEdit && (ui.timeEdit === "new") === (snapshot.activeSession !== null)) {
    ui.timeEdit = null;
  }
  const activeProjects = snapshot.projects.filter((p) => !p.archived);
  if (
    ui.selectedProjectId === null ||
    !activeProjects.some((p) => p.id === ui.selectedProjectId)
  ) {
    ui.selectedProjectId = activeProjects[0]?.id ?? null;
  }
  if (
    ui.reportProjectId !== null &&
    !snapshot.projects.some((p) => p.id === ui.reportProjectId)
  ) {
    ui.reportProjectId = null;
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
  let startedAt: string | undefined;
  if (ui.timeEdit === "new") {
    const at = resolveRecentTime(ui.timeDraft, new Date());
    if (!at) {
      setToast("Enter a time like 09:30");
      return;
    }
    startedAt = at.toISOString();
  }
  try {
    const session = await api.startTask(ui.selectedProjectId, ui.taskDraft, startedAt);
    ui.taskDraft = "";
    ui.timeEdit = null;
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
  if ((kind === "new") === (active !== null)) return;
  ui.timeEdit = kind;
  ui.timeDraft = toTimeInputValue(
    kind === "start"
      ? new Date(active!.startedAt)
      : new Date(Date.now() - (kind === "new" ? DEFAULT_LATE_START_MS : 0))
  );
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
  if (ui.timeEdit === "new") {
    await handleStartTask();
    return;
  }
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
    if (entry && ui.reportProjectId !== null && ui.reportProjectId !== entry.projectId) {
      ui.reportProjectId = null;
    }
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
    ui.timeEdit = null;
    render();
    setToast("Session discarded");
  } catch (err) {
    setToast(String(err));
  }
}

function openEntryForm(entry: TimeEntry | null) {
  const today = toLocalDateKey(new Date());
  let start: Date;
  let end: Date;
  if (entry) {
    start = new Date(entry.startedAt);
    end = new Date(entry.endedAt);
  } else if (ui.tab === "reports" && ui.reportMode === "daily" && ui.reportDate !== today) {
    start = parseLocalDateTime(ui.reportDate, "09:00")!;
    end = parseLocalDateTime(ui.reportDate, "10:00")!;
  } else {
    end = new Date();
    start = new Date(end.getTime() - 3600_000);
  }
  const startDate = toLocalDateKey(start);
  const endDate = toLocalDateKey(end);
  const filteredActiveProjectId =
    ui.tab === "reports" &&
    ui.reportProjectId !== null &&
    ui.snapshot.projects.some((p) => p.id === ui.reportProjectId && !p.archived)
      ? ui.reportProjectId
      : null;
  ui.entryForm = {
    entry,
    projectId: entry?.projectId ?? filteredActiveProjectId ?? ui.selectedProjectId,
    task: entry?.task ?? ui.taskDraft,
    startDate,
    startTime: toTimeInputValue(start),
    endDate,
    endTime: toTimeInputValue(end),
    daySpan: dayDiff(startDate, endDate),
    returnTab: ui.tab,
  };
  ui.tab = "reports";
  ui.timeEdit = null;
  render();
  bodyEl.scrollTop = 0;
  document.getElementById(entry ? "entryStartTime" : "entryTask")?.focus();
}

function closeEntryForm() {
  if (!ui.entryForm) return;
  ui.tab = ui.entryForm.returnTab;
  ui.entryForm = null;
  render();
}

/**
 * Resolve the form's inputs. Inputs only have minute precision, so an
 * untouched time keeps the entry's exact original timestamp.
 */
function entryFormTimes(form: EntryForm): { start: Date; end: Date } | null {
  const resolve = (date: string, time: string, originalIso?: string): Date | null => {
    if (originalIso) {
      const original = new Date(originalIso);
      if (toLocalDateKey(original) === date && toTimeInputValue(original) === time) return original;
    }
    return parseLocalDateTime(date, time);
  };
  const start = resolve(form.startDate, form.startTime, form.entry?.startedAt);
  const end = resolve(form.endDate, form.endTime, form.entry?.endedAt);
  return start && end ? { start, end } : null;
}

function entryFormSummary(form: EntryForm): string {
  const times = entryFormTimes(form);
  if (!times) return "Enter a start and end time";
  const spanSecs = Math.floor((times.end.getTime() - times.start.getTime()) / 1000);
  if (spanSecs <= 0) return "End must be after start";
  if (times.end.getTime() > Date.now()) return "End can't be in the future";
  const pausedSecs = form.entry ? entryPausedSecs(form.entry) : 0;
  const paused = pausedSecs >= 60 ? formatDurationHuman(pausedSecs) : "";
  if (spanSecs <= pausedSecs) return `Must be longer than the ${formatDurationHuman(pausedSecs)} paused`;
  const total = `Total ${formatDurationHuman(spanSecs - pausedSecs)}`;
  return paused ? `${total} (excluding ${paused} paused)` : total;
}

async function handleSaveEntryForm() {
  const form = ui.entryForm;
  if (!form) return;
  const times = entryFormTimes(form);
  if (!times) {
    setToast("Enter a start and end time");
    return;
  }
  if (!form.entry && form.projectId === null) {
    setToast("Create an active project first");
    return;
  }
  const start = times.start.toISOString();
  const end = times.end.toISOString();
  try {
    const saved = form.entry
      ? await api.updateEntryTimes(form.entry.id, start, end)
      : await api.addEntry(form.projectId!, form.task, start, end);
    if (!form.entry) ui.taskDraft = "";
    ui.entryForm = null;
    // Show the period the session landed in.
    ui.tab = "reports";
    ui.reportDate = saved.localDate;
    if (ui.reportProjectId !== null && ui.reportProjectId !== saved.projectId) {
      ui.reportProjectId = null;
    }
    await refreshState();
    setToast(`${form.entry ? "Updated to" : "Added"} ${formatDurationHuman(saved.durationSecs)}`);
  } catch (err) {
    setToast(String(err));
  }
}

async function handleCreateProject() {
  const name = ui.newProjectName.trim();
  if (!name) return;
  try {
    const proj = await api.createProject(name, ui.newProjectColor);
    ui.newProjectName = "";
    ui.newProjectColor = nextProjectColor(ui.newProjectColor);
    ui.selectedProjectId = proj.id;
    await refreshState();
    setToast(`Added "${proj.name}"`);
  } catch (err) {
    setToast(String(err));
  }
}

/** `target` is a project id, or "new" for the project being added. */
function renderColorButton(target: string, color: string, label: string): string {
  return `
    <button type="button" class="color-btn" data-color-for="${target}" title="Change color" aria-label="${escapeHtml(label)}" aria-haspopup="menu" aria-expanded="false">
      <span class="dot" style="background:${escapeHtml(color)}"></span>
      <span class="caret" aria-hidden="true">▾</span>
    </button>`;
}

/**
 * Open color dropdown. It lives outside the body so the scrolling project
 * lists don't clip it and opening it doesn't reset their scroll position.
 */
let colorMenu: { el: HTMLElement; trigger: HTMLElement } | null = null;
let projectFilterMenu: { el: HTMLElement; trigger: HTMLElement } | null = null;

function openProjectFilterMenu(trigger: HTMLElement) {
  closeColorMenu();
  const active = ui.snapshot.projects.filter((p) => !p.archived);
  const archived = ui.snapshot.projects.filter((p) => p.archived);
  const totalsByProject = new Map(
    (ui.report?.byProject ?? []).map((p) => [p.projectId, p.totalSecs])
  );
  const reportTotal = ui.report?.totalSecs ?? 0;

  const optionHtml = (
    value: string,
    selected: boolean,
    leftHtml: string,
    secs: number,
    archivedClass = ""
  ) => `
    <button type="button" class="filter-option ${archivedClass}" role="menuitemradio" aria-checked="${selected}" data-filter-option="${value}">
      <span class="proj-left">${leftHtml}</span>
      <span class="filter-opt-right">
        ${secs > 0 ? `<span class="filter-opt-dur">${formatDurationHuman(secs)}</span>` : ""}
        <span class="filter-opt-check" aria-hidden="true">${selected ? "✓" : ""}</span>
      </span>
    </button>`;

  const parts: string[] = [
    optionHtml(
      "all",
      ui.reportProjectId === null,
      `<span class="proj-name">All projects</span>`,
      reportTotal
    ),
  ];

  if (active.length > 0) {
    parts.push(`<div class="filter-divider" role="separator"></div>`);
    for (const p of active) {
      parts.push(
        optionHtml(
          String(p.id),
          ui.reportProjectId === p.id,
          `<span class="dot" style="background:${escapeHtml(p.color)}"></span>
           <span class="proj-name">${escapeHtml(p.name)}</span>`,
          totalsByProject.get(p.id) ?? 0
        )
      );
    }
  }

  if (archived.length > 0) {
    parts.push(`<div class="filter-divider" role="separator"></div>`);
    for (const p of archived) {
      parts.push(
        optionHtml(
          String(p.id),
          ui.reportProjectId === p.id,
          `<span class="dot" style="background:${escapeHtml(p.color)}"></span>
           <span class="proj-name">${escapeHtml(p.name)} <em class="archived-tag">(archived)</em></span>`,
          totalsByProject.get(p.id) ?? 0,
          "archived"
        )
      );
    }
  }

  const el = document.createElement("div");
  el.className = "filter-menu";
  el.setAttribute("role", "menu");
  el.setAttribute("aria-label", "Filter report by project");
  el.innerHTML = parts.join("");
  root.append(el);

  const margin = 8;
  const gap = 4;
  const anchor = trigger.getBoundingClientRect();
  el.style.width = `${Math.max(anchor.width, 180)}px`;
  const spaceBelow = window.innerHeight - (anchor.bottom + gap) - margin;
  const spaceAbove = anchor.top - gap - margin;
  const openBelow = spaceBelow >= 140 || spaceBelow >= spaceAbove;
  el.style.maxHeight = `${Math.max(100, openBelow ? spaceBelow : spaceAbove)}px`;
  const height = el.offsetHeight;
  el.style.top = `${openBelow ? anchor.bottom + gap : Math.max(margin, anchor.top - gap - height)}px`;
  el.style.left = `${Math.max(margin, Math.min(anchor.left, window.innerWidth - el.offsetWidth - margin))}px`;

  trigger.setAttribute("aria-expanded", "true");
  projectFilterMenu = { el, trigger };
  (
    el.querySelector<HTMLElement>('[aria-checked="true"]') ??
    el.querySelector<HTMLElement>(".filter-option")
  )?.focus();
}

function closeProjectFilterMenu() {
  if (!projectFilterMenu) return;
  projectFilterMenu.el.remove();
  projectFilterMenu.trigger.setAttribute("aria-expanded", "false");
  projectFilterMenu = null;
}

function handleProjectFilterMenuKey(e: KeyboardEvent) {
  if (!projectFilterMenu) return;
  if (e.key === "Tab") {
    e.preventDefault();
    const { trigger } = projectFilterMenu;
    closeProjectFilterMenu();
    trigger.focus();
    return;
  }
  const options = Array.from(
    projectFilterMenu.el.querySelectorAll<HTMLElement>(".filter-option")
  );
  if (options.length === 0) return;
  const idx = options.indexOf(document.activeElement as HTMLElement);
  if (e.key === "ArrowDown") {
    e.preventDefault();
    options[Math.min(options.length - 1, idx + 1)]?.focus();
  } else if (e.key === "ArrowUp") {
    e.preventDefault();
    options[Math.max(0, idx - 1)]?.focus();
  } else if (e.key === "Home") {
    e.preventDefault();
    options[0]?.focus();
  } else if (e.key === "End") {
    e.preventDefault();
    options[options.length - 1]?.focus();
  }
}

function handlePickReportProject(value: string) {
  closeProjectFilterMenu();
  ui.reportProjectId = value === "all" ? null : Number(value);
  render();
  document.getElementById("btnReportProjectFilter")?.focus({ preventScroll: true });
}

function openColorMenu(trigger: HTMLElement) {
  const project = ui.snapshot.projects.find((p) => p.id === Number(trigger.dataset.colorFor));
  const current = (project?.color ?? ui.newProjectColor).toLowerCase();

  const el = document.createElement("div");
  el.className = "color-menu";
  el.setAttribute("role", "menu");
  el.setAttribute("aria-label", "Project color");
  el.style.gridTemplateColumns = `repeat(${COLOR_MENU_COLUMNS}, 26px)`;
  el.innerHTML = PROJECT_COLORS.map(
    ({ name, hex }) => `
      <button type="button" class="swatch" role="menuitemradio" aria-checked="${hex === current}" data-color="${hex}" title="${name}" aria-label="${name}" style="background:${hex}">${hex === current ? "✓" : ""}</button>`
  ).join("");
  root.append(el);

  const margin = 8;
  const gap = 4;
  const anchor = trigger.getBoundingClientRect();
  const below = anchor.bottom + gap;
  const fitsBelow = below + el.offsetHeight + margin <= window.innerHeight;
  el.style.top = `${fitsBelow ? below : Math.max(margin, anchor.top - gap - el.offsetHeight)}px`;
  el.style.left = `${Math.max(margin, Math.min(anchor.left, window.innerWidth - el.offsetWidth - margin))}px`;

  trigger.setAttribute("aria-expanded", "true");
  colorMenu = { el, trigger };
  (el.querySelector<HTMLElement>('[aria-checked="true"]') ?? el.querySelector<HTMLElement>(".swatch"))?.focus();
}

function closeColorMenu() {
  if (!colorMenu) return;
  colorMenu.el.remove();
  colorMenu.trigger.setAttribute("aria-expanded", "false");
  colorMenu = null;
}

function handleColorMenuKey(e: KeyboardEvent) {
  if (!colorMenu) return;
  if (e.key === "Tab") {
    e.preventDefault();
    const { trigger } = colorMenu;
    closeColorMenu();
    trigger.focus();
    return;
  }
  const step = {
    ArrowLeft: -1,
    ArrowRight: 1,
    ArrowUp: -COLOR_MENU_COLUMNS,
    ArrowDown: COLOR_MENU_COLUMNS,
  }[e.key];
  if (step === undefined) return;
  e.preventDefault();
  const swatches = Array.from(colorMenu.el.querySelectorAll<HTMLElement>(".swatch"));
  const next = swatches.indexOf(document.activeElement as HTMLElement) + step;
  swatches[next]?.focus();
}

async function handlePickColor(color: string) {
  if (!colorMenu) return;
  const { trigger } = colorMenu;
  const target = trigger.dataset.colorFor!;
  closeColorMenu();
  if (target === "new") {
    ui.newProjectColor = color;
    render();
    document.getElementById("newProjInput")?.focus();
    return;
  }
  const scrollTop = trigger.closest(".project-list")?.scrollTop ?? 0;
  try {
    await api.setProjectColor(Number(target), color);
    await refreshState();
    // Re-rendering replaced the list: put the user back where they were.
    const button = bodyEl.querySelector<HTMLElement>(`[data-color-for="${target}"]`);
    const list = button?.closest(".project-list");
    if (list) list.scrollTop = scrollTop;
    button?.focus({ preventScroll: true });
  } catch (err) {
    setToast(String(err));
  }
}

function renderProjectPicker(selectedId: number | null): string {
  const activeProjects = ui.snapshot.projects.filter((p) => !p.archived);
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
                <button type="button" class="project-item ${p.id === selectedId ? "selected" : ""}" data-select-project="${p.id}">
                  <span class="proj-left">
                    <span class="dot" style="background:${escapeHtml(p.color)}"></span>
                    <span class="proj-name">${escapeHtml(p.name)}</span>
                  </span>
                  ${p.id === selectedId ? '<span class="check">✓</span>' : ""}
                </button>`
                )
                .join("")}
            </div>`
      }
    </div>`;
}

function renderTimeEditRow(label: string, saveLabel: string): string {
  return `
    <div class="time-edit">
      <label class="time-edit-label" for="timeEditInput">${label}</label>
      <input id="timeEditInput" class="input time-input" type="time" value="${escapeHtml(ui.timeDraft)}" />
      <button type="button" class="btn-secondary" id="btnSaveTime">${saveLabel}</button>
      <button type="button" class="mini-btn" id="btnCancelTime">Cancel</button>
    </div>`;
}

function renderTimerTab(): string {
  const active = ui.snapshot.activeSession;
  if (active) {
    const isRunning = active.status === "running";
    const editing = ui.timeEdit;
    const editRow = !editing
      ? ""
      : editing === "start"
      ? renderTimeEditRow("Started at", "Save")
      : renderTimeEditRow("Finished at", "Log");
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

  const noProjects = !ui.snapshot.projects.some((p) => !p.archived);
  const recent = ui.snapshot.recentTasks;

  return `
    ${renderProjectPicker(ui.selectedProjectId)}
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
    ${
      ui.timeEdit === "new"
        ? renderTimeEditRow("Started at", "▶ Start")
        : `<button class="btn-primary" id="btnStart" type="button" ${noProjects ? "disabled" : ""}>
            ▶ Start Timer
          </button>
          <div class="secondary-actions">
            <button class="mini-btn" id="btnStartEarlier" type="button" title="Forgot to start? Start the timer as of an earlier time" ${noProjects ? "disabled" : ""}>
              Started earlier…
            </button>
            <button class="mini-btn" data-add-entry type="button" title="Log a session you forgot to track" ${noProjects ? "disabled" : ""}>
              + Add past session
            </button>
          </div>`
    }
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

  return `
    <div>
      <span class="section-label">Add Project</span>
      <div class="add-row">
        ${renderColorButton("new", ui.newProjectColor, "Choose color for new project")}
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
                  ${renderColorButton(String(p.id), p.color, `Change color of ${p.name}`)}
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
                        ${renderColorButton(String(p.id), p.color, `Change color of ${p.name}`)}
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

function renderEntryForm(form: EntryForm): string {
  const today = toLocalDateKey(new Date());
  const row = (label: string, key: "Start" | "End", date: string, time: string) => `
    <div class="entry-time-row">
      <span class="time-edit-label">${label}</span>
      <input id="entry${key}Date" class="input" type="date" aria-label="${label} date" value="${escapeHtml(date)}" max="${today}" />
      <input id="entry${key}Time" class="input" type="time" aria-label="${label} time" value="${escapeHtml(time)}" />
    </div>`;

  return `
    ${
      form.entry
        ? `<div>
            <span class="section-label">Edit session</span>
            <div class="active-task">${escapeHtml(form.entry.task)}</div>
            <div class="entry-meta">
              <span class="dot" style="background:${escapeHtml(form.entry.projectColor)}"></span>
              <span>${escapeHtml(form.entry.projectName)}</span>
            </div>
          </div>`
        : `${renderProjectPicker(form.projectId)}
          <div>
            <label class="section-label" for="entryTask">Task</label>
            <input id="entryTask" class="input" type="text" placeholder="What did you work on?" value="${escapeHtml(form.task)}" autocomplete="off" />
          </div>`
    }
    <div class="entry-times">
      ${row("Started", "Start", form.startDate, form.startTime)}
      ${row("Finished", "End", form.endDate, form.endTime)}
      <div class="hint" id="entrySummary">${escapeHtml(entryFormSummary(form))}</div>
    </div>
    <div class="btn-row">
      <button class="btn-secondary" id="btnCancelEntry" type="button">Cancel</button>
      <button class="btn-primary" id="btnSaveEntry" type="button">${form.entry ? "Save" : "Add session"}</button>
    </div>
  `;
}

function renderReportsTab(): string {
  if (ui.entryForm) return renderEntryForm(ui.entryForm);
  const report = ui.report;
  const selectedProject =
    ui.reportProjectId !== null
      ? ui.snapshot.projects.find((p) => p.id === ui.reportProjectId) ?? null
      : null;
  const displayReport = report ? filterReportByProject(report, selectedProject?.id ?? null) : null;
  const isDaily = ui.reportMode === "daily";
  const today = toLocalDateKey(new Date());
  const periodText = report
    ? isDaily
      ? formatShortDate(report.startDate, today)
      : formatWeekRange(report.startDate, report.endDate)
    : formatShortDate(ui.reportDate, today);

  const isFutureBlocked = report ? report.endDate >= today : ui.reportDate >= today;

  const weekChartHtml =
    !isDaily && displayReport && displayReport.byDay.length === 7
      ? (() => {
          const maxSecs = Math.max(1, ...displayReport.byDay.map((d) => d.totalSecs));
          const segmentsByDay = dailyProjectSegments(displayReport);
          return `
            <div class="week-chart">
              ${displayReport.byDay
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

    <div class="report-filter">
      <span class="time-edit-label">Project</span>
      <button
        type="button"
        class="filter-btn ${selectedProject ? "active" : ""}"
        id="btnReportProjectFilter"
        aria-label="Filter report by project"
        aria-haspopup="menu"
        aria-expanded="false"
      >
        <span class="proj-left">
          ${
            selectedProject
              ? `<span class="dot" style="background:${escapeHtml(selectedProject.color)}"></span>
                 <span class="proj-name">${escapeHtml(selectedProject.name)}${
                   selectedProject.archived ? ' <em class="archived-tag">(archived)</em>' : ""
                 }</span>`
              : `<span class="proj-name">All projects</span>`
          }
        </span>
        <span class="caret" aria-hidden="true">▾</span>
      </button>
      ${
        selectedProject
          ? `<button type="button" class="filter-clear-btn" id="btnClearProjectFilter" title="Show all projects" aria-label="Clear project filter">×</button>`
          : ""
      }
    </div>

    ${
      !displayReport
        ? `<div class="empty-state">Loading report…</div>`
        : `
      <div class="summary-card">
        <div class="summary-top">
          <span class="section-label" style="margin:0;">Total Tracked</span>
          <span class="total-val">${formatDurationHuman(displayReport.totalSecs)}</span>
        </div>
        <div class="stacked-bar">
          ${
            displayReport.totalSecs > 0
              ? displayReport.byProject
                  .map(
                    (g) =>
                      `<div class="bar-seg" style="width:${(g.totalSecs / displayReport.totalSecs) * 100}%;background:${escapeHtml(g.projectColor)}"></div>`
                  )
                  .join("")
              : ""
          }
        </div>
        ${weekChartHtml}
        ${
          !selectedProject && displayReport.byProject.length > 0
            ? `<div class="breakdown">
                ${displayReport.byProject
                  .map(
                    (g) => `
                  <button type="button" class="breakdown-row" data-filter-project="${g.projectId}" title="Filter by ${escapeHtml(g.projectName)}">
                    <span class="proj-left">
                      <span class="dot" style="background:${escapeHtml(g.projectColor)}"></span>
                      <span class="proj-name">${escapeHtml(g.projectName)}${
                      g.projectArchived ? ' <em class="archived-tag">(archived)</em>' : ""
                    }</span>
                    </span>
                    <span class="mono-dur">${formatDurationHuman(g.totalSecs)}</span>
                  </button>`
                  )
                  .join("")}
              </div>`
            : ""
        }
      </div>

      <div>
        <div class="entries-head">
          <span class="section-label">Entries (${displayReport.entries.length})</span>
          <button type="button" class="mini-btn" data-add-entry title="Log a session you forgot to track">+ Add session</button>
        </div>
        ${
          displayReport.entries.length === 0
            ? `<div class="empty-state">
                ${
                  selectedProject
                    ? `No tasks logged for ${escapeHtml(selectedProject.name)} in this period${
                        report && report.entries.length > 0
                          ? `<div style="margin-top:6px;"><button type="button" class="mini-btn" id="btnClearProjectFilterEmpty">Show all projects</button></div>`
                          : ""
                      }`
                    : "No tasks logged for this period"
                }
              </div>`
            : `<div class="entry-list">
                ${displayReport.entries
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
                          <button type="button" class="edit-btn" data-edit-entry="${e.id}" title="Edit start and end time" aria-label="Edit start and end time">✎</button>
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

/** Apply an entry form input in place, without re-rendering (keeps focus). */
function updateEntryDraft(form: EntryForm, el: HTMLInputElement) {
  switch (el.id) {
    case "entryTask":
      form.task = el.value;
      return;
    case "entryStartTime":
      form.startTime = el.value;
      break;
    case "entryEndTime":
      form.endTime = el.value;
      break;
    case "entryStartDate":
      form.startDate = el.value;
      if (el.value) {
        form.endDate = shiftDateKey(el.value, form.daySpan);
        (document.getElementById("entryEndDate") as HTMLInputElement).value = form.endDate;
      }
      break;
    case "entryEndDate":
      form.endDate = el.value;
      if (el.value && form.startDate) form.daySpan = dayDiff(form.startDate, el.value);
      break;
    default:
      return;
  }
  document.getElementById("entrySummary")!.textContent = entryFormSummary(form);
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
    const clicked = e.target as HTMLElement | null;
    if (colorMenu) {
      const { el, trigger } = colorMenu;
      if (el.contains(clicked)) {
        const swatch = clicked?.closest<HTMLElement>("[data-color]");
        if (swatch) void handlePickColor(swatch.dataset.color!);
        return;
      }
      closeColorMenu();
      if (trigger.contains(clicked)) return;
    }

    if (projectFilterMenu) {
      const { el, trigger } = projectFilterMenu;
      if (el.contains(clicked)) {
        const option = clicked?.closest<HTMLElement>("[data-filter-option]");
        if (option) handlePickReportProject(option.dataset.filterOption!);
        return;
      }
      closeProjectFilterMenu();
      if (trigger.contains(clicked)) return;
    }

    const target = clicked?.closest<HTMLElement>(
      "button, [data-tab], [data-select-project], [data-recent-idx], [data-archive], [data-restore], [data-report-mode], [data-filter-project], [data-delete-entry]"
    );
    if (!target) return;

    if (target.dataset.tab) {
      const nextTab = target.dataset.tab as TabId;
      ui.tab = nextTab;
      ui.entryForm = null;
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

    if (target.dataset.selectProject && ui.entryForm) {
      ui.entryForm.projectId = Number(target.dataset.selectProject);
      render();
      document.getElementById("entryTask")?.focus();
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
      if (ui.timeEdit === "new") {
        // Still choosing the start time: only fill in the project and task.
        render();
        document.getElementById("timeEditInput")?.focus();
        return;
      }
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

    if (target.id === "btnStartEarlier") {
      openTimeEdit("new");
      return;
    }

    if (target.dataset.addEntry !== undefined) {
      openEntryForm(null);
      return;
    }

    if (target.dataset.editEntry) {
      const id = Number(target.dataset.editEntry);
      const entry = ui.report?.entries.find((x) => x.id === id);
      if (entry) openEntryForm(entry);
      return;
    }

    if (target.id === "btnSaveEntry") {
      void handleSaveEntryForm();
      return;
    }

    if (target.id === "btnCancelEntry") {
      closeEntryForm();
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

    if (target.dataset.colorFor) {
      openColorMenu(target);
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

    if (target.id === "btnReportProjectFilter") {
      openProjectFilterMenu(target);
      return;
    }

    if (target.id === "btnClearProjectFilter" || target.id === "btnClearProjectFilterEmpty") {
      ui.reportProjectId = null;
      render();
      document.getElementById("btnReportProjectFilter")?.focus({ preventScroll: true });
      return;
    }

    if (target.dataset.filterProject) {
      ui.reportProjectId = Number(target.dataset.filterProject);
      render();
      document.getElementById("btnReportProjectFilter")?.focus({ preventScroll: true });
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
    } else if (ui.entryForm) {
      updateEntryDraft(ui.entryForm, el);
    }
  });

  // Floating menus are anchored to their buttons, so they can't follow a scroll.
  bodyEl.addEventListener(
    "scroll",
    () => {
      closeColorMenu();
      closeProjectFilterMenu();
    },
    true
  );

  root.addEventListener("keydown", (e) => {
    if (colorMenu) {
      handleColorMenuKey(e);
      return;
    }
    if (projectFilterMenu) {
      handleProjectFilterMenuKey(e);
      return;
    }
    if (e.key !== "Enter") return;
    const el = e.target as HTMLElement | null;
    if (!el) return;
    if (el.id === "taskInput") {
      void handleStartTask();
    } else if (el.id === "newProjInput") {
      void handleCreateProject();
    } else if (el.id === "timeEditInput") {
      void handleSaveTimeEdit();
    } else if (ui.entryForm && el instanceof HTMLInputElement) {
      void handleSaveEntryForm();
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
  closeColorMenu();
  closeProjectFilterMenu();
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
    if (colorMenu) {
      const { trigger } = colorMenu;
      closeColorMenu();
      trigger.focus();
      return;
    }
    if (projectFilterMenu) {
      const { trigger } = projectFilterMenu;
      closeProjectFilterMenu();
      trigger.focus();
      return;
    }
    if (ui.timeEdit) {
      closeTimeEdit();
      return;
    }
    if (ui.entryForm) {
      closeEntryForm();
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
    closeColorMenu();
    closeProjectFilterMenu();
    ui.report = null;
    ui.timeEdit = null;
    ui.entryForm = null;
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
