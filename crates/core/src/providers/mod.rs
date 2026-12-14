mod claude;
mod codex;
mod profile;

use std::time::Duration;

use chrono::Utc;

use crate::model::{ProviderStatus, ProviderUsage};

pub use claude::Claude;
pub use codex::Codex;
pub use profile::{Profile, ProviderKind};

pub trait Provider: Send + Sync {
    fn id(&self) -> &str;
    fn display_name(&self) -> &str;
    /// Changes when previously cached usage belongs to a different login.
    fn cache_revision(&self) -> Option<String> {
        None
    }
    /// Returns the plan name (if known) and the usage status.
    fn poll(&self) -> (Option<String>, ProviderStatus);

    fn fetch(&self) -> ProviderUsage {
        let (plan, status) = self.poll();
        ProviderUsage {
            provider: self.id().to_string(),
            display_name: self.display_name().to_string(),
            plan,
            fetched_at: Utc::now(),
            status,
            stale: None,
        }
    }
}

pub fn all_providers() -> Vec<Box<dyn Provider>> {
    ["claude", "codex"]
        .into_iter()
        .filter_map(Profile::parse)
        .map(Profile::into_provider)
        .collect()
}

impl Profile {
    pub fn into_provider(self) -> Box<dyn Provider> {
        match self.kind {
            ProviderKind::Claude => Box::new(Claude::new(self)),
            ProviderKind::Codex => Box::new(Codex::new(self)),
        }
    }
}

pub(crate) fn http_agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("ai-usage/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// Maps a ureq error to a provider status; 401/403 mean the token is stale.
pub(crate) fn status_from_http_error(err: ureq::Error) -> ProviderStatus {
    match err {
        ureq::Error::Status(401 | 403, _) => ProviderStatus::TokenExpired,
        ureq::Error::Status(429, resp) => ProviderStatus::RateLimited {
            retry_after_secs: resp
                .header("retry-after")
                .and_then(|v| v.trim().parse().ok()),
        },
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            let snippet: String = body.chars().take(200).collect();
            ProviderStatus::Error {
                message: format!("HTTP {code}: {snippet}"),
            }
        }
        ureq::Error::Transport(t) => ProviderStatus::Error {
            message: t.to_string(),
        },
    }
}
