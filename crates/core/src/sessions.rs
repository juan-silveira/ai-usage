//! Live state of coding-agent sessions, fed by Claude Code / Codex hooks.
//!
//! Each hook invocation (`ai-usage hook <provider>`) updates one small JSON
//! file per session in the state directory. The desktop app only reads these
//! files, so hooks keep working (and never block the agent) while it is closed.

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Sessions untouched for longer than this are considered abandoned (the
/// agent crashed or the terminal was closed without a SessionEnd).
const STALE_AFTER_HOURS: i64 = 12;

/// Fixed session messages, translated when shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetailKind {
    /// Asking permission; `detail` holds the tool, if known.
    Permission,
    /// A permission notification already contains the message to display.
    PermissionPrompt,
    Question,
    /// The turn ended with an error.
    Failed,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// Session open, waiting for the first prompt.
    Idle,
    /// The agent is working on a turn.
    Working,
    /// Blocked on the user: permission prompt, question, dialog.
    NeedsInput,
    /// Turn finished; the agent is waiting for the next prompt.
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingQuestion {
    pub request_id: String,
    pub requested_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    pub provider: String,
    pub session_id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_subagent: bool,
    pub cwd: String,
    /// Last path component of `cwd`, for display.
    pub project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub state: SessionState,
    /// Tool being run, permission being asked, or notification text.
    pub detail: Option<String>,
    /// Set when `detail` is a fixed message, to be shown in the reader's
    /// language (see [`crate::i18n::session_detail`]); `detail` then holds
    /// only its argument, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail_kind: Option<DetailKind>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_questions: Vec<PendingQuestion>,
    pub model: Option<String>,
    pub turn_started_at: Option<DateTime<Utc>>,
    /// Length of the last completed turn, in seconds.
    pub last_turn_secs: Option<i64>,
    pub updated_at: DateTime<Utc>,
}

impl Session {
    pub(crate) fn new(provider: &str, session_id: &str, cwd: &str, now: DateTime<Utc>) -> Self {
        Self {
            provider: provider.to_owned(),
            session_id: session_id.to_owned(),
            is_subagent: false,
            project: project_name(cwd),
            title: None,
            cwd: cwd.to_owned(),
            state: SessionState::Idle,
            detail: None,
            detail_kind: None,
            pending_questions: Vec::new(),
            model: None,
            turn_started_at: None,
            last_turn_secs: None,
            updated_at: now,
        }
    }

    pub(crate) fn show_pending_questions(&mut self) {
        if let Some(latest) = self.pending_questions.iter().map(|q| q.requested_at).max() {
            self.state = SessionState::NeedsInput;
            self.detail = None;
            self.detail_kind = Some(DetailKind::Question);
            self.updated_at = latest;
        }
    }
}

pub fn state_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("AI_USAGE_STATE_DIR") {
        return Some(PathBuf::from(dir));
    }
    dirs::state_dir()
        .or_else(dirs::data_local_dir)
        .map(|d| d.join("ai-usage").join("sessions"))
}

fn session_path(dir: &Path, provider: &str, session_id: &str) -> PathBuf {
    let safe: String = session_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let separator = if provider.contains('-') { "." } else { "-" };
    dir.join(format!("{provider}{separator}{safe}.json"))
}

// Hooks can run concurrently in separate processes. Keep the whole read/modify/
// write cycle under one lock so an unrelated hook cannot erase a pending question.
fn lock_sessions(dir: &Path) -> std::io::Result<File> {
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("sessions.lock"))?;
    lock.lock()?;
    Ok(lock)
}

/// Applies one hook payload (the JSON the agent writes to the hook's stdin).
/// Unknown events are ignored.
pub fn apply_hook_event(provider: &str, payload: &Value) -> std::io::Result<()> {
    let dir = state_dir().ok_or_else(|| std::io::Error::other("no state directory"))?;
    apply_hook_event_in(&dir, provider, payload, Utc::now())
}

