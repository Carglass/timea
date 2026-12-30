use std::collections::HashMap;
use std::path::Path;

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, Weekday};
use rusqlite::{params, Connection, OptionalExtension};

use crate::models::{
    ActiveSession, AppStateSnapshot, DailyBucket, Project, ProjectTotal, RecentTask, Report,
    TimeEntry,
};
use crate::runtime::CachedActiveSession;

pub struct Database {
    conn: Connection,
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create data directory: {e}"))?;
        }
        let conn =
            Connection::open(path).map_err(|e| format!("failed to open sqlite database: {e}"))?;
        let db = Self { conn };
        db.init()?;
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory()
            .map_err(|e| format!("failed to open in-memory sqlite database: {e}"))?;
        let db = Self { conn };
        db.init()?;
        Ok(db)
    }

    fn init(&self) -> Result<(), String> {
        // Cap prepared statement cache so memory stays minimal over long uptimes.
        self.conn.set_prepared_statement_cache_capacity(16);

        self.conn
            .execute_batch(
                "
                PRAGMA foreign_keys = ON;
                PRAGMA journal_mode = WAL;
                PRAGMA synchronous = NORMAL;
                PRAGMA cache_size = -256;
                PRAGMA mmap_size = 0;
                PRAGMA wal_autocheckpoint = 100;
                PRAGMA temp_store = MEMORY;

                CREATE TABLE IF NOT EXISTS projects (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    name TEXT NOT NULL,
                    color TEXT NOT NULL DEFAULT '#ea580c',
                    archived INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS time_entries (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    project_id INTEGER NOT NULL REFERENCES projects(id),
                    task TEXT NOT NULL,
                    started_at TEXT NOT NULL,
                    ended_at TEXT NOT NULL,
                    duration_secs INTEGER NOT NULL,
                    local_date TEXT NOT NULL
                );

                DROP INDEX IF EXISTS idx_time_entries_local_date;
                CREATE INDEX IF NOT EXISTS idx_time_entries_local_date_id
                    ON time_entries(local_date, id DESC);
                CREATE INDEX IF NOT EXISTS idx_time_entries_project_task_id
                    ON time_entries(project_id, task, id DESC);

                CREATE TABLE IF NOT EXISTS active_session (
                    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
                    project_id INTEGER NOT NULL REFERENCES projects(id),
                    task TEXT NOT NULL,
                    started_at TEXT NOT NULL,
                    accumulated_secs INTEGER NOT NULL DEFAULT 0,
                    resumed_at TEXT
                );
                ",
            )
            .map_err(|e| format!("failed to initialize database schema: {e}"))?;

        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM projects", [], |row| row.get(0))
            .map_err(|e| format!("failed to count projects: {e}"))?;

        if count == 0 {
            let now = Local::now().to_rfc3339();
            self.conn
                .execute(
                    "INSERT INTO projects (name, color, archived, created_at) VALUES (?1, ?2, 0, ?3)",
                    params!["General", "#ea580c", now],
                )
                .map_err(|e| format!("failed to seed default project: {e}"))?;
        }

        Ok(())
    }

    /// Ask SQLite to release unused page cache memory back to the allocator.
    pub fn shrink_memory(&self) {
        let _ = self.conn.execute_batch("PRAGMA shrink_memory;");
    }

    pub fn get_snapshot(&self) -> Result<AppStateSnapshot, String> {
        self.get_snapshot_at(Local::now())
    }

    pub fn get_snapshot_at(&self, now: DateTime<Local>) -> Result<AppStateSnapshot, String> {
        Ok(AppStateSnapshot {
            projects: self.list_projects()?,
            active_session: self.get_active_session_at(now)?,
            recent_tasks: self.list_recent_tasks(5)?,
        })
    }

    pub fn list_projects(&self) -> Result<Vec<Project>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT id, name, color, archived, created_at
                 FROM projects
                 ORDER BY archived ASC, id ASC",
            )
            .map_err(|e| format!("failed to prepare projects query: {e}"))?;

        let rows = stmt
            .query_map([], |row| {
                Ok(Project {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    color: row.get(2)?,
                    archived: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                })
            })
            .map_err(|e| format!("failed to query projects: {e}"))?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("failed to read project row: {e}"))
    }

    pub fn create_project(&self, name: &str, color: &str) -> Result<Project, String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Project name cannot be empty".to_string());
        }
        let color = if color.trim().is_empty() {
            "#ea580c"
        } else {
            color.trim()
        };
        let created_at = Local::now().to_rfc3339();
        self.conn
            .execute(
                "INSERT INTO projects (name, color, archived, created_at) VALUES (?1, ?2, 0, ?3)",
                params![trimmed, color, created_at],
            )
            .map_err(|e| format!("failed to create project: {e}"))?;

        let id = self.conn.last_insert_rowid();
        Ok(Project {
            id,
            name: trimmed.to_string(),
            color: color.to_string(),
            archived: false,
            created_at,
        })
    }

    pub fn set_project_archived(&self, id: i64, archived: bool) -> Result<(), String> {
        let updated = self
            .conn
            .execute(
                "UPDATE projects SET archived = ?1 WHERE id = ?2",
                params![if archived { 1 } else { 0 }, id],
            )
            .map_err(|e| format!("failed to update project archive state: {e}"))?;
        if updated == 0 {
            return Err(format!("Project {id} not found"));
        }
        Ok(())
    }

    pub fn set_project_color(&self, id: i64, color: &str) -> Result<(), String> {
        let updated = self
            .conn
            .execute(
                "UPDATE projects SET color = ?1 WHERE id = ?2",
                params![color, id],
            )
            .map_err(|e| format!("failed to update project color: {e}"))?;
        if updated == 0 {
            return Err(format!("Project {id} not found"));
        }
        Ok(())
    }

    pub fn get_cached_active_session(&self) -> Result<Option<CachedActiveSession>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT a.project_id, p.name, p.color, a.task, a.started_at, a.accumulated_secs, a.resumed_at
                 FROM active_session a
                 JOIN projects p ON p.id = a.project_id
                 WHERE a.singleton = 1",
            )
            .map_err(|e| format!("failed to prepare active session query: {e}"))?;

        let row = stmt
            .query_row([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, Option<String>>(6)?,
                ))
            })
            .optional()
            .map_err(|e| format!("failed to read active session: {e}"))?;

        let Some((
            project_id,
            project_name,
            project_color,
            task,
            started_at,
            accumulated_secs,
            resumed_at,
        )) = row
        else {
            return Ok(None);
        };

        let parsed_resumed = resumed_at.and_then(|ts| {
            DateTime::parse_from_rfc3339(&ts)
                .ok()
                .map(|dt| dt.with_timezone(&Local))
        });

        Ok(Some(CachedActiveSession {
            project_id,
            project_name,
            project_color,
            task,
            started_at,
            accumulated_secs,
            resumed_at: parsed_resumed,
        }))
    }

    pub fn get_active_session(&self) -> Result<Option<ActiveSession>, String> {
        self.get_active_session_at(Local::now())
    }

    pub fn get_active_session_at(
        &self,
        now: DateTime<Local>,
    ) -> Result<Option<ActiveSession>, String> {
        Ok(self
            .get_cached_active_session()?
            .map(|cached| cached.to_active_session(now)))
    }

    pub fn start_task(&self, project_id: i64, task: &str) -> Result<ActiveSession, String> {
        self.start_task_at(project_id, task, Local::now())
    }

    pub fn start_task_at(
        &self,
        project_id: i64,
        task: &str,
        now: DateTime<Local>,
    ) -> Result<ActiveSession, String> {
        self.start_task_from(project_id, task, now, now)
    }

    /// Start a timer as if it had been started at `started_at` (for when the
    /// user forgot to start it). The time since then counts as tracked.
    pub fn start_task_from(
        &self,
        project_id: i64,
        task: &str,
        started_at: DateTime<Local>,
        now: DateTime<Local>,
    ) -> Result<ActiveSession, String> {
        if started_at > now {
            return Err("Start time cannot be in the future".to_string());
        }
        if self.get_active_session_at(now)?.is_some() {
            return Err("A timer is already active. Finish or discard it first.".to_string());
        }

        self.ensure_project_accepts_tasks(project_id)?;
        let task_clean = clean_task(task);

        let ts = started_at.to_rfc3339();
        self.conn
            .execute(
                "INSERT INTO active_session (singleton, project_id, task, started_at, accumulated_secs, resumed_at)
                 VALUES (1, ?1, ?2, ?3, 0, ?3)",
                params![project_id, task_clean, ts],
            )
            .map_err(|e| format!("failed to start active session: {e}"))?;

        self.get_active_session_at(now)?
            .ok_or_else(|| "active session missing after insert".to_string())
    }

    fn ensure_project_accepts_tasks(&self, project_id: i64) -> Result<(), String> {
        let archived: Option<i64> = self
            .conn
            .query_row(
                "SELECT archived FROM projects WHERE id = ?1",
                params![project_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| format!("failed to look up project: {e}"))?;

        match archived {
            None => Err("Selected project does not exist".to_string()),
            Some(0) => Ok(()),
            Some(_) => Err("Cannot track time on an archived project".to_string()),
        }
    }

    pub fn toggle_pause(&self) -> Result<Option<ActiveSession>, String> {
        self.toggle_pause_at(Local::now())
    }

    pub fn toggle_pause_at(&self, now: DateTime<Local>) -> Result<Option<ActiveSession>, String> {
        let row = self
            .conn
            .query_row(
                "SELECT accumulated_secs, resumed_at FROM active_session WHERE singleton = 1",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()
            .map_err(|e| format!("failed to query active session for pause toggle: {e}"))?;

        let Some((accumulated, resumed_at)) = row else {
            return Ok(None);
        };

        match resumed_at {
            Some(ts) => {
                // Currently running -> pause
                let extra = DateTime::parse_from_rfc3339(&ts)
                    .map(|dt| (now - dt.with_timezone(&Local)).num_seconds().max(0))
                    .unwrap_or(0);
                let new_accum = accumulated + extra;
                self.conn
                    .execute(
                        "UPDATE active_session SET accumulated_secs = ?1, resumed_at = NULL WHERE singleton = 1",
                        params![new_accum],
                    )
                    .map_err(|e| format!("failed to pause session: {e}"))?;
            }
            None => {
                // Currently paused -> resume
                let ts = now.to_rfc3339();
                self.conn
                    .execute(
                        "UPDATE active_session SET resumed_at = ?1 WHERE singleton = 1",
                        params![ts],
                    )
                    .map_err(|e| format!("failed to resume session: {e}"))?;
            }
        }

        self.get_active_session_at(now)
    }

    /// Pause a running session as of `paused_at` (which may be in the past, e.g.
    /// the moment the machine went to standby). No-op if nothing is running.
    /// Returns `true` if a running session was paused.
    pub fn pause_running_at(&self, paused_at: DateTime<Local>) -> Result<bool, String> {
        let Some(cached) = self.get_cached_active_session()? else {
            return Ok(false);
        };
        if cached.resumed_at.is_none() {
            return Ok(false);
        }
        let new_accum = cached.elapsed_secs_at(paused_at);
        self.conn
            .execute(
                "UPDATE active_session SET accumulated_secs = ?1, resumed_at = NULL WHERE singleton = 1",
                params![new_accum],
            )
            .map_err(|e| format!("failed to pause session: {e}"))?;
        Ok(true)
    }

    /// Override when the active session started. Tracked time shifts by the
    /// same amount (an earlier start adds time, a later start removes it), so
    /// existing pauses are preserved. The uninterrupted stretch since the last
    /// resume is kept, and tracked time never exceeds the wall-clock span.
    pub fn set_active_start_at(
        &self,
        started_at: DateTime<Local>,
        now: DateTime<Local>,
    ) -> Result<Option<ActiveSession>, String> {
        let Some(cached) = self.get_cached_active_session()? else {
            return Ok(None);
        };
        if started_at > now {
            return Err("Start time cannot be in the future".to_string());
        }
        let old_start = parse_local(&cached.started_at).unwrap_or(now);
        let delta = (old_start - started_at).num_seconds();

        let (accumulated, resumed_at) = match cached.resumed_at {
            Some(resumed) if resumed > started_at => {
                let cap = (resumed - started_at).num_seconds();
                let accum = (cached.accumulated_secs + delta).clamp(0, cap);
                (accum, Some(resumed))
            }
            // New start falls inside the current running stretch.
            Some(_) => (0, Some(started_at)),
            None => {
                let cap = (now - started_at).num_seconds();
                ((cached.accumulated_secs + delta).clamp(0, cap), None)
            }
        };

        self.conn
            .execute(
                "UPDATE active_session SET started_at = ?1, accumulated_secs = ?2, resumed_at = ?3
                 WHERE singleton = 1",
                params![
                    started_at.to_rfc3339(),
                    accumulated,
                    resumed_at.map(|r| r.to_rfc3339())
                ],
            )
            .map_err(|e| format!("failed to update start time: {e}"))?;

        self.get_active_session_at(now)
    }

    pub fn finish_task(&self) -> Result<Option<TimeEntry>, String> {
        self.finish_task_at(Local::now())
    }

    pub fn finish_task_at(&self, now: DateTime<Local>) -> Result<Option<TimeEntry>, String> {
        self.finish_task_ending_at(now, now)
    }

    /// Finish the active session as if it had ended at `ended_at` (for when the
    /// user forgot to stop the timer). `ended_at` must lie between the session
    /// start and `now`; the logged duration never exceeds the wall-clock span.
    pub fn finish_task_ending_at(
        &self,
        ended_at: DateTime<Local>,
        now: DateTime<Local>,
    ) -> Result<Option<TimeEntry>, String> {
        let Some(cached) = self.get_cached_active_session()? else {
            return Ok(None);
        };
        if ended_at > now {
            return Err("End time cannot be in the future".to_string());
        }
        let started = parse_local(&cached.started_at);
        if started.is_some_and(|s| ended_at <= s) {
            return Err("End time must be after the start time".to_string());
        }

        let span_secs = started
            .map(|s| (ended_at - s).num_seconds())
            .unwrap_or(i64::MAX);
        let active = cached.to_active_session(ended_at);
        let duration_secs = active.elapsed_secs.min(span_secs).max(1);
        let ended_at = ended_at.to_rfc3339();
        let local_date = started
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| now.format("%Y-%m-%d").to_string());

        // Atomically insert time_entry and clear active_session in a single WAL commit.
        self.conn
            .execute_batch("SAVEPOINT finish_task")
            .map_err(|e| format!("failed to start finish transaction: {e}"))?;

        let write_result = (|| -> Result<i64, String> {
            self.conn
                .execute(
                    "INSERT INTO time_entries (project_id, task, started_at, ended_at, duration_secs, local_date)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        active.project_id,
                        active.task,
                        active.started_at,
                        ended_at,
                        duration_secs,
                        local_date
                    ],
                )
                .map_err(|e| format!("failed to log finished task: {e}"))?;

            let entry_id = self.conn.last_insert_rowid();

            self.conn
                .execute("DELETE FROM active_session WHERE singleton = 1", [])
                .map_err(|e| format!("failed to clear active session: {e}"))?;

            Ok(entry_id)
        })();

        let entry_id = match write_result {
            Ok(id) => {
                self.conn
                    .execute_batch("RELEASE SAVEPOINT finish_task")
                    .map_err(|e| format!("failed to commit finish transaction: {e}"))?;
                id
            }
            Err(err) => {
                let _ = self.conn.execute_batch(
                    "ROLLBACK TO SAVEPOINT finish_task; RELEASE SAVEPOINT finish_task",
                );
                return Err(err);
            }
        };

        let archived: i64 = self
            .conn
            .query_row(
                "SELECT archived FROM projects WHERE id = ?1",
                params![active.project_id],
                |row| row.get(0),
            )
            .unwrap_or(0);

        Ok(Some(TimeEntry {
            id: entry_id,
            project_id: active.project_id,
            project_name: active.project_name,
            project_color: active.project_color,
            project_archived: archived != 0,
            task: active.task,
            started_at: active.started_at,
            ended_at,
            duration_secs,
            local_date,
        }))
    }

    pub fn discard_task(&self) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM active_session WHERE singleton = 1", [])
            .map_err(|e| format!("failed to discard active session: {e}"))?;
        Ok(())
    }

    /// Log a complete session after the fact.
    pub fn add_entry(
        &self,
        project_id: i64,
        task: &str,
        started_at: DateTime<Local>,
        ended_at: DateTime<Local>,
        now: DateTime<Local>,
    ) -> Result<TimeEntry, String> {
        let duration_secs = entry_span_secs(started_at, ended_at, now)?;
        self.ensure_project_accepts_tasks(project_id)?;

        self.conn
            .execute(
                "INSERT INTO time_entries (project_id, task, started_at, ended_at, duration_secs, local_date)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    project_id,
                    clean_task(task),
                    started_at.to_rfc3339(),
                    ended_at.to_rfc3339(),
                    duration_secs,
                    started_at.format("%Y-%m-%d").to_string()
                ],
            )
            .map_err(|e| format!("failed to add time entry: {e}"))?;

        self.get_entry(self.conn.last_insert_rowid())
    }

    /// Change when a logged session started and ended. Time spent paused is
    /// preserved, so the duration changes by as much as the wall-clock span.
    pub fn update_entry_times(
        &self,
        id: i64,
        started_at: DateTime<Local>,
        ended_at: DateTime<Local>,
        now: DateTime<Local>,
    ) -> Result<TimeEntry, String> {
        let span_secs = entry_span_secs(started_at, ended_at, now)?;
        let entry = self.get_entry(id)?;
        let paused_secs = match (parse_local(&entry.started_at), parse_local(&entry.ended_at)) {
            (Some(start), Some(end)) => ((end - start).num_seconds() - entry.duration_secs).max(0),
            _ => 0,
        };
        let duration_secs = span_secs - paused_secs;
        if duration_secs <= 0 {
            return Err("Session must be longer than its paused time".to_string());
        }

        self.conn
            .execute(
                "UPDATE time_entries
                 SET started_at = ?1, ended_at = ?2, duration_secs = ?3, local_date = ?4
                 WHERE id = ?5",
                params![
                    started_at.to_rfc3339(),
                    ended_at.to_rfc3339(),
                    duration_secs,
                    started_at.format("%Y-%m-%d").to_string(),
                    id
                ],
            )
            .map_err(|e| format!("failed to update time entry: {e}"))?;

        self.get_entry(id)
    }

    fn get_entry(&self, id: i64) -> Result<TimeEntry, String> {
        self.conn
            .query_row(
                "SELECT te.id, te.project_id, p.name, p.color, p.archived, te.task,
                        te.started_at, te.ended_at, te.duration_secs, te.local_date
                 FROM time_entries te
                 JOIN projects p ON p.id = te.project_id
                 WHERE te.id = ?1",
                params![id],
                time_entry_from_row,
            )
            .optional()
            .map_err(|e| format!("failed to read time entry: {e}"))?
            .ok_or_else(|| "This session no longer exists".to_string())
    }

    pub fn delete_entry(&self, id: i64) -> Result<(), String> {
        self.conn
            .execute("DELETE FROM time_entries WHERE id = ?1", params![id])
            .map_err(|e| format!("failed to delete time entry: {e}"))?;
        Ok(())
    }

    fn list_recent_tasks(&self, limit: usize) -> Result<Vec<RecentTask>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT te.project_id, p.name, p.color, te.task
                 FROM time_entries te
                 JOIN projects p ON p.id = te.project_id
                 WHERE p.archived = 0
                 GROUP BY te.project_id, te.task
                 ORDER BY MAX(te.id) DESC
                 LIMIT ?1",
            )
            .map_err(|e| format!("failed to prepare recent tasks query: {e}"))?;

        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok(RecentTask {
                    project_id: row.get(0)?,
                    project_name: row.get(1)?,
                    project_color: row.get(2)?,
                    task: row.get(3)?,
                })
            })
            .map_err(|e| format!("failed to query recent tasks: {e}"))?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("failed to read recent task row: {e}"))
    }

    pub fn get_daily_report(&self, date_str: &str) -> Result<Report, String> {
        let date = NaiveDate::parse_from_str(date_str, "%Y-%m-%d")
            .map_err(|e| format!("invalid date '{date_str}': {e}"))?;
        let d = date.format("%Y-%m-%d").to_string();
        let entries = self.query_entries_between(&d, &d)?;
        let (total_secs, by_project) = aggregate_entries(&entries);

        Ok(Report {
            mode: "daily".to_string(),
            start_date: d.clone(),
            end_date: d,
            total_secs,
            by_project,
            by_day: Vec::new(),
            entries,
        })
    }

    /// Returns the Monday–Sunday weekly report containing `date_str` (`YYYY-MM-DD`).
    pub fn get_weekly_report(&self, date_str: &str) -> Result<Report, String> {
        let date = NaiveDate::parse_from_str(date_str, "%Y-%m-%d")
            .map_err(|e| format!("invalid date '{date_str}': {e}"))?;
        let days_from_mon = date.weekday().num_days_from_monday() as i64;
        let monday = date - Duration::days(days_from_mon);
        let sunday = monday + Duration::days(6);

        let start_date = monday.format("%Y-%m-%d").to_string();
        let end_date = sunday.format("%Y-%m-%d").to_string();
        let entries = self.query_entries_between(&start_date, &end_date)?;
        let (total_secs, by_project) = aggregate_entries(&entries);

        let mut day_totals: HashMap<String, i64> = HashMap::new();
        for entry in &entries {
            *day_totals.entry(entry.local_date.clone()).or_insert(0) += entry.duration_secs;
        }

        let by_day = (0..7)
            .map(|offset| {
                let d = monday + Duration::days(offset);
                let key = d.format("%Y-%m-%d").to_string();
                let label = match d.weekday() {
                    Weekday::Mon => "Mon",
                    Weekday::Tue => "Tue",
                    Weekday::Wed => "Wed",
                    Weekday::Thu => "Thu",
                    Weekday::Fri => "Fri",
                    Weekday::Sat => "Sat",
                    Weekday::Sun => "Sun",
                };
                DailyBucket {
                    total_secs: *day_totals.get(&key).unwrap_or(&0),
                    date: key,
                    weekday: label.to_string(),
                }
            })
            .collect();

        Ok(Report {
            mode: "weekly".to_string(),
            start_date,
            end_date,
            total_secs,
            by_project,
            by_day,
            entries,
        })
    }

    fn query_entries_between(
        &self,
        start_date: &str,
        end_date: &str,
    ) -> Result<Vec<TimeEntry>, String> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT te.id, te.project_id, p.name, p.color, p.archived, te.task,
                        te.started_at, te.ended_at, te.duration_secs, te.local_date
                 FROM time_entries te
                 JOIN projects p ON p.id = te.project_id
                 WHERE te.local_date >= ?1 AND te.local_date <= ?2
                 ORDER BY te.local_date DESC, julianday(te.started_at) DESC, te.id DESC",
            )
            .map_err(|e| format!("failed to prepare entries query: {e}"))?;

        let rows = stmt
            .query_map(params![start_date, end_date], time_entry_from_row)
            .map_err(|e| format!("failed to query time entries: {e}"))?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("failed to read time entry row: {e}"))
    }
}

