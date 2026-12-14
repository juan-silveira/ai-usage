use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProviderKind {
    Claude,
    Codex,
}

impl ProviderKind {
    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    pub fn config_env(self) -> &'static str {
        match self {
            Self::Claude => "CLAUDE_CONFIG_DIR",
            Self::Codex => "CODEX_HOME",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Profile {
    pub kind: ProviderKind,
    pub number: usize,
}

impl Profile {
    pub fn parse(id: &str) -> Option<Self> {
        let (family, number) = match id.split_once('-') {
            Some((family, suffix)) => {
                let number = suffix.parse::<usize>().ok()?;
                if number < 2 || suffix != number.to_string() {
                    return None;
                }
                (family, number)
            }
            None => (id, 1),
        };
        let kind = match family {
            "claude" => ProviderKind::Claude,
            "codex" => ProviderKind::Codex,
            _ => return None,
        };
        Some(Self { kind, number })
    }

    pub fn id(&self) -> String {
        let family = self.kind.id();
        if self.number == 1 {
            family.to_owned()
        } else {
            format!("{family}-{}", self.number)
        }
    }

    pub fn display_name(&self) -> String {
        match self.kind {
            ProviderKind::Claude if self.number == 1 => "Claude".into(),
            ProviderKind::Claude => format!("Claude {}", self.number),
            ProviderKind::Codex => format!("Codex {}", self.number),
        }
    }

    pub fn home(&self) -> Option<PathBuf> {
        let family = self.kind.id();
        if self.number == 1 {
            std::env::var_os(self.kind.config_env())
                .map(PathBuf::from)
                .or_else(|| dirs::home_dir().map(|h| h.join(format!(".{family}"))))
        } else {
            let sessions = crate::sessions::state_dir()?;
            Some(
                sessions
                    .parent()?
                    .join(format!("{family}-accounts"))
                    .join(self.id()),
            )
        }
    }

    /// Usage credentials can be independent of the running CLI's sessions.
    /// Keep `home()` unchanged so hooks and native desktop tracking still
    /// follow the active Codex sessions for the first profile.
    pub fn credential_home(&self) -> Option<PathBuf> {
        if self.kind == ProviderKind::Codex && self.number == 1 {
            Some(
                crate::sessions::state_dir()?
                    .parent()?
                    .join("codex-accounts")
                    .join("codex"),
            )
        } else {
            self.home()
        }
    }
}
