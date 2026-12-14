//! Turns session state changes into desktop notifications.
//!
//! - A session that starts needing the user alerts immediately and then
//!   reminds every [`REMINDER_EVERY`] until answered or acknowledged.
//! - A finished turn alerts once, with a celebration for long turns.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use ai_usage_core::i18n::{session_detail, tf};
use ai_usage_core::providers::Profile;
use ai_usage_core::{DetailKind, Session, SessionState};
use chrono::{DateTime, Utc};

pub const REMINDER_EVERY: Duration = Duration::from_secs(120);
const MAX_REMINDERS: u32 = 5;
/// Turns at least this long get a celebratory "done" message.
const LONG_TURN_SECS: i64 = 5 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertKind {
    NeedsInput,
    Permission,
    Done,
    SubagentDone,
}

fn input_kind(s: &Session) -> AlertKind {
    match s.detail_kind {
        Some(DetailKind::Permission | DetailKind::PermissionPrompt) => AlertKind::Permission,
        _ => AlertKind::NeedsInput,
    }
}

pub struct Alert {
    pub kind: AlertKind,
    pub title: String,
    pub body: String,
}

struct Tracked {
    state: SessionState,
    updated_at: DateTime<Utc>,
    last_alert: Instant,
    reminders: u32,
    acknowledged: bool,
}

#[derive(Default)]
pub struct AlertTracker {
    seeded: bool,
    sessions: HashMap<String, Tracked>,
}

pub fn session_key(s: &Session) -> String {
    format!("{}:{}", s.provider, s.session_id)
}

fn provider_name(provider: &str) -> String {
    match Profile::parse(provider) {
        Some(profile) if profile.number == 1 && provider == "codex" => "Codex".into(),
        Some(profile) => profile.display_name(),
        None => provider.into(),
    }
}

impl AlertTracker {
    /// Compares the latest scan with the previous one and returns the alerts
    /// to show. The first scan only records state, so restarting the app does
    /// not replay old events.
    pub fn update(&mut self, sessions: &[Session], now: Instant) -> Vec<Alert> {
        let mut alerts = Vec::new();
        let mut next = HashMap::with_capacity(sessions.len());

        for s in sessions {
            let key = session_key(s);
            let name = provider_name(&s.provider);
            let tracked = match self.sessions.remove(&key) {
                Some(mut t) if t.state == s.state && t.updated_at == s.updated_at => {
                    if s.state == SessionState::NeedsInput
                        && !t.acknowledged
                        && t.reminders < MAX_REMINDERS
                        && now.duration_since(t.last_alert) >= REMINDER_EVERY
                    {
                        t.reminders += 1;
                        t.last_alert = now;
                        alerts.push(Alert {
                            kind: input_kind(s),
                            title: tf("alert.reminder", &[("name", &name)]),
                            body: describe(s),
                        });
                    }
                    t
                }
                previous => {
                    let entered = previous.as_ref().is_none_or(|p| p.state != s.state);
                    if self.seeded {
                        match s.state {
                            // A new request while already waiting also alerts.
                            SessionState::NeedsInput => alerts.push(Alert {
                                kind: input_kind(s),
                                title: tf("alert.needs_input", &[("name", &name)]),
                                body: describe(s),
                            }),
                            SessionState::Done if entered => alerts.push(done_alert(&name, s)),
                            _ => {}
                        }
                    }
                    Tracked {
                        state: s.state,
                        updated_at: s.updated_at,
                        last_alert: now,
                        reminders: 0,
                        acknowledged: false,
                    }
                }
            };
            next.insert(key, tracked);
        }

        self.sessions = next;
        self.seeded = true;
        alerts
    }

    /// Stops reminders for a session (the user clicked it in the window).
    pub fn acknowledge(&mut self, key: &str) {
        if let Some(t) = self.sessions.get_mut(key) {
            t.acknowledged = true;
        }
    }
}

fn describe(s: &Session) -> String {
    match session_detail(s) {
        Some(detail) => format!("{} — {detail}", s.project),
        None => s.project.clone(),
    }
}

