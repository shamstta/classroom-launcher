//! GUI-driven stock Codex sessions with a seat-scoped Classroom gateway.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Ready,
    SignedOut,
    SharedDevice,
    NoGrant,
    NoWindowsProfile,
}

impl Access {
    pub fn message(self) -> &'static str {
        match self {
            Self::Ready => "Open Codex with an approved local project folder.",
            Self::SignedOut => "Sign in to check your coding access.",
            Self::SharedDevice => "This scoped Codex route requires a remembered private-device approval. Use OpenCode in shared-device mode.",
            Self::NoGrant => "No scoped Codex route is available for this Classroom account.",
            Self::NoWindowsProfile => "Install or update Codex from Classroom first.",
        }
    }
}

#[derive(Debug)]
pub enum CodingEvent {
    Message(String),
    CommandStarted,
    CommandFinished(i32),
    FileChanges,
}

fn hash(value: impl AsRef<[u8]>) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(value)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(any(target_os = "macos", windows, test))]
mod anthropic_bridge;
mod workspace;

#[cfg(any(target_os = "macos", windows))]
pub use workspace::{ChatError, chat_history, chat_retry_seconds, account_access, forget_shared_sessions, stop_code, chat_turn, tool_turn, device_access, recent_sessions, report_inbox_live, run_turn, send_report, CodeSession};
