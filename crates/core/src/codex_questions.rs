//! Read turn state and match asynchronous questions with replies in Codex rollouts.

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::providers::{Profile, ProviderKind};
use crate::sessions::{sort_sessions, DetailKind, PendingQuestion, Session, SessionState};

const ASYNC_TOOL: &str = "request_user_input_async";
const REPLY_TAG: &str = "<send_user_message_question_reply>";
const REPLY_END: &str = "</send_user_message_question_reply>";
const MAX_AGE: Duration = Duration::from_secs(12 * 60 * 60);

/// Codex emits both thread_spawn and other subagent sources. A fork alone
/// may be a separate user conversation, so it isn't evidence of a child.
pub(crate) fn is_subagent(meta: &Value) -> bool {
    meta["parent_thread_id"]
        .as_str()
        .is_some_and(|id| !id.trim().is_empty())
        || !meta["source"]["subagent"].is_null()
        || meta["source"] == "subagent"
        || meta["thread_source"] == "subagent"
}

pub(crate) fn has_options(input: &Value) -> bool {
    input["questions"].as_array().is_some_and(|items| {
        !items.is_empty()
            && items.iter().all(|q| {
                q["options"]
                    .as_array()
                    .is_some_and(|options| !options.is_empty())
            })
    })
}

#[derive(Default)]
pub struct CodexQuestions {
    logs: HashMap<(String, PathBuf), Log>,
    titles: HashMap<PathBuf, ThreadTitles>,
    dismissed: HashSet<(String, String)>,
    desktop_turns: HashMap<(String, String), OpenThread>,
    dismissed_desktop: HashMap<(String, String), (DateTime<Utc>, DateTime<Utc>)>,
}

struct OpenThread {
    turn_at: DateTime<Utc>,
    requests: Vec<String>,
}

impl CodexQuestions {
    pub fn update(&mut self, sessions: &mut Vec<Session>, profiles: impl Iterator<Item = Profile>) {
        let opened = crate::codex_desktop::open_rollouts();
        let homes = profiles.filter_map(|profile| {
            if profile.kind != ProviderKind::Codex {
                return None;
            }
            let id = profile.id();
            let enabled = crate::hook_install::target(&id)
                .is_some_and(|target| crate::hook_install::is_installed(&target));
            Some((id, profile.home()?, enabled))
        });
        self.update_from(sessions, homes, &opened, Utc::now());
    }

