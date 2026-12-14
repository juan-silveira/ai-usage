//! "Connect" buttons: sign in through each agent's own CLI and turn live
//! session hooks on or off.
//!
//! Signing in is delegated to the official CLIs (`claude auth login`,
//! `codex login`): they open the browser, run the OAuth flow and write the
//! credentials the usage providers read. The app streams their output to the
//! window (so a link can be shown if no browser opened) and forwards a pasted
//! code to their stdin when the CLI asks for one.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;

use ai_usage_core::i18n::tf;
use ai_usage_core::providers::{Profile, ProviderKind};
use ai_usage_core::{cli_locate, hook_install};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

struct Agent {
    profile: Profile,
    login_args: &'static [&'static str],
    logout_args: &'static [&'static str],
    /// Command that installs the CLI on this OS.
    install: &'static str,
    /// Whether `install` uses npm (and so needs Node.js).
    needs_node: bool,
}

/// Claude Code's own installer, no Node.js needed.
const CLAUDE_INSTALL: &str = if cfg!(windows) {
    "irm https://claude.ai/install.ps1 | iex"
} else {
    "curl -fsSL https://claude.ai/install.sh | bash"
};

/// How to get Node.js (for npm-installed CLIs), where there's a standard way.
const NODE_INSTALL: Option<&str> = if cfg!(windows) {
    Some("winget install OpenJS.NodeJS.LTS")
} else if cfg!(target_os = "macos") {
    Some("brew install node")
} else {
    None
};

const CODEX_FILE_AUTH: &str = r#"cli_auth_credentials_store="file""#;
const CLAUDE_STORAGE_ENV: &str = "CLAUDE_SECURESTORAGE_CONFIG_DIR";

pub(crate) fn registered_profile(app: &AppHandle, id: &str) -> Result<Profile, String> {
    let settings = app.state::<crate::Snapshot>();
    let settings = settings.settings.lock().unwrap();
    Profile::parse(id)
        .filter(|_| settings.profile_ids().any(|registered| registered == id))
        .ok_or_else(|| tf("err.unknown_provider", &[("id", &id)]))
}

impl Agent {
    fn new(profile: Profile) -> Self {
        let (login_args, logout_args, install, needs_node): (&[_], &[_], _, _) = match profile.kind
        {
            ProviderKind::Claude => (
                &["auth", "login", "--claudeai"],
                &["auth", "logout"],
                CLAUDE_INSTALL,
                false,
            ),
            ProviderKind::Codex => (
                &["login"],
                &["logout"],
                "npm install -g @openai/codex",
                true,
            ),
        };
        Self {
            profile,
            login_args,
            logout_args,
            install,
            needs_node,
        }
    }

    fn cli(&self) -> &'static str {
        self.profile.kind.id()
    }

    fn command(&self, cli: &Path, args: &[&str]) -> Result<Command, String> {
        let mut command = Command::new(cli);
        command.env("PATH", cli_locate::child_path(cli));
        if self.profile.number > 1 || self.profile.kind == ProviderKind::Codex {
            let home = prepare_home(self.profile.credential_home())?;
            command.env(self.profile.kind.config_env(), &home);
            match self.profile.kind {
                ProviderKind::Claude => {
                    command.env(CLAUDE_STORAGE_ENV, home);
                }
                ProviderKind::Codex => {
                    command.args(["-c", CODEX_FILE_AUTH]);
                }
            }
        }
        command.args(args);
        Ok(command)
    }

    fn launch_command(&self) -> Option<String> {
        if self.profile.number == 1 {
            return None;
        }
        let home = self.profile.home()?;
        let home = shell_quote(&home.to_string_lossy());
        let mut environment = vec![self.profile.kind.config_env()];
        if self.profile.kind == ProviderKind::Claude {
            environment.push(CLAUDE_STORAGE_ENV);
        }
        let mut command = String::new();
        for variable in environment {
            if cfg!(windows) {
                command.push_str(&format!("$env:{variable} = {home}; "));
            } else {
                command.push_str(&format!("{variable}={home} "));
            }
        }
        command.push_str(self.cli());
        if self.profile.kind == ProviderKind::Codex {
            command.push_str(&format!(" -c {}", shell_quote(CODEX_FILE_AUTH)));
        }
        Some(command)
    }
}

