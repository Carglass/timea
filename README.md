<img src="assets/icon.svg" width="64" height="64" alt="Timea">

# Timea

Minimal cross-platform menu bar time tracker built with Tauri v2, Rust, and SQLite.

## Features

- **One-click time tracking:** Click the menu bar / tray icon to pick a project, type a task, and start.
- **Always-visible status:**
  - **Windows:** Distinct tray icons for idle (orange clock), running (green play triangle), and paused (amber pause bars), plus live elapsed time in the tray tooltip. Clicking the icon always opens the menu, where you can pause/resume or finish.
  - **macOS:** Adaptive clock, play, and pause icons with a live timer (`MM:SS` / `HH:MM:SS`) in the menu bar. Clicking the icon always opens the menu, where you can pause/resume or finish.
  - **Linux (KDE / GNOME):** Live timer readout via AppIndicator/StatusNotifierItem with a quick menu for Pause/Resume, Finish & Log, Projects, and Reports.
- **Fix forgotten timers:** Click "Started HH:MM ✎" on a running timer to move its start time, or use "Finish at an earlier time…" when you forgot to stop it. Times resolve to their most recent occurrence (today, or yesterday if that time is still ahead).
- **Start late:** Forgot to start the timer? "Started earlier…" starts it as of a time you pick.
- **Add and edit sessions:** Log a session you forgot entirely with "+ Add past session" (Timer) or "+ Add session" (Reports), and click ✎ on any logged entry to change its start and end. Time spent paused stays excluded when you edit.
- **Pauses on standby:** If the computer sleeps while a timer runs, Timea pauses it as of the moment it went to sleep (within ~20 s), so the time asleep isn't logged.
- **Gentle "not tracking" reminder:** After 5 minutes of active use with no timer running (or a paused one), Timea shows a quiet, low-urgency notification and a "Not tracking" hint by the tray icon, repeating at most every 30 minutes. Activity comes from input idle time (Wayland `ext-idle-notify` on Linux, e.g. KDE Plasma, with GNOME Mutter / freedesktop ScreenSaver D-Bus fallbacks; CoreGraphics on macOS, `GetLastInputInfo` on Windows). Being idle for 3+ minutes counts as away, and 10+ minutes resets the countdown.
- **Projects:** Add projects, pick their color from the Google Calendar palette (changeable any time), and archive/restore them without losing historical entries.
- **Daily & Weekly Reports:** Inspect the current day/week or pick any past date/week, filter by project, and view totals, project breakdowns, and a 7-day weekly bar chart.
- **Local-first persistence:** Stored in a local SQLite database (`timea.db`) inside the OS app data directory, including crash-safe active timer recovery.

## Development

Tool versions (Rust with rustfmt + clippy, Node, pnpm) are pinned in [`mise.toml`](mise.toml) and used by CI too.

1. Install [mise](https://mise.jdx.dev/getting-started.html) and [activate it in your shell](https://mise.jdx.dev/getting-started.html#activate-mise) (or prefix commands with `mise exec --`).
2. Install the pinned tools from the repo root:

   ```bash
   mise trust   # first time only
   mise install
   ```

3. Install the Tauri [system dependencies](https://v2.tauri.app/start/prerequisites/#system-dependencies) for your OS (e.g. WebKitGTK on Linux).

To bump a tool, edit `mise.toml` (or run `mise use rust@<version>`) and commit it. For pnpm, change `packageManager` in `package.json` first: it is the source of truth that pnpm itself enforces, and CI fails if `mise.toml` pins a different pnpm.

Then:

```bash
pnpm install
pnpm test
pnpm tauri dev
```

### Build release bundle

```bash
pnpm tauri build
```

### Release a new version

1. Set `version` in `src-tauri/Cargo.toml`, the only place it is defined, then run `cargo update --workspace` to refresh `Cargo.lock` and commit both.
2. Push a matching tag (e.g. `v0.2.0`). The release workflow stops if the tag and version differ.
3. Review and publish the draft GitHub Release.

### Rust tests

```bash
cd src-tauri && cargo test
```