    fn update_from(
        &mut self,
        sessions: &mut Vec<Session>,
        homes: impl Iterator<Item = (String, PathBuf, bool)>,
        opened: &HashSet<PathBuf>,
        now: DateTime<Utc>,
    ) {
        let cutoff = SystemTime::now() - MAX_AGE;
        let mut found = HashSet::new();
        let mut desktop = HashMap::new();
        for (provider, home, hooks) in homes {
            let sessions_dir = home.join("sessions");
            let mut read = |path: &Path, len, modified| {
                let key = (provider.clone(), path.to_owned());
                if found.insert(key.clone()) {
                    self.logs.entry(key).or_default().read(path, len, modified);
                }
            };
            if hooks {
                scan_logs(&sessions_dir, 3, cutoff, &mut read);
            }
            if let Ok(dir) = sessions_dir.canonicalize() {
                for path in opened.iter().filter(|path| path.starts_with(&dir)) {
                    let Ok(meta) = fs::metadata(path) else {
                        continue;
                    };
                    if let Ok(modified) = meta.modified() {
                        read(path, meta.len(), modified);
                        desktop.insert((provider.clone(), path.clone()), home.clone());
                    }
                }
            }
        }
        for home in desktop.values() {
            self.titles.entry(home.clone()).or_default().read(home);
        }
        self.logs.retain(|path, _| found.contains(path));
        self.titles
            .retain(|home, _| desktop.values().any(|h| h == home));
        self.desktop_turns.clear();
        let mut active = HashSet::new();
        for ((provider, path), log) in &self.logs {
            let Some(id) = log.session_id.as_deref() else {
                continue;
            };
            let home = desktop.get(&(provider.clone(), path.clone()));
            let mut questions = Vec::new();
            let mut requests = Vec::new();
            let mut latest_question = None;
            for (request_id, call) in &log.calls {
                if !call.accepted
                    || call.at < now - MAX_AGE
                    || (home.is_none() && !call.has_options)
                {
                    continue;
                }
                let key = (provider.clone(), request_id.clone());
                active.insert(key.clone());
                if self.dismissed.contains(&key) {
                    continue;
                }
                requests.push(request_id.clone());
                latest_question = latest_question.max(Some(call.at));
                if call.has_options {
                    questions.push(PendingQuestion {
                        request_id: request_id.clone(),
                        requested_at: call.at,
                    });
                }
            }
            let Some(index) = sessions
                .iter()
                .position(|s| &s.provider == provider && s.session_id == id)
                .or_else(|| {
                    if home.is_none() && latest_question.is_none() {
                        return None;
                    }
                    sessions.push(Session::new(
                        provider,
                        id,
                        &log.cwd,
                        log.started_at.unwrap_or(now),
                    ));
                    Some(sessions.len() - 1)
                })
            else {
                continue;
            };
            let session = &mut sessions[index];
            // Merge provenance even when a hook provides the latest turn state.
            session.is_subagent |= log.is_subagent;
            if let Some(home) = home {
                session.title = self.titles[home].names.get(id).cloned();
                log.apply_turn(session);
            }
            session.pending_questions.extend(questions);
            session
                .pending_questions
                .sort_by(|a, b| a.request_id.cmp(&b.request_id));
            session
                .pending_questions
                .dedup_by(|a, b| a.request_id == b.request_id);
            session.show_pending_questions();
            if let Some(at) = latest_question {
                session.state = SessionState::NeedsInput;
                session.detail = None;
                session.detail_kind = Some(DetailKind::Question);
                session.updated_at = if session.pending_questions.is_empty() {
                    at
                } else {
                    session.updated_at.max(at)
                };
            }
            if home.is_some() {
                let key = (provider.clone(), id.to_owned());
                let turn_at = log
                    .turn
                    .as_ref()
                    .map(|t| t.at)
                    .or(log.started_at)
                    .unwrap_or(now);
                self.desktop_turns
                    .insert(key.clone(), OpenThread { turn_at, requests });
                if self
                    .dismissed_desktop
                    .get(&key)
                    .is_some_and(|(dismissed_turn, dismissed_at)| {
                        *dismissed_turn == turn_at && session.updated_at <= *dismissed_at
                    })
                {
                    sessions.remove(index);
                }
            }
        }
        self.dismissed.retain(|id| active.contains(id));
        self.dismissed_desktop.retain(|key, (turn_at, _)| {
            self.desktop_turns
                .get(key)
                .is_some_and(|t| t.turn_at == *turn_at)
        });
        sort_sessions(sessions);
    }