fn time_entry_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TimeEntry> {
    Ok(TimeEntry {
        id: row.get(0)?,
        project_id: row.get(1)?,
        project_name: row.get(2)?,
        project_color: row.get(3)?,
        project_archived: row.get::<_, i64>(4)? != 0,
        task: row.get(5)?,
        started_at: row.get(6)?,
        ended_at: row.get(7)?,
        duration_secs: row.get(8)?,
        local_date: row.get(9)?,
    })
}

fn clean_task(task: &str) -> String {
    match task.trim() {
        "" => "General work".to_string(),
        t => t.to_string(),
    }
}

/// Validate user-entered session times and return the seconds between them.
fn entry_span_secs(
    started_at: DateTime<Local>,
    ended_at: DateTime<Local>,
    now: DateTime<Local>,
) -> Result<i64, String> {
    if ended_at > now {
        return Err("End time cannot be in the future".to_string());
    }
    let secs = (ended_at - started_at).num_seconds();
    if secs <= 0 {
        return Err("End time must be after the start time".to_string());
    }
    Ok(secs)
}

/// Parse a stored RFC3339 timestamp into local time.
pub fn parse_local(ts: &str) -> Option<DateTime<Local>> {
    DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|dt| dt.with_timezone(&Local))
}

fn aggregate_entries(entries: &[TimeEntry]) -> (i64, Vec<ProjectTotal>) {
    let mut total_secs = 0i64;
    let mut map: HashMap<i64, ProjectTotal> = HashMap::new();

    for e in entries {
        total_secs += e.duration_secs;
        map.entry(e.project_id)
            .and_modify(|pt| pt.total_secs += e.duration_secs)
            .or_insert_with(|| ProjectTotal {
                project_id: e.project_id,
                project_name: e.project_name.clone(),
                project_color: e.project_color.clone(),
                project_archived: e.project_archived,
                total_secs: e.duration_secs,
            });
    }

    let mut by_project: Vec<ProjectTotal> = map.into_values().collect();
    by_project.sort_by(|a, b| {
        b.total_secs
            .cmp(&a.total_secs)
            .then_with(|| a.project_id.cmp(&b.project_id))
    });
    (total_secs, by_project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::TimerStatus;
    use chrono::TimeZone;

    fn local_dt(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(y, m, d, h, min, s)
            .single()
            .expect("valid local datetime")
    }

    #[test]
    fn seeds_default_project_on_init() {
        let db = Database::open_in_memory().unwrap();
        let projects = db.list_projects().unwrap();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].name, "General");
        assert!(!projects[0].archived);
    }

    #[test]
    fn timer_lifecycle_start_pause_resume_finish() {
        let db = Database::open_in_memory().unwrap();
        let proj = db.create_project("Timea", "#2563eb").unwrap();

        let t0 = local_dt(2026, 12, 16, 9, 0, 0);
        let active = db.start_task_at(proj.id, "Build tray icon", t0).unwrap();
        assert_eq!(active.status, TimerStatus::Running);
        assert_eq!(active.elapsed_secs, 0);

        // 10 minutes pass -> pause
        let t1 = t0 + Duration::minutes(10);
        let paused = db.toggle_pause_at(t1).unwrap().unwrap();
        assert_eq!(paused.status, TimerStatus::Paused);
        assert_eq!(paused.elapsed_secs, 600);

        // 30 minutes pass while paused -> elapsed stays 600s
        let t2 = t1 + Duration::minutes(30);
        let still_paused = db.get_active_session_at(t2).unwrap().unwrap();
        assert_eq!(still_paused.elapsed_secs, 600);

        // Resume at t2
        let resumed = db.toggle_pause_at(t2).unwrap().unwrap();
        assert_eq!(resumed.status, TimerStatus::Running);
        assert_eq!(resumed.elapsed_secs, 600);

        // 5 more minutes pass -> finish (total 15 min = 900s)
        let t3 = t2 + Duration::minutes(5);
        let entry = db.finish_task_at(t3).unwrap().unwrap();
        assert_eq!(entry.duration_secs, 900);
        assert_eq!(entry.task, "Build tray icon");
        assert_eq!(entry.local_date, "2026-12-16");
        assert!(db.get_active_session_at(t3).unwrap().is_none());
    }

    #[test]
    fn discard_clears_active_without_logging() {
        let db = Database::open_in_memory().unwrap();
        let projects = db.list_projects().unwrap();
        let t0 = local_dt(2026, 12, 16, 11, 0, 0);
        db.start_task_at(projects[0].id, "Accidental start", t0)
            .unwrap();
        db.discard_task().unwrap();
        assert!(db.get_active_session_at(t0).unwrap().is_none());
        let report = db.get_daily_report("2026-12-16").unwrap();
        assert_eq!(report.total_secs, 0);
        assert!(report.entries.is_empty());
    }

    #[test]
    fn changing_project_color_applies_to_active_session_and_history() {
        let db = Database::open_in_memory().unwrap();
        let proj = db.create_project("Timea", "#039be5").unwrap();
        let t0 = local_dt(2026, 12, 16, 9, 0, 0);
        db.start_task_at(proj.id, "Logged", t0).unwrap();
        let t1 = t0 + Duration::minutes(10);
        db.finish_task_at(t1).unwrap();
        db.start_task_at(proj.id, "Running", t1).unwrap();

        db.set_project_color(proj.id, "#8e24aa").unwrap();

        let snapshot = db.get_snapshot_at(t1).unwrap();
        assert_eq!(snapshot.active_session.unwrap().project_color, "#8e24aa");
        assert_eq!(snapshot.recent_tasks[0].project_color, "#8e24aa");
        let report = db.get_daily_report("2026-12-16").unwrap();
        assert_eq!(report.by_project[0].project_color, "#8e24aa");
        assert_eq!(report.entries[0].project_color, "#8e24aa");
        assert!(db.set_project_color(999, "#8e24aa").is_err());
    }

    #[test]
    fn archived_projects_cannot_start_new_tasks_but_stay_in_reports() {
        let db = Database::open_in_memory().unwrap();
        let legacy = db.create_project("Legacy", "#16a34a").unwrap();

        let t0 = local_dt(2026, 12, 15, 14, 0, 0);
        db.start_task_at(legacy.id, "Cleanup scripts", t0).unwrap();
        db.finish_task_at(t0 + Duration::minutes(45)).unwrap();

        db.set_project_archived(legacy.id, true).unwrap();

        // Starting on archived project should error
        let err = db.start_task_at(legacy.id, "More work", t0 + Duration::hours(1));
        assert!(err.is_err());

        // Daily report still shows the archived project and marks it archived
        let report = db.get_daily_report("2026-12-15").unwrap();
        assert_eq!(report.total_secs, 2700);
        assert_eq!(report.by_project.len(), 1);
        assert_eq!(report.by_project[0].project_name, "Legacy");
        assert!(report.by_project[0].project_archived);

        // Unarchive restores ability to start tasks
        db.set_project_archived(legacy.id, false).unwrap();
        assert!(db
            .start_task_at(legacy.id, "Follow-up", t0 + Duration::hours(2))
            .is_ok());
    }

    #[test]
    fn weekly_report_aggregates_monday_through_sunday() {
        let db = Database::open_in_memory().unwrap();
        let p1 = db.create_project("Alpha", "#ea580c").unwrap();
        let p2 = db.create_project("Beta", "#2563eb").unwrap();

        // 2026-12-14 is Monday, 2026-12-20 is Sunday
        let mon = local_dt(2026, 12, 14, 10, 0, 0);
        db.start_task_at(p1.id, "Mon task", mon).unwrap();
        db.finish_task_at(mon + Duration::hours(2)).unwrap();

        let wed = local_dt(2026, 12, 16, 15, 0, 0);
        db.start_task_at(p2.id, "Wed task", wed).unwrap();
        db.finish_task_at(wed + Duration::minutes(90)).unwrap();

        // Prior week entry (Sunday Dec 13) should NOT appear in Dec 14–20 week
        let prev_sun = local_dt(2026, 12, 13, 18, 0, 0);
        db.start_task_at(p1.id, "Last week task", prev_sun).unwrap();
        db.finish_task_at(prev_sun + Duration::hours(1)).unwrap();

        let report = db.get_weekly_report("2026-12-16").unwrap();
        assert_eq!(report.start_date, "2026-12-14");
        assert_eq!(report.end_date, "2026-12-20");
        assert_eq!(report.total_secs, 7200 + 5400);
        assert_eq!(report.by_project.len(), 2);
        assert_eq!(report.by_project[0].project_name, "Alpha");
        assert_eq!(report.by_project[0].total_secs, 7200);
        assert_eq!(report.by_day.len(), 7);
        assert_eq!(report.by_day[0].weekday, "Mon");
        assert_eq!(report.by_day[0].total_secs, 7200);
        assert_eq!(report.by_day[2].weekday, "Wed");
        assert_eq!(report.by_day[2].total_secs, 5400);
        assert_eq!(report.entries.len(), 2);
    }

    #[test]
    fn format_timer_hms_formats_compactly() {
        assert_eq!(crate::models::format_timer_hms(0), "00:00");
        assert_eq!(crate::models::format_timer_hms(65), "01:05");
        assert_eq!(crate::models::format_timer_hms(3661), "01:01:01");
    }

    #[test]
    fn cached_active_session_matches_database_and_shrink_memory_succeeds() {
        let db = Database::open_in_memory().unwrap();
        let proj = db.create_project("Core", "#16a34a").unwrap();
        let t0 = local_dt(2026, 12, 19, 8, 30, 0);

        db.start_task_at(proj.id, "Benchmark", t0).unwrap();
        let cached = db.get_cached_active_session().unwrap().unwrap();
        let t1 = t0 + Duration::seconds(125);
        assert_eq!(
            cached.to_active_session(t1),
            db.get_active_session_at(t1).unwrap().unwrap()
        );

        db.toggle_pause_at(t1).unwrap();
        let cached_paused = db.get_cached_active_session().unwrap().unwrap();
        assert_eq!(cached_paused.status(), TimerStatus::Paused);
        assert_eq!(
            cached_paused.elapsed_secs_at(t1 + Duration::minutes(10)),
            125
        );

        db.shrink_memory();
    }

    #[test]
    fn pause_running_at_backdates_pause_to_standby_start() {
        let db = Database::open_in_memory().unwrap();
        let proj = db.create_project("Sleepy", "#16a34a").unwrap();
        let t0 = local_dt(2026, 12, 19, 9, 0, 0);
        db.start_task_at(proj.id, "Work", t0).unwrap();

        // Machine slept at 09:20 and woke at 11:00: only 20 minutes count.
        let slept_at = t0 + Duration::minutes(20);
        assert!(db.pause_running_at(slept_at).unwrap());
        let s = db
            .get_active_session_at(t0 + Duration::hours(2))
            .unwrap()
            .unwrap();
        assert_eq!(s.status, TimerStatus::Paused);
        assert_eq!(s.elapsed_secs, 1200);

        // Already paused / nothing active -> no-op
        assert!(!db.pause_running_at(slept_at).unwrap());
        db.discard_task().unwrap();
        assert!(!db.pause_running_at(slept_at).unwrap());
    }

    #[test]
    fn set_active_start_shifts_elapsed_and_keeps_pauses() {
        let db = Database::open_in_memory().unwrap();
        let proj = db.create_project("Late", "#2563eb").unwrap();
        let t0 = local_dt(2026, 12, 19, 10, 0, 0);
        db.start_task_at(proj.id, "Forgot to start", t0).unwrap();

        // Pause 10:10-10:30, resume, now is 10:40 -> 20 min tracked.
        db.toggle_pause_at(t0 + Duration::minutes(10)).unwrap();
        db.toggle_pause_at(t0 + Duration::minutes(30)).unwrap();
        let now = t0 + Duration::minutes(40);
        assert_eq!(
            db.get_active_session_at(now).unwrap().unwrap().elapsed_secs,
            1200
        );

        // Actually started at 09:45 -> +15 min, still running.
        let s = db
            .set_active_start_at(t0 - Duration::minutes(15), now)
            .unwrap()
            .unwrap();
        assert_eq!(s.status, TimerStatus::Running);
        assert_eq!(s.elapsed_secs, 2100);
        assert_eq!(s.started_at, (t0 - Duration::minutes(15)).to_rfc3339());
        // Keeps counting afterwards.
        assert_eq!(
            db.get_active_session_at(now + Duration::minutes(5))
                .unwrap()
                .unwrap()
                .elapsed_secs,
            2400
        );

        // Later start trims time, but never below zero / beyond wall span.
        let s = db
            .set_active_start_at(now - Duration::minutes(2), now)
            .unwrap()
            .unwrap();
        assert_eq!(s.elapsed_secs, 120);

        // Future start rejected.
        assert!(db
            .set_active_start_at(now + Duration::minutes(1), now)
            .is_err());
    }

    #[test]
    fn finish_with_earlier_end_time_logs_only_time_until_then() {
        let db = Database::open_in_memory().unwrap();
        let proj = db.create_project("Overrun", "#9333ea").unwrap();
        let t0 = local_dt(2026, 12, 18, 16, 0, 0);
        db.start_task_at(proj.id, "Left it running", t0).unwrap();

        let now = t0 + Duration::hours(17);
        // Before start / in the future -> rejected
        assert!(db
            .finish_task_ending_at(t0 - Duration::minutes(1), now)
            .is_err());
        assert!(db
            .finish_task_ending_at(now + Duration::minutes(1), now)
            .is_err());

        let entry = db
            .finish_task_ending_at(t0 + Duration::minutes(90), now)
            .unwrap()
            .unwrap();
        assert_eq!(entry.duration_secs, 5400);
        assert_eq!(entry.ended_at, (t0 + Duration::minutes(90)).to_rfc3339());
        assert_eq!(entry.local_date, "2026-12-18");
        assert!(db.get_active_session_at(now).unwrap().is_none());
    }

    #[test]
    fn finish_with_end_time_caps_duration_to_wall_span_when_paused() {
        let db = Database::open_in_memory().unwrap();
        let proj = db.create_project("Paused", "#9333ea").unwrap();
        let t0 = local_dt(2026, 12, 18, 9, 0, 0);
        db.start_task_at(proj.id, "Work", t0).unwrap();
        // 60 min tracked, then paused.
        db.toggle_pause_at(t0 + Duration::minutes(60)).unwrap();
        let now = t0 + Duration::hours(3);
        // Ending at 09:30 can log at most 30 min.
        let entry = db
            .finish_task_ending_at(t0 + Duration::minutes(30), now)
            .unwrap()
            .unwrap();
        assert_eq!(entry.duration_secs, 1800);
    }

    #[test]
    fn start_from_earlier_time_counts_time_since_then() {
        let db = Database::open_in_memory().unwrap();
        let proj = db.create_project("Late", "#2563eb").unwrap();
        let now = local_dt(2026, 12, 18, 9, 10, 0);

        assert!(db
            .start_task_from(proj.id, "Work", now + Duration::minutes(1), now)
            .is_err());
        let started = now - Duration::minutes(10);
        let s = db.start_task_from(proj.id, "Work", started, now).unwrap();
        assert_eq!(s.status, TimerStatus::Running);
        assert_eq!(s.elapsed_secs, 600);
        assert_eq!(s.started_at, started.to_rfc3339());

        let entry = db
            .finish_task_at(now + Duration::minutes(5))
            .unwrap()
            .unwrap();
        assert_eq!(entry.duration_secs, 900);
    }

    #[test]
    fn add_entry_logs_past_session_and_validates() {
        let db = Database::open_in_memory().unwrap();
        let proj = db.create_project("Forgotten", "#2563eb").unwrap();
        let now = local_dt(2026, 12, 18, 14, 0, 0);
        let start = local_dt(2026, 12, 18, 8, 0, 0);
        let end = start + Duration::minutes(90);

        // Adding a past session works while a timer runs and leaves it alone.
        db.start_task_at(proj.id, "Current", now).unwrap();
        let entry = db.add_entry(proj.id, "  ", start, end, now).unwrap();
        assert_eq!(entry.task, "General work");
        assert_eq!(entry.duration_secs, 5400);
        assert_eq!(entry.local_date, "2026-12-18");
        assert!(db.get_active_session_at(now).unwrap().is_some());

        assert!(db.add_entry(proj.id, "x", start, start, now).is_err());
        assert!(db.add_entry(proj.id, "x", end, start, now).is_err());
        assert!(db
            .add_entry(proj.id, "x", start, now + Duration::minutes(1), now)
            .is_err());
        assert!(db.add_entry(9999, "x", start, end, now).is_err());
        db.set_project_archived(proj.id, true).unwrap();
        assert!(db.add_entry(proj.id, "x", start, end, now).is_err());
        assert_eq!(db.get_daily_report("2026-12-18").unwrap().entries.len(), 1);
    }

    #[test]
    fn entries_are_listed_by_start_time_not_insertion_order() {
        let db = Database::open_in_memory().unwrap();
        let proj = db.create_project("Order", "#2563eb").unwrap();
        let now = local_dt(2026, 12, 18, 18, 0, 0);
        for (task, hour) in [("noon", 12), ("evening", 16), ("morning", 8)] {
            let start = local_dt(2026, 12, 18, hour, 0, 0);
            db.add_entry(proj.id, task, start, start + Duration::hours(1), now)
                .unwrap();
        }
        let report = db.get_daily_report("2026-12-18").unwrap();
        let tasks: Vec<_> = report.entries.iter().map(|e| e.task.as_str()).collect();
        assert_eq!(tasks, ["evening", "noon", "morning"]);
    }

    #[test]
    fn update_entry_times_keeps_pauses_and_moves_day() {
        let db = Database::open_in_memory().unwrap();
        let proj = db.create_project("Edit", "#2563eb").unwrap();
        let t0 = local_dt(2026, 12, 18, 9, 0, 0);
        let now = t0 + Duration::hours(8);

        // 09:00-11:00 with a 30 min pause -> 90 min tracked.
        db.start_task_at(proj.id, "Work", t0).unwrap();
        db.toggle_pause_at(t0 + Duration::minutes(30)).unwrap();
        db.toggle_pause_at(t0 + Duration::minutes(60)).unwrap();
        let end = t0 + Duration::hours(2);
        let id = db.finish_task_at(end).unwrap().unwrap().id;

        // Editing works for archived projects too.
        db.set_project_archived(proj.id, true).unwrap();

        // 08:45-11:30 -> 45 min longer, pause still excluded.
        let e = db
            .update_entry_times(
                id,
                t0 - Duration::minutes(15),
                end + Duration::minutes(30),
                now,
            )
            .unwrap();
        assert_eq!(e.duration_secs, 135 * 60);
        assert_eq!(e.task, "Work");

        // Shorter than the pause, reversed, future or missing -> rejected.
        assert!(db
            .update_entry_times(id, t0, t0 + Duration::minutes(30), now)
            .is_err());
        assert!(db.update_entry_times(id, end, t0, now).is_err());
        assert!(db
            .update_entry_times(id, t0, now + Duration::minutes(1), now)
            .is_err());
        assert!(db.update_entry_times(9999, t0, end, now).is_err());
        let kept = &db.get_daily_report("2026-12-18").unwrap().entries[0];
        assert_eq!(kept.duration_secs, 135 * 60);

        // Moving to the previous day moves it between reports.
        db.update_entry_times(id, t0 - Duration::days(1), end - Duration::days(1), now)
            .unwrap();
        assert!(db
            .get_daily_report("2026-12-18")
            .unwrap()
            .entries
            .is_empty());
        let moved = db.get_daily_report("2026-12-17").unwrap();
        assert_eq!(moved.total_secs, 90 * 60);
    }
}
