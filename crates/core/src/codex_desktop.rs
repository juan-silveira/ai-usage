//! Discover the rollouts held open by the native ChatGPT app server.

use std::collections::HashSet;
use std::path::PathBuf;

#[cfg(any(target_os = "linux", target_os = "macos"))]
use std::path::Path;

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn is_rollout(path: &Path) -> bool {
    path.is_absolute()
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("rollout-") && name.ends_with(".jsonl"))
}

#[cfg(target_os = "linux")]
pub(crate) fn open_rollouts() -> HashSet<PathBuf> {
    use std::fs;

    let Ok(processes) = fs::read_dir("/proc") else {
        return HashSet::new();
    };
    processes
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .as_encoded_bytes()
                .iter()
                .all(u8::is_ascii_digit)
        })
        .map(|entry| entry.path())
        .filter(|process| {
            let Ok(exe) = fs::read_link(process.join("exe")) else {
                return false;
            };
            if exe.file_name().is_none_or(|name| name != "codex") {
                return false;
            }
            let Ok(status) = fs::read_to_string(process.join("status")) else {
                return false;
            };
            let Some(parent) = status
                .lines()
                .find_map(|line| line.strip_prefix("PPid:")?.trim().parse::<u32>().ok())
            else {
                return false;
            };
            let parent_exe = Path::new("/proc").join(parent.to_string()).join("exe");
            fs::read_link(parent_exe).is_ok_and(|path| {
                path.file_name()
                    .is_some_and(|name| name == "ChatGPT" || name == "Codex")
            })
        })
        .filter_map(|process| fs::read_dir(process.join("fd")).ok())
        .flat_map(|entries| entries.flatten())
        .filter_map(|entry| fs::read_link(entry.path()).ok())
        .filter(|path| is_rollout(path))
        .collect()
}

#[cfg(target_os = "macos")]
pub(crate) fn open_rollouts() -> HashSet<PathBuf> {
    use std::process::Command;

    let Ok(processes) = Command::new("/bin/ps")
        .args(["-axww", "-o", "pid=,ppid=,comm="])
        .output()
    else {
        return HashSet::new();
    };
    let process_list = String::from_utf8_lossy(&processes.stdout);
    let pids = desktop_pids(&process_list);
    if pids.is_empty() {
        return HashSet::new();
    }
    let Ok(files) = Command::new("/usr/sbin/lsof")
        .args(["-nP", "-w", "-Fn0", "-p", &pids.join(",")])
        .output()
    else {
        return HashSet::new();
    };
    rollout_fields(&String::from_utf8_lossy(&files.stdout))
}

#[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
fn desktop_pids(processes: &str) -> Vec<&str> {
    use std::collections::HashMap;

    let processes: HashMap<_, _> = processes
        .lines()
        .filter_map(|line| {
            let (pid, rest) = line.trim_start().split_once(char::is_whitespace)?;
            let (parent, command) = rest.trim_start().split_once(char::is_whitespace)?;
            pid.parse::<u32>().ok()?;
            Some((pid, (parent, command.trim_start())))
        })
        .collect();
    processes
        .iter()
        .filter_map(|(&pid, &(parent, command))| {
            if Path::new(command)
                .file_name()
                .is_none_or(|name| name != "codex")
            {
                return None;
            }
            let packaged = ["ChatGPT.app", "Codex.app"]
                .iter()
                .any(|app| command.contains(&format!("/{app}/Contents/")));
            let desktop_parent = processes.get(parent).is_some_and(|(_, command)| {
                Path::new(command)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        ["ChatGPT", "Codex"].iter().any(|app| {
                            name == *app
                                || name
                                    .strip_prefix(app)
                                    .is_some_and(|suffix| suffix.starts_with(" Helper"))
                        })
                    })
            });
            (packaged || desktop_parent).then_some(pid)
        })
        .collect()
}

#[cfg(any(target_os = "macos", all(test, target_os = "linux")))]
fn rollout_fields(fields: &str) -> HashSet<PathBuf> {
    fields
        .split('\0')
        .filter_map(|field| field.trim_start_matches('\n').strip_prefix('n'))
        .map(PathBuf::from)
        .filter(|path| is_rollout(path))
        .collect()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn open_rollouts() -> HashSet<PathBuf> {
    HashSet::new()
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn mac_discovery_matches_packaged_servers_and_helpers() {
        let processes = "\
            10 1 /Applications/Codex.app/Contents/MacOS/Codex\n\
            11 10 /Applications/Codex.app/Contents/Frameworks/Codex Helper.app/Contents/MacOS/Codex Helper\n\
            12 11 /opt/bin/codex\n\
            13 1 /Applications/ChatGPT.app/Contents/Resources/codex\n\
            14 1 /bin/zsh\n\
            15 14 /opt/bin/codex";
        assert_eq!(
            desktop_pids(processes).into_iter().collect::<HashSet<_>>(),
            HashSet::from(["12", "13"])
        );
        let fields = "p12\0\nn/Users/Example User/.codex/sessions/rollout-1.jsonl\0\nn/Users/Example User/.codex/state.sqlite\0\n";
        assert_eq!(
            rollout_fields(fields),
            HashSet::from([PathBuf::from(
                "/Users/Example User/.codex/sessions/rollout-1.jsonl"
            )])
        );
    }
}