    pub fn dismiss(&mut self, session: &Session) {
        let key = (session.provider.clone(), session.session_id.clone());
        if let Some(thread) = self.desktop_turns.get(&key) {
            self.dismissed_desktop
                .insert(key, (thread.turn_at, session.updated_at));
            self.dismissed.extend(
                thread
                    .requests
                    .iter()
                    .map(|id| (session.provider.clone(), id.clone())),
            );
        }
        self.dismissed.extend(
            session
                .pending_questions
                .iter()
                .map(|q| (session.provider.clone(), q.request_id.clone())),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn child_metadata_is_independent_of_forks_and_project_paths() {
        for meta in [
            json!({"parent_thread_id":"root"}),
            json!({"source":{"subagent":{"thread_spawn":{"parent_thread_id":"root","depth":2}}}}),
            json!({"source":{"subagent":{"other":"worker"}}}),
            json!({"thread_source":"subagent"}),
        ] {
            let mut log = Log::default();
            log.record(&json!({"type":"session_meta","payload":meta}));
            assert!(log.is_subagent);
        }
        for meta in [
            json!({"source":"vscode","thread_source":"user","forked_from_id":"original"}),
            json!({"source":"cli","parent_thread_id":null}),
            json!({"cwd":"/same/project","parent_thread_id":""}),
        ] {
            assert!(!is_subagent(&meta));
        }
    }

    #[test]
    fn child_marker_reaches_open_desktop_and_hook_only_completions() {
        let home = std::env::temp_dir().join(format!("ai-usage-child-{}", std::process::id()));
        fs::create_dir_all(home.join("sessions")).unwrap();
        let home = home.canonicalize().unwrap();
        let path = home.join("sessions/rollout-child.jsonl");
        let now = Utc::now();
        let meta = json!({"type":"session_meta","timestamp":now,
            "payload":{"id":"worker","parent_thread_id":"main","cwd":"/same/project"}});
        let done = json!({"type":"event_msg","timestamp":now,"payload":{"type":"task_complete"}});
        fs::write(&path, format!("{meta}\n{done}\n")).unwrap();
        let mut tracker = CodexQuestions::default();
        let mut desktop = Vec::new();
        tracker.update_from(
            &mut desktop,
            std::iter::once(("codex-2".into(), home.clone(), false)),
            &HashSet::from([path]),
            now,
        );
        assert_eq!(desktop[0].state, SessionState::Done);
        assert!(desktop[0].is_subagent);
        let mut hook = Session::new("codex-2", "worker", "/same/project", now);
        hook.state = SessionState::Done;
        let mut sessions = vec![hook, Session::new("codex", "worker", "/same/project", now)];
        tracker.update_from(
            &mut sessions,
            std::iter::once(("codex-2".into(), home.clone(), true)),
            &HashSet::new(),
            now,
        );
        assert_eq!(sessions.len(), 2);
        for s in sessions {
            assert_eq!(s.is_subagent, s.provider == "codex-2");
        }
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn open_desktop_chat_tracks_turns_without_hooks_and_merges_permissions() {
        let home = std::env::temp_dir().join(format!("ai-usage-desktop-{}", std::process::id()));
        fs::create_dir_all(home.join("sessions")).unwrap();
        let path = home.join("sessions/rollout.jsonl");
        let mut file = File::create(&path).unwrap();
        fs::write(
            home.join("session_index.jsonl"),
            "{\"id\":\"desktop-chat\",\"thread_name\":\"Widget integration\"}\n",
        )
        .unwrap();
        let opened = HashSet::from([path.canonicalize().unwrap()]);
        let start = Utc::now();
        let at = |seconds| start + chrono::Duration::seconds(seconds);
        let event = |kind, id, timestamp| {
            json!({"type": "event_msg", "timestamp": timestamp,
                "payload": {"type": kind, "turn_id": id}})
        };
        let mut tracker = CodexQuestions::default();
        let scan = |tracker: &mut CodexQuestions, opened: &HashSet<PathBuf>, mut sessions| {
            tracker.update_from(
                &mut sessions,
                std::iter::once(("codex".into(), home.clone(), false)),
                opened,
                at(30),
            );
            sessions
        };

        writeln!(file, "{}", json!({"type": "session_meta", "timestamp": start,
            "payload": {"id": "desktop-chat", "cwd": "/test/project", "originator": "codex_vscode"}})).unwrap();
        assert!(scan(&mut tracker, &HashSet::new(), vec![]).is_empty());
        assert_eq!(
            scan(&mut tracker, &opened, vec![])[0].state,
            SessionState::Idle
        );

        writeln!(file, "{}", event("task_started", "first", at(1))).unwrap();
        let working = scan(&mut tracker, &opened, vec![]);
        assert_eq!(working[0].state, SessionState::Working);
        assert_eq!(working[0].turn_started_at, Some(at(1)));
        assert_eq!(working[0].title.as_deref(), Some("Widget integration"));

        let mut permission = working[0].clone();
        permission.updated_at = at(2);
        permission.state = SessionState::NeedsInput;
        permission.detail_kind = Some(DetailKind::Permission);
        assert_eq!(
            scan(&mut tracker, &opened, vec![permission.clone()]),
            vec![permission.clone()]
        );

        writeln!(file, "{}", event("task_complete", "first", at(10))).unwrap();
        let done = scan(&mut tracker, &opened, vec![permission]);
        assert_eq!(done.len(), 1);
        assert_eq!(done[0].state, SessionState::Done);
        assert_eq!(done[0].last_turn_secs, Some(9));
        tracker.dismiss(&done[0]);
        assert!(scan(&mut tracker, &opened, vec![]).is_empty());

        writeln!(file, "{}", event("task_started", "second", at(11))).unwrap();
        writeln!(file, "{}", event("task_complete", "first", at(12))).unwrap();
        assert_eq!(
            scan(&mut tracker, &opened, vec![])[0].state,
            SessionState::Working
        );
        writeln!(file, "{}", event("turn_aborted", "second", at(13))).unwrap();
        assert_eq!(
            scan(&mut tracker, &opened, vec![])[0].state,
            SessionState::Idle
        );
        assert!(scan(&mut tracker, &HashSet::new(), vec![]).is_empty());

        drop(file);
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn async_question_waits_for_replies_not_for_the_tool_acknowledgment() {
        let home =
            std::env::temp_dir().join(format!("ai-usage-async-questions-{}", std::process::id()));
        let logs = home.join("sessions/2026/11/05");
        fs::create_dir_all(&logs).unwrap();
        let mut file = File::create(logs.join("rollout.jsonl")).unwrap();
        let now = Utc::now();
        let meta =
            json!({"type": "session_meta", "payload": {"id": "thread-1", "cwd": "/test/project"}});
        let record =
            |payload: Value| json!({"timestamp": now, "type": "response_item", "payload": payload});
        let question = json!({"options": [{"label": "A"}, {"label": "B"}]});
        let call = record(
            json!({"type": "function_call", "name": ASYNC_TOOL, "call_id": "call-1",
            "arguments": json!({"questions": [question, question]}).to_string()}),
        );
        let accepted = record(json!({"type": "function_call_output", "call_id": "call-1",
            "output": "{\"accepted\":true}"}));
        let reply = |index| {
            let items =
                json!([{"questionItemId": json!([ASYNC_TOOL, "call-1", index]).to_string()}]);
            let text = format!("{REPLY_TAG}\n{items}\n{REPLY_END}");
            record(
                json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]}),
            )
        };
        let mut tracker = CodexQuestions::default();
        let mut scan = || {
            let mut sessions = Vec::new();
            tracker.update_from(
                &mut sessions,
                std::iter::once(("codex-4".into(), home.clone(), true)),
                &HashSet::new(),
                now,
            );
            sessions
        };

        writeln!(file, "{meta}\n{call}").unwrap();
        assert!(scan().is_empty());
        writeln!(file, "{accepted}").unwrap();
        let pending = scan();
        assert_eq!(pending[0].provider, "codex-4");
        assert_eq!(pending[0].session_id, "thread-1");
        assert_eq!(pending[0].pending_questions[0].request_id, "call-1");
        writeln!(file, "{}", reply(0)).unwrap();
        assert_eq!(scan(), pending);
        write!(file, "{}", reply(1)).unwrap();
        assert_eq!(
            scan(),
            pending,
            "a partially written record must wait for its newline"
        );
        writeln!(file).unwrap();
        assert!(scan().is_empty());
        fs::remove_dir_all(home).unwrap();
    }
}

fn scan_logs(
    dir: &Path,
    depth: usize,
    cutoff: SystemTime,
    visit: &mut impl FnMut(&Path, u64, SystemTime),
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if depth > 0 && kind.is_dir() {
            scan_logs(&path, depth - 1, cutoff, visit);
        } else if kind.is_file() && path.extension().is_some_and(|x| x == "jsonl") {
            let Ok(meta) = entry.metadata() else { continue };
            if let Ok(modified) = meta.modified() {
                if modified >= cutoff {
                    visit(&path, meta.len(), modified);
                }
            }
        }
    }
}