fn done_alert(name: &str, s: &Session) -> Alert {
    let kind = if s.is_subagent {
        AlertKind::SubagentDone
    } else {
        AlertKind::Done
    };
    let secs = s.last_turn_secs.unwrap_or(0);
    let mins = secs / 60;
    if secs >= LONG_TURN_SECS {
        Alert {
            kind,
            title: tf("alert.done_long", &[("name", &name), ("n", &mins)]),
            body: describe(s),
        }
    } else {
        Alert {
            kind,
            title: tf("alert.done", &[("name", &name)]),
            body: describe(s),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(state: SessionState, updated_secs: i64) -> Session {
        Session {
            provider: "claude".into(),
            session_id: "s".into(),
            is_subagent: false,
            cwd: "/p/proj".into(),
            project: "proj".into(),
            title: None,
            state,
            detail: None,
            detail_kind: None,
            pending_questions: Vec::new(),
            model: None,
            turn_started_at: None,
            last_turn_secs: Some(400),
            updated_at: DateTime::from_timestamp(updated_secs, 0).unwrap(),
        }
    }

    #[test]
    fn child_sounds_are_independent_and_never_hide_requests_or_main_completions() {
        use crate::{Settings, Sound};
        let mut settings = Settings::default();
        let mut tracker = AlertTracker::default();
        let now = Instant::now();
        tracker.update(&[], now);
        let mut child = session(SessionState::Done, 1);
        child.provider = "codex-2".into();
        child.is_subagent = true;
        let alerts = tracker.update(&[child.clone()], now);
        assert_eq!(alerts[0].kind, AlertKind::SubagentDone);
        assert_eq!(settings.session_sound(&alerts), None);
        settings.sound_subagent_done = true;
        settings.sound_done = false;
        assert_eq!(settings.session_sound(&alerts), Some(Sound::SubagentDone));
        let mut main = child.clone();
        main.is_subagent = false;
        main.session_id = "main".into();
        child.session_id = "another-child".into();
        child.last_turn_secs = Some(10);
        let both = tracker.update(&[child.clone(), main], now);
        assert_eq!(settings.session_sound(&both), Some(Sound::SubagentDone));
        settings.sound_done = true;
        assert_eq!(settings.session_sound(&both), Some(Sound::Done));
        settings.sound_subagent_done = false;
        assert_eq!(settings.session_sound(&both), Some(Sound::Done));
        let mut question = child.clone();
        question.state = SessionState::NeedsInput;
        question.detail_kind = Some(DetailKind::Question);
        let mut permission = question.clone();
        permission.session_id = "permission".into();
        permission.detail_kind = Some(DetailKind::Permission);
        let mut requests = tracker.update(&[permission, question], now);
        requests.extend(both);
        assert_eq!(settings.session_sound(&requests), Some(Sound::NeedsInput));
        settings.sound_needs_input = false;
        assert_eq!(settings.session_sound(&requests), Some(Sound::Permission));
        settings.sound_permission = Some(false);
        assert_eq!(settings.session_sound(&requests), Some(Sound::Done));
        settings.sound_done = false;
        assert_eq!(settings.session_sound(&requests), None);
    }

    #[test]
    fn legacy_settings_keep_input_preferences_and_new_switches_persist() {
        use crate::{sound::Tone, Settings, Sound};
        let mut settings: Settings = serde_json::from_value(serde_json::json!({
            "sound_needs_input":false, "sound_done":true, "sound_tones":{"needs_input":"pulse"}
        }))
        .unwrap();
        settings.restore_sound_defaults();
        assert!(!settings.sound_subagent_done);
        assert!(settings.sound_done);
        assert_eq!(settings.sound_permission, Some(false));
        assert_eq!(settings.sound_tones.get(Sound::Permission), Tone::Pulse);
        settings.sound_subagent_done = true;
        settings.sound_tones.set(Sound::SubagentDone, Tone::Ping);
        settings.sound_needs_input = true;
        let mut reopened: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        reopened.restore_sound_defaults();
        assert!(reopened.sound_subagent_done);
        assert_eq!(reopened.sound_tones.get(Sound::SubagentDone), Tone::Ping);
        assert_eq!(reopened.sound_permission, Some(false));
    }

    #[test]
    fn first_scan_is_silent_then_alerts_on_changes() {
        let mut t = AlertTracker::default();
        let t0 = Instant::now();
        assert!(t
            .update(&[session(SessionState::NeedsInput, 1)], t0)
            .is_empty());

        let a = t.update(&[session(SessionState::Working, 2)], t0);
        assert!(a.is_empty());
        let a = t.update(&[session(SessionState::NeedsInput, 3)], t0);
        assert_eq!(a[0].title, tf("alert.needs_input", &[("name", &"Claude")]));
        let a = t.update(&[session(SessionState::Done, 4)], t0);
        assert!(a[0].title.starts_with("🎉"));
    }

    #[test]
    fn reminders_repeat_until_acknowledged() {
        let mut t = AlertTracker::default();
        let t0 = Instant::now();
        t.update(&[], t0);
        let waiting = [session(SessionState::NeedsInput, 1)];
        assert_eq!(t.update(&waiting, t0).len(), 1);
        assert!(t.update(&waiting, t0 + Duration::from_secs(60)).is_empty());
        let a = t.update(&waiting, t0 + REMINDER_EVERY);
        assert_eq!(a[0].title, tf("alert.reminder", &[("name", &"Claude")]));

        t.acknowledge(&session_key(&waiting[0]));
        assert!(t.update(&waiting, t0 + REMINDER_EVERY * 3).is_empty());
    }
}
