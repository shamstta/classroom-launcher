use crate::{components::Progress, stock_codex::CodingEvent};

pub(crate) const MAX_PROMPT_BYTES: usize = 8000;

pub(crate) fn component_progress(step: Progress) -> String {
    match step {
        Progress::Checking => "Checking the official Codex CLI release…".into(),
        Progress::Downloading { received, total } if total > 0 => format!(
            "Downloading Codex CLI… {}%", u128::from(received) * 100 / u128::from(total)
        ),
        Progress::Downloading { .. } => "Downloading Codex CLI…".into(),
        Progress::Verifying => "Verifying the download…".into(),
        Progress::Installing => "Installing Codex CLI for this user…".into(),
        Progress::Ready => "Codex CLI is ready.".into(),
    }
}

pub(crate) fn append_coding_event(log: &mut String, event: CodingEvent) {
    match event {
        CodingEvent::Message(message) => append(log, &message),
        CodingEvent::CommandStarted => append(log, "Running a local command…"),
        CodingEvent::CommandFinished(code) => append(log, &format!("Command finished with exit code {code}.")),
        CodingEvent::FileChanges => append(log, "Local project files changed."),
    }
}

pub(crate) fn append(log: &mut String, line: &str) {
    const LIMIT: usize = 32_000;
    if !log.is_empty() { log.push_str("\n\n"); }
    log.push_str(line);
    if log.len() > LIMIT {
        let mut start = log.len() - LIMIT;
        while !log.is_char_boundary(start) { start += 1; }
        log.drain(..start);
    }
}

pub(crate) const SETUP_LABELS: [&str; 5] = [
    "Google sign-in", "Codex CLI", "Approved workspace", "Local folder", "Coding session",
];
const NEXT_ACTIONS: [&str; 5] = [
    "Continue with Google",
    "Install / update Codex CLI",
    "Choose an approved workspace",
    "Choose your local project folder",
    "Open Codex with TTA AI",
];

pub(crate) fn setup_next(steps: [bool; 5]) -> &'static str {
    steps.iter().position(|step| !step)
        .map_or("Send a coding task", |index| NEXT_ACTIONS[index])
}

/// Shown before a managed coding session starts. Provider eligibility and
/// project consent are enforced by TTA independently of this notice.
pub const AUTO_CODE_NOTICE: &str = "TTA Auto uses the school’s private model or an approved provider such as Claude or DeepSeek. Hosted providers may receive your prompt, relevant project excerpts and tool output only under the account’s and workspace’s existing approvals. Publishing to the preview server is separate.";
pub const AUTO_CHAT_NOTICE: &str = "Your question and conversation go through TTA Auto. The school’s private model or an approved provider such as Claude or DeepSeek may answer when allowed for this account and workspace. Chat has no access to your project files.";