struct Call {
    at: DateTime<Utc>,
    unanswered: HashSet<usize>,
    accepted: bool,
    has_options: bool,
}

#[derive(Default)]
struct ThreadTitles {
    modified: Option<SystemTime>,
    names: HashMap<String, String>,
}

impl ThreadTitles {
    fn read(&mut self, home: &Path) {
        let path = home.join("session_index.jsonl");
        let modified = fs::metadata(&path).and_then(|meta| meta.modified()).ok();
        if modified == self.modified {
            return;
        }
        let Ok(file) = File::open(path) else {
            self.names.clear();
            self.modified = None;
            return;
        };
        self.names = BufReader::new(file)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| {
                let row: Value = serde_json::from_str(&line).ok()?;
                let title = row["thread_name"].as_str()?.trim();
                Some((row["id"].as_str()?.to_owned(), title.to_owned()))
            })
            .collect();
        self.names.retain(|_, title| !title.is_empty());
        self.modified = modified;
    }
}

struct Turn {
    id: Option<String>,
    state: SessionState,
    at: DateTime<Utc>,
    started_at: Option<DateTime<Utc>>,
    duration: Option<i64>,
    detail: Option<DetailKind>,
}

#[derive(Default)]
struct Log {
    offset: u64,
    file_len: u64,
    modified: Option<SystemTime>,
    session_id: Option<String>,
    is_subagent: bool,
    cwd: String,
    started_at: Option<DateTime<Utc>>,
    turn: Option<Turn>,
    calls: HashMap<String, Call>,
}