fn shell_quote(value: &str) -> String {
    let quote = if cfg!(windows) { "''" } else { r"'\''" };
    format!("'{}'", value.replace('\'', quote))
}

fn prepare_home(home: Option<PathBuf>) -> Result<PathBuf, String> {
    let home = home.ok_or("Profile directory unavailable")?;
    let mut dir = std::fs::DirBuilder::new();
    dir.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
    }
    dir.create(&home).map_err(|e| e.to_string())?;
    Ok(home)
}

#[derive(Serialize)]
pub struct Connection {
    provider: String,
    family: &'static str,
    name: String,
    cli_path: Option<PathBuf>,
    install_command: &'static str,
    launch_command: Option<String>,
    /// How to get Node.js before installing an npm-based CLI.
    node_install: Option<&'static str>,
    hooks_installed: bool,
    login_running: bool,
    login_blocked: bool,
}

#[derive(Default)]
pub struct Logins(Mutex<HashMap<String, (Child, ChildStdin)>>);

fn login_in_family(running: &HashMap<String, (Child, ChildStdin)>, kind: ProviderKind) -> bool {
    running
        .keys()
        .any(|id| Profile::parse(id).is_some_and(|profile| profile.kind == kind))
}

#[tauri::command]
pub fn get_connections(app: AppHandle) -> Vec<Connection> {
    let profiles: Vec<_> = app
        .state::<crate::Snapshot>()
        .settings
        .lock()
        .unwrap()
        .profiles()
        .collect();
    let logins = app.state::<Logins>();
    let running = logins.0.lock().unwrap();
    let claude_cli = cli_locate::find("claude");
    let codex_cli = cli_locate::find("codex");
    let codex_node_install = cli_locate::find("npm").is_none();
    profiles
        .into_iter()
        .map(Agent::new)
        .map(|agent| {
            let id = agent.profile.id();
            let kind = agent.profile.kind;
            Connection {
                family: kind.id(),
                name: agent.profile.display_name(),
                cli_path: match kind {
                    ProviderKind::Claude => claude_cli.clone(),
                    ProviderKind::Codex => codex_cli.clone(),
                },
                install_command: agent.install,
                launch_command: agent.launch_command(),
                node_install: (agent.needs_node && codex_node_install)
                    .then_some(NODE_INSTALL.unwrap_or("")),
                hooks_installed: hook_install::target(&id)
                    .is_some_and(|target| hook_install::is_installed(&target)),
                login_running: running.contains_key(&id),
                login_blocked: login_in_family(&running, kind),
                provider: id,
            }
        })
        .collect()
}

#[derive(Clone, Serialize)]
struct LoginEvent {
    provider: String,
    /// Output line from the CLI, if any.
    line: Option<String>,
    /// A sign-in URL found in the output.
    url: Option<String>,
    /// Set when the CLI exited.
    finished: Option<bool>,
}

#[tauri::command]
pub fn start_login(app: AppHandle, provider: String) -> Result<(), String> {
    let logins = app.state::<Logins>();
    let mut running = logins.0.lock().unwrap();
    let agent = Agent::new(registered_profile(&app, &provider)?);
    let cli = cli_locate::find(agent.cli()).ok_or_else(|| {
        tf(
            "err.cli_not_found_install",
            &[("cli", &agent.cli()), ("install", &agent.install)],
        )
    })?;

    if running.contains_key(&provider) {
        return Ok(());
    }
    if login_in_family(&running, agent.profile.kind) {
        return Err(ai_usage_core::i18n::t("conn.finish_in_browser"));
    }
    let mut child = agent
        .command(&cli, agent.login_args)?
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| tf("err.cli_start", &[("cli", &agent.cli()), ("error", &e)]))?;
    let stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let stderr = child.stderr.take().ok_or("no stderr")?;
    let pid = child.id();
    running.insert(provider.clone(), (child, stdin));
    drop(running);

    for stream in [Box::new(stdout) as Box<dyn Read + Send>, Box::new(stderr)] {
        let app = app.clone();
        let provider = provider.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let line = strip_ansi(&line);
                if line.trim().is_empty() {
                    continue;
                }
                let _ = app.emit(
                    "login-event",
                    LoginEvent {
                        provider: provider.clone(),
                        url: find_url(&line),
                        line: Some(line),
                        finished: None,
                    },
                );
            }
        });
    }

    // Wait for the CLI to exit, then refresh usage with the new credentials.
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let logins = app.state::<Logins>();
        let mut running = logins.0.lock().unwrap();
        let Some((child, _)) = running.get_mut(&provider) else {
            return; // cancelled
        };
        if child.id() != pid {
            return;
        }
        if let Ok(Some(status)) = child.try_wait() {
            running.remove(&provider);
            drop(running);
            let _ = app.emit(
                "login-event",
                LoginEvent {
                    provider: provider.clone(),
                    line: None,
                    url: None,
                    finished: Some(status.success()),
                },
            );
            app.state::<crate::Snapshot>()
                .poller
                .lock()
                .unwrap()
                .forget(&provider);
            crate::refresh_now(app.clone());
            return;
        }
    });
    Ok(())
}