fn apply_hook_event_in(
    dir: &Path,
    provider: &str,
    payload: &Value,
    now: DateTime<Utc>,
) -> std::io::Result<()> {
    let str_field = |key: &str| payload.get(key).and_then(Value::as_str);
    let (Some(event), Some(session_id)) = (str_field("hook_event_name"), str_field("session_id"))
    else {
        return Ok(());
    };
    std::fs::create_dir_all(dir)?;
    let _lock = lock_sessions(dir)?;
    let path = session_path(dir, provider, session_id);

    if event == "SessionEnd" {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }

    let existing: Option<Session> = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok());
    let cwd = str_field("cwd").unwrap_or_default();
    let mut session = existing.unwrap_or_else(|| Session::new(provider, session_id, cwd, now));
    // SubagentStart is an event on the parent, not a child session.
    if event != "SubagentStart"
        && crate::providers::Profile::parse(provider)
            .is_some_and(|p| p.kind == crate::providers::ProviderKind::Codex)
    {
        session.is_subagent |= crate::codex_questions::is_subagent(payload);
    }
    // The agent's cwd follows `cd` inside the session; the project name stays
    // the directory the session started in so it doesn't flicker.
    if !cwd.is_empty() {
        if session.cwd.is_empty() {
            session.project = project_name(cwd);
        }
        session.cwd = cwd.to_owned();
    }
    if let Some(model) = str_field("model") {
        session.model = Some(model.to_string());
    }

    // Each event sets its own detail; a coded one must not outlive it.
    session.detail_kind = None;
    match event {
        "SessionStart" => {
            session.pending_questions.clear();
            session.state = SessionState::Idle;
            session.detail = None;
        }
        "UserPromptSubmit" => {
            session.state = SessionState::Working;
            session.detail = None;
            session.turn_started_at = Some(now);
        }
        "PreToolUse"
            if (provider == "codex" || provider.starts_with("codex-"))
                && str_field("tool_name") == Some("request_user_input") =>
        {
            let Some(request_id) = str_field("tool_use_id").filter(|id| !id.is_empty()) else {
                return Ok(());
            };
            if !crate::codex_questions::has_options(&payload["tool_input"])
                || session
                    .pending_questions
                    .iter()
                    .any(|q| q.request_id == request_id)
            {
                return Ok(());
            }
            session.pending_questions.push(PendingQuestion {
                request_id: request_id.to_owned(),
                requested_at: now,
            });
            session.state = SessionState::Working;
            session.detail = None;
            session.turn_started_at.get_or_insert(now);
        }
        "PostToolUse" | "PostToolUseFailure"
            if (provider == "codex" || provider.starts_with("codex-"))
                && str_field("tool_name") == Some("request_user_input") =>
        {
            let Some(id) = str_field("tool_use_id") else {
                return Ok(());
            };
            let before = session.pending_questions.len();
            session.pending_questions.retain(|q| q.request_id != id);
            if before == session.pending_questions.len() {
                return Ok(());
            }
        }
        "PreToolUse" | "PostToolUse" | "PostToolUseFailure" | "SubagentStart" | "PreCompact" => {
            session.state = SessionState::Working;
            session.detail = str_field("tool_name").map(str::to_string);
            session.turn_started_at.get_or_insert(now);
        }
        "PermissionRequest" => {
            session.state = SessionState::NeedsInput;
            session.detail = str_field("tool_name").map(str::to_string);
            session.detail_kind = Some(DetailKind::Permission);
        }
        "Notification" => match str_field("notification_type") {
            Some(
                "permission_prompt"
                | "elicitation_dialog"
                | "elicitation_url_dialog"
                | "agent_needs_input",
            ) => {
                session.state = SessionState::NeedsInput;
                session.detail = str_field("message").map(str::to_string);
                if str_field("notification_type") == Some("permission_prompt") {
                    session.detail_kind = Some(DetailKind::PermissionPrompt);
                }
            }
            // idle_prompt and the rest are reminders/info, not state changes.
            _ => return Ok(()),
        },
        "Stop" | "StopFailure" => {
            session.pending_questions.clear();
            session.state = SessionState::Done;
            session.last_turn_secs = session
                .turn_started_at
                .take()
                .map(|start| (now - start).num_seconds());
            session.detail = None;
            session.detail_kind = (event == "StopFailure").then_some(DetailKind::Failed);
        }
        "Interrupt" => {
            session.pending_questions.clear();
            session.state = SessionState::Idle;
            session.turn_started_at = None;
            session.detail = None;
            session.detail_kind = Some(DetailKind::Interrupted);
        }
        _ => return Ok(()),
    }
    session.updated_at = now;

    // Write-then-rename so readers never see a half-written file.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(&session)?)?;
    std::fs::rename(&tmp, &path)
}