impl Log {
    fn apply_turn(&self, session: &mut Session) {
        let Some(turn) = &self.turn else { return };
        // Hooks carry permissions and blocking questions, which don't appear
        // in the rollout while the app server is still waiting for a response.
        if session.updated_at > turn.at
            && (session.state != SessionState::Idle || session.detail_kind.is_some())
        {
            return;
        }
        session.updated_at = turn.at;
        session.state = turn.state;
        session.turn_started_at = turn.started_at;
        session.last_turn_secs = turn.duration;
        session.detail = None;
        session.detail_kind = turn.detail;
        session
            .pending_questions
            .retain(|q| q.requested_at > turn.at);
    }

    fn read(&mut self, path: &Path, len: u64, modified: SystemTime) {
        if len == self.file_len && self.modified == Some(modified) {
            return;
        }
        if len <= self.file_len {
            *self = Self::default();
        }
        let Ok(file) = File::open(path) else { return };
        let mut reader = BufReader::new(file);
        if reader.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let mut line = Vec::new();
        while let Ok(size) = reader.read_until(b'\n', &mut line) {
            if size == 0 || !line.ends_with(b"\n") {
                break;
            }
            self.offset += size as u64;
            // Skip other transcript contents without parsing their JSON.
            if let Ok(text) = std::str::from_utf8(&line) {
                let candidate = text.contains("session_meta")
                    || (text.contains("event_msg")
                        && [
                            "task_started",
                            "task_complete",
                            "turn_started",
                            "turn_complete",
                            "turn_aborted",
                        ]
                        .iter()
                        .any(|kind| text.contains(kind)))
                    || text.contains(ASYNC_TOOL)
                    || (!self.calls.is_empty() && text.contains("function_call_output"));
                if candidate {
                    if let Ok(record) = serde_json::from_str(text) {
                        self.record(&record);
                    }
                }
            }
            line.clear();
        }
        self.file_len = len;
        self.modified = Some(modified);
    }

