use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub color: String,
    pub archived: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TimerStatus {
    Idle,
    Running,
    Paused,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveSession {
    pub project_id: i64,
    pub project_name: String,
    pub project_color: String,
    pub task: String,
    pub started_at: String,
    pub status: TimerStatus,
    pub elapsed_secs: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecentTask {
    pub project_id: i64,
    pub project_name: String,
    pub project_color: String,
    pub task: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppStateSnapshot {
    pub projects: Vec<Project>,
    pub active_session: Option<ActiveSession>,
    pub recent_tasks: Vec<RecentTask>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TimeEntry {
    pub id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub project_color: String,
    pub project_archived: bool,
    pub task: String,
    pub started_at: String,
    pub ended_at: String,
    pub duration_secs: i64,
    pub local_date: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTotal {
    pub project_id: i64,
    pub project_name: String,
    pub project_color: String,
    pub project_archived: bool,
    pub total_secs: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DailyBucket {
    pub date: String,
    pub weekday: String,
    pub total_secs: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub mode: String,
    pub start_date: String,
    pub end_date: String,
    pub total_secs: i64,
    pub by_project: Vec<ProjectTotal>,
    pub by_day: Vec<DailyBucket>,
    pub entries: Vec<TimeEntry>,
}

/// Format elapsed seconds for menu bar / timer display (`MM:SS` or `HH:MM:SS`).
pub fn format_timer_hms(total_secs: i64) -> String {
    let s = total_secs.max(0);
    let hours = s / 3600;
    let minutes = (s % 3600) / 60;
    let seconds = s % 60;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}