/// Sends a code pasted by the user to a CLI waiting for one.
#[tauri::command]
pub fn send_login_code(app: AppHandle, provider: String, code: String) -> Result<(), String> {
    let logins = app.state::<Logins>();
    let mut running = logins.0.lock().unwrap();
    let (_, stdin) = running.get_mut(&provider).ok_or("no sign-in in progress")?;
    writeln!(stdin, "{}", code.trim()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn cancel_login(app: AppHandle, provider: String) {
    let logins = app.state::<Logins>();
    let removed = logins.0.lock().unwrap().remove(&provider);
    if let Some((mut child, _)) = removed {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Signs out only the chosen credential profile. The first Claude profile
/// still shares its regular CLI login; all Codex usage profiles are isolated.
#[tauri::command]
pub async fn logout(app: AppHandle, provider: String) -> Result<(), String> {
    let agent = Agent::new(registered_profile(&app, &provider)?);
    let cli = cli_locate::find(agent.cli())
        .ok_or_else(|| tf("err.cli_not_found", &[("cli", &agent.cli())]))?;
    let out = agent
        .command(&cli, agent.logout_args)?
        .stdin(Stdio::null())
        .output()
        .map_err(|e| tf("err.cli_start", &[("cli", &agent.cli()), ("error", &e)]))?;
    app.state::<crate::Snapshot>()
        .poller
        .lock()
        .unwrap()
        .forget(&provider);
    crate::refresh_now(app);
    if out.status.success() {
        Ok(())
    } else {
        let err = strip_ansi(String::from_utf8_lossy(&out.stderr).trim());
        Err(if err.is_empty() {
            tf(
                "err.cli_exit",
                &[("cli", &agent.cli()), ("status", &out.status)],
            )
        } else {
            err
        })
    }
}

// Only remove the selected login and our own hooks. These directories can
// also hold transcripts, project settings and other tools' hooks.
fn clean_profile(profile: &Profile) -> std::io::Result<()> {
    let home = profile
        .credential_home()
        .ok_or_else(|| std::io::Error::other("Missing profile directory"))?;
    let active = Profile {
        kind: profile.kind,
        number: 1,
    }
    .home();
    validate_home(&home, active.as_deref())?;
    let target = hook_install::target(&profile.id())
        .ok_or_else(|| std::io::Error::other("Missing hook directory"))?;
    if target.config_path.is_symlink() {
        return Err(std::io::Error::other("Unexpected hook configuration link"));
    }
    hook_install::uninstall(&target)?;
    #[cfg(target_os = "macos")]
    if profile.kind == ProviderKind::Claude {
        ai_usage_core::providers::Claude::remove_profile_login(profile)?;
    }
    remove_login_file(&home, profile.kind)
}

fn validate_home(home: &Path, active: Option<&Path>) -> std::io::Result<()> {
    if home.is_symlink() || home.parent().is_some_and(Path::is_symlink) {
        return Err(std::io::Error::other("Unexpected profile directory link"));
    }
    if home.try_exists()? {
        if let Some(active) = active {
            if active.try_exists()? && home.canonicalize()? == active.canonicalize()? {
                return Err(std::io::Error::other("Profile directory is in active use"));
            }
        }
    }
    Ok(())
}

fn remove_login_file(home: &Path, kind: ProviderKind) -> std::io::Result<()> {
    let file = match kind {
        ProviderKind::Codex => "auth.json",
        ProviderKind::Claude => ".credentials.json",
    };
    match std::fs::remove_file(home.join(file)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[tauri::command]
pub async fn remove_profile(app: AppHandle, provider: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let snapshot = app.state::<crate::Snapshot>();
        // Match poll_usage's lock order so an in-flight request cannot put
        // the removed account back into the widget or usage cache.
        let mut poller = snapshot.poller.lock().unwrap();
        let settings = {
            let logins = app.state::<Logins>();
            let running = logins.0.lock().unwrap();
            if running.contains_key(&provider) {
                return Err(ai_usage_core::i18n::t("conn.finish_in_browser"));
            }
            let mut current = snapshot.settings.lock().unwrap();
            let mut updated = current.clone();
            let profile = updated.remove_profile(&provider)?;
            updated
                .save_after(&app, || clean_profile(&profile))
                .map_err(|e| e.to_string())?;
            *current = updated.clone();
            updated
        };
        poller.forget(&provider);
        let usage = {
            let mut usage = snapshot.usage.lock().unwrap();
            usage.retain(|u| u.provider != provider);
            usage.clone()
        };
        let _ = app.emit("settings-updated", &settings);
        let _ = app.emit("usage-updated", &usage);
        crate::api::broadcast(&app, "usage", &usage);
        drop(poller);
        crate::poll_sessions(&app);
        crate::update_tray(&app);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Turns live session hooks on or off. The hooks run this app's own
/// executable (`<app> hook <provider>`), so no separate CLI is needed.
#[tauri::command]
pub fn set_hooks(app: AppHandle, provider: String, enabled: bool) -> Result<(), String> {
    let profile = registered_profile(&app, &provider)?;
    let target = hook_install::target(&provider)
        .ok_or_else(|| tf("err.unknown_provider", &[("id", &provider)]))?;
    if enabled {
        if profile.number > 1 {
            prepare_home(profile.home())?;
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let exe = exe.canonicalize().unwrap_or(exe);
        hook_install::install(&target, &exe).map_err(|e| e.to_string())
    } else {
        hook_install::uninstall(&target)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

fn find_url(line: &str) -> Option<String> {
    let start = line.find("https://")?;
    let url: String = line[start..]
        .chars()
        .take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '<' | '>' | ')'))
        .collect();
    Some(url)
}

fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // CSI: ESC [ ... final byte in @..~
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_only_the_selected_login_and_allow_already_disconnected_profiles() {
        use std::fs;
        let home = std::env::temp_dir().join(format!(
            "ai-usage-removal-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap()
        ));
        fs::create_dir(&home).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(home.clone());
        for file in [
            "auth.json",
            ".credentials.json",
            "history.jsonl",
            "config.toml",
        ] {
            fs::write(home.join(file), "test").unwrap();
        }
        assert!(validate_home(&home, Some(&home)).is_err());
        #[cfg(unix)]
        {
            let link = home.join("link");
            std::os::unix::fs::symlink(&home, &link).unwrap();
            assert!(validate_home(&link, None).is_err());
        }
        remove_login_file(&home, ProviderKind::Codex).unwrap();
        assert!(!home.join("auth.json").exists());
        remove_login_file(&home, ProviderKind::Codex).unwrap();
        assert!(home.join(".credentials.json").exists());
        remove_login_file(&home, ProviderKind::Claude).unwrap();
        assert!(!home.join(".credentials.json").exists());
        assert!(home.join("history.jsonl").exists());
        assert!(home.join("config.toml").exists());
    }

    #[test]
    fn extracts_url_and_strips_colors() {
        let line =
            "\u{1b}[1mOpen\u{1b}[0m https://claude.ai/oauth/authorize?code=true&x=1 to sign in";
        let clean = strip_ansi(line);
        assert!(clean.starts_with("Open https://"));
        assert_eq!(
            find_url(&clean).as_deref(),
            Some("https://claude.ai/oauth/authorize?code=true&x=1")
        );
    }
}