    fn record(&mut self, record: &Value) {
        let p = &record["payload"];
        match record["type"].as_str() {
            Some("session_meta") => {
                self.session_id = p["id"].as_str().map(str::to_owned);
                self.is_subagent |= is_subagent(p);
                self.cwd = p["cwd"].as_str().unwrap_or_default().to_owned();
                if self.started_at.is_none() {
                    self.started_at = record["timestamp"].as_str().and_then(|s| s.parse().ok());
                }
            }
            Some("event_msg") => self.record_turn(record),
            Some("response_item") => match p["type"].as_str() {
                Some("function_call") if p["name"] == ASYNC_TOOL => {
                    let Some(id) = p["call_id"].as_str() else {
                        return;
                    };
                    let at = record["timestamp"].as_str().and_then(|s| s.parse().ok());
                    let input = p["arguments"]
                        .as_str()
                        .and_then(|s| serde_json::from_str::<Value>(s).ok());
                    let items = input
                        .as_ref()
                        .and_then(|input| input["questions"].as_array());
                    if let (Some(at), Some(items)) = (at, items.filter(|items| !items.is_empty())) {
                        self.calls.entry(id.to_owned()).or_insert_with(|| Call {
                            at,
                            unanswered: (0..items.len()).collect(),
                            accepted: false,
                            has_options: input.as_ref().is_some_and(has_options),
                        });
                    }
                }
                Some("function_call_output") => {
                    let Some(id) = p["call_id"].as_str() else {
                        return;
                    };
                    let Some(call) = self.calls.get_mut(id) else {
                        return;
                    };
                    call.accepted = p["output"]
                        .as_str()
                        .and_then(|s| serde_json::from_str::<Value>(s).ok())
                        .is_some_and(|result| result["accepted"] == true);
                    if !call.accepted {
                        self.calls.remove(id);
                    }
                }
                Some("message") if p["role"] == "user" => {
                    if let Some(content) = p["content"].as_array() {
                        for text in content.iter().filter_map(|c| c["text"].as_str()) {
                            self.reply(text);
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn record_turn(&mut self, record: &Value) {
        let p = &record["payload"];
        let Some(at) = record["timestamp"]
            .as_str()
            .and_then(|s| s.parse::<DateTime<Utc>>().ok())
        else {
            return;
        };
        let id = p["turn_id"].as_str().map(str::to_owned);
        let previous = self.turn.as_ref();
        self.turn = match p["type"].as_str() {
            Some("task_started" | "turn_started") => Some(Turn {
                id,
                at,
                state: SessionState::Working,
                started_at: Some(at),
                duration: None,
                detail: None,
            }),
            Some("task_complete" | "turn_complete" | "turn_aborted") => {
                if id.is_some() && previous.is_some_and(|turn| turn.id.is_some() && turn.id != id) {
                    return;
                }
                let interrupted = p["type"] == "turn_aborted";
                let duration = p["duration_ms"].as_i64().map(|ms| ms / 1000).or_else(|| {
                    previous
                        .and_then(|turn| turn.started_at)
                        .map(|start| (at - start).num_seconds().max(0))
                });
                Some(Turn {
                    id,
                    at,
                    state: if interrupted {
                        SessionState::Idle
                    } else {
                        SessionState::Done
                    },
                    started_at: None,
                    duration,
                    detail: interrupted.then_some(DetailKind::Interrupted),
                })
            }
            _ => return,
        };
    }

    fn reply(&mut self, text: &str) {
        let Some(body) = text
            .trim()
            .strip_prefix(REPLY_TAG)
            .and_then(|s| s.strip_suffix(REPLY_END))
        else {
            return;
        };
        let Ok(replies) = serde_json::from_str::<Vec<Value>>(body) else {
            return;
        };
        for reply in replies {
            let Some(item) = reply["questionItemId"].as_str() else {
                continue;
            };
            let Ok((tool, id, index)) = serde_json::from_str::<(String, String, usize)>(item)
            else {
                continue;
            };
            if tool != ASYNC_TOOL {
                continue;
            }
            if let Some(call) = self.calls.get_mut(&id) {
                call.unanswered.remove(&index);
                if call.unanswered.is_empty() {
                    self.calls.remove(&id);
                }
            }
        }
    }
}