fn project_name(cwd: &str) -> String {
    Path::new(cwd)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| cwd.to_string())
}

/// Lists live sessions, most urgent first, deleting abandoned ones.
/// Forgets a session (the user dismissed it, e.g. one stuck as "working"
/// after its agent died). If the agent is still alive, its next hook event
/// brings it back.
pub fn remove_session(provider: &str, session_id: &str) -> std::io::Result<()> {
    let dir = state_dir().ok_or_else(|| std::io::Error::other("no state directory"))?;
    if !dir.is_dir() {
        return Ok(());
    }
    let _lock = lock_sessions(&dir)?;
    match std::fs::remove_file(session_path(&dir, provider, session_id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub fn list_sessions() -> Vec<Session> {
    state_dir()
        .map(|d| list_sessions_in(&d, Utc::now()))
        .unwrap_or_default()
}

fn list_sessions_in(dir: &Path, now: DateTime<Utc>) -> Vec<Session> {
    let Ok(_lock) = lock_sessions(dir) else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut sessions: Vec<Session> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let mut session: Session =
                serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?;
            if now - session.updated_at > Duration::hours(STALE_AFTER_HOURS) {
                let _ = std::fs::remove_file(e.path());
                return None;
            }
            session
                .pending_questions
                .retain(|q| now - q.requested_at <= Duration::hours(STALE_AFTER_HOURS));
            session.show_pending_questions();
            Some(session)
        })
        .collect();
    sort_sessions(&mut sessions);
    sessions
}

pub(crate) fn sort_sessions(sessions: &mut [Session]) {
    sessions.sort_by(|a, b| {
        urgency(a.state)
            .cmp(&urgency(b.state))
            .then(b.updated_at.cmp(&a.updated_at))
            .then(a.session_id.cmp(&b.session_id))
    });
}

fn urgency(state: SessionState) -> u8 {
    match state {
        SessionState::NeedsInput => 0,
        SessionState::Done => 1,
        SessionState::Working => 2,
        SessionState::Idle => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ai-usage-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn event(name: &str, extra: Value) -> Value {
        let mut v = json!({"hook_event_name": name, "session_id": "s1", "cwd": "/home/u/proj"});
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        v
    }

    #[test]
    fn child_identity_survives_stop_and_does_not_leak_to_the_parent() {
        let dir = temp_dir("child-hooks");
        let now = Utc::now();
        let apply =
            |name, extra| apply_hook_event_in(&dir, "codex-3", &event(name, extra), now).unwrap();
        apply("SubagentStart", json!({"parent_thread_id":"s1"}));
        apply("Stop", json!({}));
        assert!(!list_sessions_in(&dir, now)[0].is_subagent);
        apply(
            "SessionStart",
            json!({"session_id":"s2","parent_thread_id":"s1"}),
        );
        apply("Stop", json!({"session_id":"s2"}));
        let sessions = list_sessions_in(&dir, now);
        assert_eq!(sessions.len(), 2);
        for s in sessions {
            assert_eq!(s.is_subagent, s.session_id == "s2");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn full_turn_lifecycle() {
        let dir = temp_dir("lifecycle");
        let t0 = Utc::now();
        let at = |secs| t0 + Duration::seconds(secs);
        let apply =
            |name, extra, t| apply_hook_event_in(&dir, "claude", &event(name, extra), t).unwrap();

        apply("SessionStart", json!({"model": "opus"}), at(0));
        apply("UserPromptSubmit", json!({"prompt": "hi"}), at(10));
        apply("PreToolUse", json!({"tool_name": "Bash"}), at(20));
        let s = &list_sessions_in(&dir, at(20))[0];
        assert_eq!(s.state, SessionState::Working);
        assert_eq!(s.detail.as_deref(), Some("Bash"));
        assert_eq!(s.project, "proj");

        let mut sub = event("PostToolUse", json!({"tool_name": "Bash"}));
        sub["cwd"] = json!("/home/u/proj/src");
        apply_hook_event_in(&dir, "claude", &sub, at(25)).unwrap();
        let s = &list_sessions_in(&dir, at(25))[0];
        assert_eq!(
            (s.project.as_str(), s.cwd.as_str()),
            ("proj", "/home/u/proj/src")
        );

        apply(
            "Notification",
            json!({"notification_type": "permission_prompt", "message": "Allow Bash?"}),
            at(30),
        );
        assert_eq!(
            list_sessions_in(&dir, at(30))[0].state,
            SessionState::NeedsInput
        );

        assert_eq!(
            list_sessions_in(&dir, at(30))[0].detail_kind,
            Some(DetailKind::PermissionPrompt)
        );
        // idle reminders do not change state
        apply(
            "Notification",
            json!({"notification_type": "idle_prompt"}),
            at(40),
        );
        assert_eq!(
            list_sessions_in(&dir, at(40))[0].state,
            SessionState::NeedsInput
        );

        apply("PostToolUse", json!({"tool_name": "Bash"}), at(50));
        apply("Stop", json!({}), at(370));
        let s = &list_sessions_in(&dir, at(370))[0];
        assert_eq!(s.state, SessionState::Done);
        assert_eq!(s.last_turn_secs, Some(360));
        assert_eq!(s.model.as_deref(), Some("opus"));

        apply("SessionEnd", json!({"reason": "other"}), at(400));
        assert!(list_sessions_in(&dir, at(400)).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_question_survives_other_tools_until_its_own_answer_or_interrupt() {
        let dir = temp_dir("codex-question");
        let now = Utc::now();
        let apply = |name, payload, seconds| {
            apply_hook_event_in(
                &dir,
                "codex",
                &event(name, payload),
                now + Duration::seconds(seconds),
            )
            .unwrap()
        };
        let question = json!({"tool_name": "request_user_input", "tool_use_id": "q1",
            "tool_input": {"questions": [{"options": [{"label": "A"}]}]}});
        apply("PreToolUse", question.clone(), 0);
        apply(
            "PostToolUse",
            json!({"tool_name": "Bash", "tool_use_id": "other"}),
            1,
        );
        let at = now + Duration::seconds(2);
        let waiting = list_sessions_in(&dir, at).remove(0);
        assert_eq!(waiting.state, SessionState::NeedsInput);
        assert_eq!(waiting.pending_questions[0].request_id, "q1");
        assert_eq!(waiting.updated_at, now);

        apply("PostToolUse", question.clone(), 2);
        let resumed = list_sessions_in(&dir, at).remove(0);
        assert_eq!(resumed.state, SessionState::Working);
        assert!(resumed.pending_questions.is_empty());

        apply("PreToolUse", question, 3);
        apply("Interrupt", json!({}), 4);
        let interrupted = list_sessions_in(&dir, now + Duration::seconds(4)).remove(0);
        assert_eq!(interrupted.state, SessionState::Idle);
        assert!(interrupted.pending_questions.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn stale_sessions_are_dropped_and_urgent_first() {
        let dir = temp_dir("stale");
        let t0 = Utc::now();
        let mk = |id: &str, name: &str, t| {
            let mut e = event(name, json!({}));
            e["session_id"] = json!(id);
            apply_hook_event_in(&dir, "codex", &e, t).unwrap();
        };
        mk("old", "UserPromptSubmit", t0 - Duration::hours(13));
        mk("busy", "UserPromptSubmit", t0);
        mk("ask", "PermissionRequest", t0);
        let ids: Vec<_> = list_sessions_in(&dir, t0)
            .into_iter()
            .map(|s| s.session_id)
            .collect();
        assert_eq!(ids, ["ask", "busy"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ignores_payload_without_session() {
        let dir = temp_dir("nosession");
        apply_hook_event_in(
            &dir,
            "claude",
            &json!({"hook_event_name": "Stop"}),
            Utc::now(),
        )
        .unwrap();
        assert!(!dir.exists());
    }
}
