//! Isolated stock Codex CLI sessions for both Classroom roles.
use super::{hash, Access};
use crate::identity::{NativeDevice, Role};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    StaffClaude,
    StudentAuto,
}

impl Route {
    fn account(device: &NativeDevice) -> Option<Self> {
        match device.role() {
            Role::Staff if google_staff_seat(device.seat()) => Some(Self::StaffClaude),
            Role::Student => Some(Self::StudentAuto),
            Role::Staff => None,
        }
    }

    /// Conversation size Codex plans for. The gateway accepts at least this much input;
    /// what it limits is the length of each reply (see `base_instructions`).
    fn context_window(self) -> u64 {
        12288
    }

    fn compact_limit(self) -> u64 {
        10000
    }

    fn model(self) -> &'static str {
        "tta-auto"
    }

    fn provider(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::StaffClaude => ("tta_classroom_claude", "TTA Auto", "tta"),
            Self::StudentAuto => ("tta_classroom_student", "TTA Auto", "tta"),
        }
    }

    fn endpoint(self, project: &str) -> Result<String, String> {
        match self {
            Self::StaffClaude => Ok("/ct183/claude-codex/v1".into()),
            Self::StudentAuto if crate::coding::valid_project(project) => {
                Ok(format!("/ct183/student/codex/{project}/v1"))
            }
            Self::StudentAuto => Err("The student project ID is invalid.".into()),
        }
    }

    fn available(self, catalog: &serde_json::Value) -> bool {
        catalog["data"].as_array().is_some_and(|rows| {
            rows.len() == 1
                && rows
                    .iter()
                    .any(|row| row["id"] == self.model() && row["owned_by"] == self.provider().2)
        })
    }

    fn unavailable(self) -> &'static str {
        "TTA Auto is unavailable for this signed-in project. Private local OpenCode may still be available."
    }
}

pub fn account_access(device: Option<&NativeDevice>) -> Access {
    let Some(device) = device.filter(|device| device.active()) else {
        return Access::SignedOut;
    };
    if Route::account(device).is_none() {
        return Access::NoGrant;
    }
    // Shared-PC sessions work too: their Code history is kept apart and deleted at sign-out.
    Access::Ready
}

fn google_staff_seat(seat: &str) -> bool {
    seat.strip_prefix("ct183-google-staff-")
        .is_some_and(|suffix| suffix.len() == 2 && suffix.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Set by the Stop button; the running Code request ends at its next check.
static STOP_CODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Asks the running Code request to stop. Edits already made stay in the folder.
pub fn stop_code() {
    STOP_CODE.store(true, std::sync::atomic::Ordering::Release);
}

/// Where Code keeps its conversations: one folder for remembered (private PC) accounts,
/// another for shared-PC sessions, which is deleted when that session signs out.
fn profiles_root(root: &Path, remembered: bool) -> PathBuf {
    let base = if cfg!(windows) { "stock-codex-windows" } else { "stock-codex-mac" };
    root.join(if remembered { base.to_owned() } else { format!("{base}-shared") })
}

/// Deletes the Code history of shared-PC sessions (at sign-out, and at start-up after a crash).
pub fn forget_shared_sessions() {
    if let Ok(root) = crate::identity::storage_root() {
        let folder = profiles_root(&root, false);
        if folder.exists() {
            let removed = std::fs::remove_dir_all(&folder).is_ok();
            crate::diagnostics::log(&format!("Shared-PC Code history {}", if removed { "deleted" } else { "could not be deleted" }));
        }
    }
}

fn private_profile_id(route: Route, seat: &str, project: &str, folder: &Path) -> String {
    // Preserve the released staff home so existing staff chats remain available.
    let namespace = match route {
        Route::StaffClaude => "tta-stock-codex-win-v1",
        Route::StudentAuto => "tta-stock-codex-win-student-v1",
    };
    hash(format!(
        "{namespace}\0{seat}\0{project}\0{}",
        folder.display()
    ))
}

#[cfg(test)]
fn config_args(local: &str, route: Route) -> Vec<String> {
    config_args_for(local, route, None)
}

/// Codex settings; `own` is set when staff use their own API key.
fn config_args_for(local: &str, route: Route, own: Option<&crate::own_keys::OwnKey>) -> Vec<String> {
    use serde_json::json;
    let (id, name, _) = route.provider();
    let name = own.map_or(name, |own| own.provider.label());
    let model = own.map_or(route.model(), |own| own.model.as_str());
    let compact = if own.is_some() { OWN_COMPACT_LIMIT } else { route.compact_limit() };
    let mut entries = vec![
        ("model".into(), json!(model)),
        ("model_provider".into(), json!(id)),
        ("default_permissions".into(), json!("classroom")),
        ("permissions.classroom.extends".into(), json!(":workspace")),
        ("permissions.classroom.network.enabled".into(), json!(false)),
        ("approval_policy".into(), json!("never")),
        ("web_search".into(), json!("disabled")),
        // Summarise the conversation before a request outgrows what the gateway will settle.
        ("model_auto_compact_token_limit".into(), json!(compact)),
    ];
    // Every request resends Codex's tool list. Tools a classroom project never uses
    // (sub-agents, goals, apps, plugins, images, skill listings) more than doubled each
    // request, which left little room under the gateway's per-request limit.
    for (feature, on) in [
        ("multi_agent", false), ("goals", false), ("apps", false), ("plugins", false),
        ("view_image", false), ("image_generation", false),
        ("skip_host_skill_discovery", true), ("omit_skill_descriptions", true),
    ] {
        entries.push((format!("features.{feature}"), json!(on)));
    }
    entries.extend(
        [
            ("name", json!(name)),
            ("base_url", json!(local)),
            ("wire_api", json!("responses")),
            ("supports_websockets", json!(false)),
            ("request_max_retries", json!(0)),
            ("stream_max_retries", json!(0)),
        ]
        .map(|(key, value)| (format!("model_providers.{id}.{key}"), value)),
    );
    entries
        .into_iter()
        .flat_map(|(key, value)| ["-c".into(), format!("{key}={value}")])
        .chain(sandbox_args(cfg!(windows)))
        .collect()
}

/// Filesystem isolation for the stock CLI.
///
/// On macOS and Linux the sandbox can deny reads from the filesystem root and
/// grant only the minimal platform paths. Neither Windows sandbox can: the
/// unelevated restricted token refuses split read restrictions, and the
/// elevated sandbox requires `:root` read access (Codex 0.175). The elevated
/// sandbox does enforce explicit deny-read paths through ACLs, so on Windows
/// the user profile and temporary folders stay unreadable, writes stay inside
/// the project, and network stays disabled.
fn sandbox_args(windows: bool) -> Vec<String> {
    if windows {
        vec![
            "-c".into(),
            r#"windows.sandbox="elevated""#.into(),
            "-c".into(),
            r#"permissions.classroom.filesystem={":root"="read",":home"="deny",":tmpdir"="deny",":slash_tmp"="deny"}"#.into(),
        ]
    } else {
        vec![
            "-c".into(),
            r#"permissions.classroom.filesystem={":root"="deny",":minimal"="read",":tmpdir"="deny",":slash_tmp"="deny"}"#.into(),
        ]
    }
}

fn windows_profile_folder_message() -> &'static str {
    "On Windows, Codex keeps your user folder private, so it cannot work in Documents, Desktop or OneDrive. Create a project folder outside your user folder, such as C:\\TTA Projects\\my-project, and choose it here."
}

/// Turns the stock CLI's own failure report into a short Classroom message.
/// Codex writes start-up failures such as sandbox errors only to stderr, and
/// turn failures as `error` or `turn.failed` JSON events.
fn codex_failure(event: Option<&str>, stderr: &str) -> Option<String> {
    let detail = event
        .map(str::to_owned)
        .or_else(|| {
            stderr
                .lines()
                .rev()
                .map(str::trim)
                .find(|line| line.starts_with("Error:") || line.contains(" ERROR "))
                .map(|line| {
                    let line = line.strip_prefix("Error:").unwrap_or(line);
                    line.rsplit_once(" ERROR ").map_or(line, |(_, rest)| rest).trim().to_owned()
                })
        })?
        .chars()
        .filter(|character| !character.is_control())
        .take(400)
        .collect::<String>();
    if detail.is_empty() {
        return None;
    }
    let lower = detail.to_ascii_lowercase();
    let detail = detail.split(", url: http://127.0.0.1").next().unwrap_or(&detail).trim().to_owned();
    Some(if lower.contains("already admitted") || lower.contains("409 conflict") {
        "The TTA gateway thought this was a repeat of an earlier request and refused it. \
Nothing was changed. Send your message again.".to_owned()
    } else if lower.contains("max_output_tokens") {
        "The assistant\u{2019}s reply was too long for the TTA gateway, so it was cut off. \
Anything it already saved is still in your project folder. Type \u{201c}continue\u{201d}, \
or ask for a smaller piece, such as \u{201c}add only the page header\u{201d}.".to_owned()
    } else if lower.contains("windows sandbox") {
        format!("Codex could not start its Windows sandbox, so no request was sent. An administrator may need to complete the one-time Codex sandbox setup on this PC. Codex reported: {detail}")
    } else {
        format!("Codex did not complete this turn. Codex reported: {detail}")
    })
}

/// Longest reply asked of Claude with the user's own key.
const OWN_MAX_OUTPUT: u64 = 16_000;

/// What to tell staff when their own provider refuses a request.
fn own_failure(provider: crate::own_keys::Provider, status: u16, reason: &str) -> String {
    let name = provider.label();
    let detail = if reason.is_empty() { String::new() } else { format!(" ({name} said: {reason})") };
    match status {
        401 | 403 => format!("{name} refused your API key. Check it in More options → Use my own API key{detail}."),
        429 => format!("{name} reports a rate limit or no remaining credit on your account. Check your billing on the provider's website, or wait a minute{detail}."),
        400 | 404 | 413 => format!("{name} rejected this request{detail}. Try a new conversation."),
        500..=599 => format!("{name} is having problems right now. No automatic retry was sent{detail}."),
        _ => format!("Codex did not complete this turn with your {name} key{detail}."),
    }
}

/// The message for a request the gateway refused because the TTA AI allowance is used up.
pub(super) fn allowance_failure(status: u16, reason: &str) -> Option<String> {
    (status == 429 && reason.to_ascii_lowercase().contains("allowance")).then(|| {
        "Your TTA AI allowance is used up for now, so the TTA gateway refused this request. \
Everything the assistant already saved is still in your project folder. When the allowance resets, \
continue this same conversation instead of starting again: it costs much less. \
To raise the allowance, ask the TTA AI administrator.".to_owned()
    })
}

const UNCONFIRMED_GATEWAY: &str =
    "TTA AI could not confirm this request. The outcome and any charge are unknown. Check Usage and any local project changes before deciding whether to send a new request. If the outcome is still unclear, report the problem.";
const GATEWAY_TIMEOUT: &str =
    "TTA AI could not confirm this request because the gateway timed out. The outcome and any charge are unknown. Check Usage and any local project changes before deciding whether to send a new request. If the outcome is still unclear, report the problem.";
const HELD_USAGE: &str =
    "TTA AI could not confirm this request. The provider usage is unverified and the reservation remains held. Check Usage for any update and report the problem if it remains unresolved. Avoid sending the same request again while it is unresolved.";
const HELD_TIMEOUT: &str =
    "TTA AI could not confirm this request because the provider took too long. The reservation remains held pending verification. Check Usage for any update and report the problem if it remains unresolved. Avoid sending the same request again while it is unresolved.";

/// Match bounded, published gateway messages rather than echoing backend failures.
fn known_gateway_failure(status: u16, reason: &str) -> Option<&'static str> {
    match (status, reason) {
        (502 | 503 | 504, "Claude took too long to reply. No retry was sent. The reservation remains held pending verification.") =>
            Some(HELD_TIMEOUT),
        (502 | 503 | 504, "Claude did not return a verifiable result. The reservation remains held." |
              "Hosted generation was interrupted. The reservation remains held." |
              "Provider usage is unverified. The reservation remains held." |
              "Hosted usage could not be verified. The reservation remains held and nothing was retried." |
              "Usage is unverified. The reservation remains held. Nothing was retried.") =>
            Some(HELD_USAGE),
        (503, "Private Qwen is unavailable for this project." | "The private model is unavailable." |
              "Private Qwen is unavailable. No hosted request was sent.") =>
            Some("The private model is unavailable. No hosted request was sent."),
        (429 | 503, "Private Qwen is busy. No hosted request was sent.") =>
            Some("Private Qwen is busy. No hosted request was sent."),
        (502 | 503, "Private Qwen did not return a result. No retry or hosted request was sent.") =>
            Some("Private Qwen did not return a result. No retry or hosted request was sent."),
        _ => None,
    }
}

fn actual_auto_route(value: Option<&str>) -> Option<&str> {
    value.filter(|route| matches!(*route, "qwen" | "claude-haiku" | "deepseek-flash" |
        "deepseek-v4-flash" | "deepseek-v4-pro" | "local-title"))
}

/// Adds the gateway's own reason (and what to try) to a failed Codex turn.
/// Codex reports it as "unexpected status 502 Bad Gateway: <reason>, url: ...".
pub(super) fn gateway_failure(message: &str, reported: Option<&str>) -> Option<String> {
    let reported = reported?;
    let reason = reported.split_once("Bad Gateway: ")
        .or_else(|| reported.split_once("Service Unavailable: "))?.1;
    let reason = reason.split(", url:").next().unwrap_or(reason).trim();
    let reason: String = reason.chars().filter(|ch| !ch.is_control()).take(300).collect();
    if reason.is_empty() { return None; }
    Some(format!("{message} (The gateway said: “{reason}”)"))
}

/// Conversation size planned for when staff use their own key (no TTA reply cap).
const OWN_CONTEXT_WINDOW: u64 = 128_000;
const OWN_COMPACT_LIMIT: u64 = 100_000;

#[cfg(test)]
fn model_catalog(route: Route) -> serde_json::Value {
    model_catalog_for(route, None)
}

fn model_catalog_for(route: Route, own: Option<&crate::own_keys::OwnKey>) -> serde_json::Value {
    // The stock CLI may skip its models GET for custom providers. Pin the same
    // single model after checking server entitlement; this also enables apply_patch.
    let general = "Work within the selected local project. The classroom gateway stops any single \
reply longer than about 8,000 tokens, including the text inside a tool call, so write a file of up \
to about 250 lines in one tool call and split longer files into parts. \
Keep explanations to one or two sentences.";
    let windows = "The shell is Windows PowerShell, not bash: never use cat, heredocs (<<), touch or mkdir -p. \
Create a file with: @'\n<lines>\n'@ | Set-Content -Encoding utf8 <file> and add more lines with \
@'\n<lines>\n'@ | Add-Content -Encoding utf8 <file>. Create folders with New-Item -ItemType Directory -Force <folder>.";
    let general = if own.is_some() {
        "Work within the selected local project. Keep explanations short."
    } else {
        general
    };
    let instructions = if cfg!(windows) { format!("{general} {windows}") } else { general.to_owned() };
    let window = if own.is_some() { OWN_CONTEXT_WINDOW } else { route.context_window() };
    serde_json::json!({"models": [{
        "slug": own.map_or(route.model(), |own| own.model.as_str()),
        "display_name": own.map_or(route.provider().1, |own| own.provider.label()),
        "description": "Scoped inference through Classroom for the selected project.",
        "default_reasoning_level": "none",
        "supported_reasoning_levels": [{"effort": "none", "description": "Standard"}],
        "shell_type": "unified_exec",
        "apply_patch_tool_type": "freeform",
        "visibility": "list",
        "supported_in_api": true,
        "priority": 1,
        "base_instructions": instructions,
        "supports_reasoning_summary_parameter": false,
        "support_verbosity": false,
        "truncation_policy": {"mode": "tokens", "limit": 500},
        "context_window": window,
        "max_context_window": window,
        "effective_context_window_percent": 95,
        "experimental_supported_tools": [],
        "input_modalities": ["text"],
        "supports_search_tool": false,
        "supports_experimental_context": false,
        "use_responses_lite": false,
        "supports_reasoning_effort_updates": false
    }]})
}

fn gateway_path(method: &str, url: &str, private: &str) -> Option<String> {
    let url = url.strip_prefix(private)?.strip_prefix('/')?;
    if method == "POST" && url == "responses" {
        return Some(url.to_owned());
    }
    if method != "GET" {
        return None;
    }
    if url == "models" {
        return Some(url.to_owned());
    }
    let version = url.strip_prefix("models?client_version=")?;
    ((1..=64).contains(&version.len())
        && version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-')))
    .then(|| url.to_owned())
}

#[cfg(any(windows, target_os = "macos"))]
pub use platform::{chat_turn, tool_turn, device_access, recent_sessions, report_inbox_live, run_turn, send_report};

/// A Chat failure and the server's explicit waiting period, if any.
#[derive(Debug)]
pub struct ChatError {
    pub message: String,
    pub retry_after: Option<std::time::Duration>,
}

impl From<String> for ChatError {
    fn from(message: String) -> Self {
        Self { message, retry_after: None }
    }
}

impl From<&str> for ChatError {
    fn from(message: &str) -> Self {
        message.to_owned().into()
    }
}

fn student_chat_limit(packet: &serde_json::Value, reason_header: Option<&str>, retry_after: Option<&str>) -> ChatError {
    let error = &packet["error"];
    let code = error["code"].as_str().or(reason_header)
        .or_else(|| error["type"].as_str());
    let reason = error["message"].as_str();
    let message = match (code, reason) {
        (Some("busy" | "local_busy" | "qwen_busy"), _) |
        (_, Some("The local model is busy." | "Private Qwen is busy. No hosted request was sent.")) =>
            "The private model is busy. Your question is still here.",
        (Some("cooldown" | "local_cooldown" | "local_rate_limit"), _) |
        (_, Some("The local model is at its usage limit.")) =>
            "You reached the private model’s short request limit. Your question is still here.",
        (Some("allowance" | "individual_allowance" | "insufficient_allowance"), _) |
        (_, Some("Your allowance cannot cover this request. Use a local option." | "The current allowance cannot reserve this request.")) =>
            "Your TTA AI allowance could not cover this request. Your question is still here.",
        _ => "TTA AI declined this request because of a limit. The service did not give a specific reason. Your question is still here.",
    };
    let retry_after = retry_after.and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|seconds| (1..=86_400).contains(seconds)).map(std::time::Duration::from_secs);
    ChatError { message: message.into(), retry_after }
}

pub fn chat_retry_seconds(until: Option<std::time::Instant>) -> u64 {
    until.map_or(0, |deadline| deadline.saturating_duration_since(std::time::Instant::now())
        .as_millis().div_ceil(1000) as u64)
}

/// Keep the visible transcript, but do not put refused turns back into later requests.
pub fn chat_history(messages: &[(bool, String)]) -> Vec<(bool, String)> {
    let mut history = Vec::new();
    let mut start = 0;
    for (index, (user, text)) in messages.iter().enumerate() {
        if *user {
            start = history.len();
        } else if text.starts_with('\u{26a0}') {
            history.truncate(start);
            continue;
        }
        history.push(messages[index].clone());
    }
    history
}

fn student_chat_greeting(route: Route, prompt: &str) -> Option<&'static str> {
    if route != Route::StudentAuto {
        return None;
    }
    match prompt.trim().trim_end_matches(['!', '.', '?', '।']).trim_end().to_ascii_lowercase().as_str() {
        "hello" | "hi" | "hey" | "hello there" | "hi there" | "hey there" | "হাই" | "হ্যালো" =>
            Some("Hello! What would you like to learn?\n\nClassroom greeting · no model used."),
        _ => None,
    }
}

/// A saved Codex conversation that the Home page offers to continue.
#[derive(Clone, Debug, PartialEq)]
pub struct CodeSession {
    pub id: String,
    pub title: String,
    /// Seconds since 1970, from the session file's last change.
    pub updated: u64,
    /// (from the student, text) in order.
    pub transcript: Vec<(bool, String)>,
}

/// Reads one Codex rollout file: its session id plus the visible user and assistant messages.
/// Added to every Code request. The gateway stops any single reply longer than about
/// 1,000 tokens, and the model follows a rule in the user's own message far more
/// reliably than one in its standing instructions.
#[cfg(windows)]
pub(super) const LIMIT_NOTE: &str = "\n\n[Classroom limit: the gateway stops any reply longer than about 8,000 tokens. \
Write a file of up to about 250 lines in one step; split longer files into parts. The shell is PowerShell: \
write files with Set-Content and Add-Content, never cat or <<.]";
#[cfg(not(windows))]
pub(super) const LIMIT_NOTE: &str = "\n\n[Classroom limit: the gateway stops any reply longer than about 8,000 tokens. \
Write a file of up to about 250 lines in one step; split longer files into parts.]";

pub(super) fn with_limit_note(prompt: &str) -> String {
    format!("{prompt}{LIMIT_NOTE}")
}

pub(super) fn read_rollout(text: &str, updated: u64) -> Option<CodeSession> {
    let mut id = None;
    let mut transcript: Vec<(bool, String)> = Vec::new();
    for line in text.lines().take(20_000) {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let payload = &value["payload"];
        match (value["type"].as_str(), payload["type"].as_str()) {
            (Some("session_meta"), _) => id = payload["id"].as_str().map(str::to_owned),
            (Some("response_item"), Some("message")) => {
                let mine = match payload["role"].as_str() { Some("user") => true, Some("assistant") => false, _ => continue };
                let text = payload["content"].as_array().into_iter().flatten()
                    .filter_map(|part| part["text"].as_str()).collect::<Vec<_>>().join("\n");
                let text = text.trim();
                let text = text.strip_suffix(LIMIT_NOTE.trim_start()).unwrap_or(text).trim();
                // Codex adds its own context blocks as user messages; they start with a tag.
                if text.is_empty() || text.starts_with('<') || text.starts_with("# AGENTS.md") { continue; }
                transcript.push((mine, text.chars().take(20_000).collect()));
            }
            _ => {}
        }
    }
    let id = id.filter(|id| id.len() == 36 && id.bytes().all(|byte| byte == b'-' || byte.is_ascii_hexdigit()))?;
    let first = transcript.iter().find(|(mine, _)| *mine)?.1.lines().next().unwrap_or_default().trim().to_owned();
    let title = if first.chars().count() > 70 { first.chars().take(69).collect::<String>() + "\u{2026}" } else { first };
    Some(CodeSession { id, title, updated, transcript })
}

#[cfg(any(windows, target_os = "macos", test))]
mod platform {
    use super::*;
    #[cfg(any(windows, target_os = "macos"))]
    use crate::identity::{exclusive_file, private_dir, random, storage_root, ORIGIN};
    use serde_json::json;
    use std::{
        io::Read,
        time::{Duration, Instant},
    };
    #[cfg(any(windows, target_os = "macos", test))]
    use tiny_http::Server;
    use tiny_http::{Header, Request, Response, StatusCode};

    const LIMIT: usize = 131_072;

    #[cfg(any(windows, target_os = "macos"))]
    pub fn device_access(device: Option<&NativeDevice>) -> Access {
        let scope = account_access(device);
        if scope == Access::Ready && !crate::components::codex_cli_available() {
            Access::NoWindowsProfile
        } else {
            scope
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn upstream() -> Result<ureq::Agent, String> {
        let tls = native_tls::TlsConnector::new()
            .map_err(|_| "The operating system trust store is unavailable.")?;
        Ok(ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(6))
            .timeout_read(Duration::from_secs(100))
            .timeout_write(Duration::from_secs(12))
            .tls_connector(std::sync::Arc::new(tls))
            .build())
    }

    fn send(request: ureq::Request, body: Option<&[u8]>) -> Result<ureq::Response, String> {
        let response = match body {
            Some(body) => request
                .set("Content-Type", "application/json")
                .send_bytes(body),
            None => request.call(),
        };
        match response {
            Ok(response) | Err(ureq::Error::Status(_, response)) => Ok(response),
            Err(failure) => {
                crate::diagnostics::log(&format!("gateway connection failed: {failure}"));
                Err("Classroom could not confirm the gateway request. No retry was sent.".into())
            }
        }
    }

    fn log_auto_route(surface: &str, response: &ureq::Response) {
        if let Some(route) = actual_auto_route(response.header("X-TTA-Actual-Route")) {
            crate::diagnostics::log(&format!("{surface}: TTA Auto answered via {route}"));
        }
    }

    struct Grant {
        token: String,
        ends: Instant,
        /// The project the pass was issued for, so it can be renewed mid-turn.
        project: String,
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn exchange(device: &NativeDevice, project: &str) -> Result<Grant, String> {
        let packet = device
            .stock_codex_exchange(
                json!({"project":project, "environment":"staging", "allow_claude":true}),
            )
            .map_err(|error| {
                if error.status == Some(503) {
                    "TTA Auto is unavailable for this project.".into()
                } else {
                    error.message
                }
            })?;
        let token = packet["access_token"]
            .as_str()
            .filter(|token| {
                token.strip_prefix("ct183_claude_").is_some_and(|key| {
                    key.len() == 43
                        && key
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
                })
            })
            .ok_or("Classroom returned an invalid device approval.")?;
        let lifetime = packet["expires_in"]
            .as_u64()
            .filter(|seconds| (1..=900).contains(seconds))
            .ok_or("Classroom returned an invalid device approval.")?;
        if packet["project"] != project || packet["environment"] != "staging" {
            return Err("Classroom returned an approval for the wrong project.".into());
        }
        Ok(Grant {
            token: token.into(),
            ends: Instant::now() + Duration::from_secs(lifetime),
            project: project.into(),
        })
    }

    enum Authority {
        /// A short-lived Code pass, renewed before it runs out and once if the
        /// TTA server rejects it (for example after the sign-in was renewed elsewhere).
        Staff(std::sync::Mutex<Grant>),
        /// Staff member's own OpenAI or Anthropic key; nothing goes to TTA.
        Own(crate::own_keys::OwnKey),
        Student,
        #[cfg(test)]
        FixtureStudent,
    }

    struct Gateway<'a> {
        agent: ureq::Agent,
        authority: Authority,
        device: &'a NativeDevice,
        private: String,
        host: String,
        endpoint: String,
        route: Route,
        allow_extra_provider: bool,
        status: std::sync::atomic::AtomicU16,
        /// The gateway's own reason for the last refused request.
        reason: std::sync::Mutex<String>,
    }

    impl Gateway<'_> {
        fn own(&self) -> Option<&crate::own_keys::OwnKey> {
            match &self.authority {
                Authority::Own(own) => Some(own),
                _ => None,
            }
        }

        fn model(&self) -> &str {
            self.own().map_or(self.route.model(), |own| own.model.as_str())
        }

        fn failure_message(&self) -> String {
            let status = self.status.load(std::sync::atomic::Ordering::Relaxed);
            let reason = self.reason.lock().map(|reason| reason.clone()).unwrap_or_default();
            if let Some(own) = self.own() {
                return own_failure(own.provider, status, &reason);
            }
            if let Some(message) = allowance_failure(status, &reason) {
                return message;
            }
            if let Some(message) = known_gateway_failure(status, &reason) {
                return message.into();
            }
            match status {
                401 => "Classroom sign-in or project approval expired. Sign in again before sending another request.",
                403 => "This model or project is no longer approved for your account.",
                413 => "The gateway limit was reached. Start a shorter conversation and keep the existing local edits.",
                429 => "Classroom is busy or reached its current allowance. No automatic retry was sent.",
                502 => UNCONFIRMED_GATEWAY,
                504 => GATEWAY_TIMEOUT,
                503 => "The Classroom gateway could not complete the request. No automatic retry was sent.",
                400 => "The Classroom gateway rejected this request. No automatic retry was sent.",
                _ => "Codex did not complete this turn. Check local edits and tests before trying again.",
            }.into()
        }

        /// True when the gateway itself returned a status with a specific message.
        fn failed_upstream(&self) -> bool {
            if self.own().is_some() {
                return self.status.load(std::sync::atomic::Ordering::Relaxed) >= 400;
            }
            matches!(
                self.status.load(std::sync::atomic::Ordering::Relaxed),
                400 | 401 | 403 | 413 | 429 | 502 | 503 | 504
            )
        }

        /// A fresh Code pass for the same project; the old one is revoked.
        fn renew(&self, grant: &mut Grant) -> Result<(), String> {
            if grant.project.is_empty() {
                return Err("Classroom approval expired. Relaunch from Classroom.".into());
            }
            let fresh = exchange(self.device, &grant.project)?;
            let old = std::mem::replace(grant, fresh);
            let revoke = self.agent.post(&format!("{}/session/revoke", self.endpoint))
                .set("Authorization", &format!("Bearer {}", old.token));
            let _ = send(revoke, Some(b"{}"));
            crate::diagnostics::log("Code pass renewed");
            Ok(())
        }

        /// After a 401: renew the Code pass once. False when there is nothing to renew.
        fn renew_after_refusal(&self) -> bool {
            let Authority::Staff(grant) = &self.authority else { return false };
            let Ok(mut grant) = grant.lock() else { return false };
            match self.renew(&mut grant) {
                Ok(()) => true,
                Err(error) => { crate::diagnostics::log(&format!("Code pass renewal failed: {error}")); false }
            }
        }

        fn request(&self, method: &str, path: &str) -> Result<ureq::Request, String> {
            if let Some(own) = self.own() {
                return Ok(match own.provider {
                    crate::own_keys::Provider::OpenAi => self.agent
                        .request(method, &format!("{}/{path}", self.endpoint))
                        .set("Authorization", &format!("Bearer {}", own.key)),
                    crate::own_keys::Provider::Anthropic => self.agent
                        .request(method, &format!("{}/messages", self.endpoint))
                        .set("x-api-key", &own.key)
                        .set("anthropic-version", "2023-06-01")
                        .set("Content-Type", "application/json"),
                });
            }
            let token = match (self.route, &self.authority, self.device.role()) {
                (Route::StaffClaude, Authority::Staff(grant), Role::Staff) => {
                    let mut grant = grant.lock().map_err(|_| "Classroom approval is unavailable.".to_owned())?;
                    if Instant::now() + Duration::from_secs(30) >= grant.ends {
                        self.renew(&mut grant)?;
                    }
                    grant.token.clone()
                }
                (Route::StudentAuto, Authority::Student, Role::Student) => self
                    .device
                    .stock_codex_student_token()
                    .map_err(|error| error.message)?,
                #[cfg(test)]
                (Route::StudentAuto, Authority::FixtureStudent, Role::Student) => {
                    "fixture-student".into()
                }
                _ => return Err("Classroom approval does not match this gateway.".into()),
            };
            let request = self
                .agent
                .request(method, &format!("{}/{path}", self.endpoint))
                .set("Authorization", &format!("Bearer {token}"));
            let request = if self.allow_extra_provider && method == "POST" && path == "responses" {
                request.set("X-TTA-Auto-Providers", "deepseek,anthropic")
            } else {
                request
            };
            Ok(request.set("X-TTA-Codex-Policy", "auto").set(
                "X-TTA-Codex-Platform",
                if cfg!(target_os = "macos") { "macos" } else { "windows" },
            ))
        }

        fn verify_catalog(&self) -> Result<(), String> {
            if self.own().is_some() {
                // The key and model were checked with the provider when the key was saved.
                return Ok(());
            }
            let response = send(
                self.request("GET", "models")?
                    .set("Accept", "application/json"),
                None,
            )?;
            self.status
                .store(response.status(), std::sync::atomic::Ordering::Relaxed);
            if response.status() == 200 {
                let mut body = Vec::new();
                response
                    .into_reader()
                    .take(LIMIT as u64 + 1)
                    .read_to_end(&mut body)
                    .map_err(|_| "Classroom model availability could not be checked.")?;
                let catalog: serde_json::Value = serde_json::from_slice(&body)
                    .map_err(|_| "Classroom returned an invalid model catalog.")?;
                if body.len() <= LIMIT && self.route.available(&catalog) {
                    return Ok(());
                }
            }
            if matches!(
                self.status.load(std::sync::atomic::Ordering::Relaxed),
                401 | 403
            ) {
                Err(self.failure_message())
            } else {
                Err(self.route.unavailable().into())
            }
        }

        /// Sends one Codex request to Claude and answers in the Responses format.
        fn claude_response(&self, id: u64, started: Instant, upstream: ureq::Request, body: &[u8])
            -> Response<Box<dyn Read + Send>> {
            use crate::stock_codex::anthropic_bridge as bridge;
            let Ok(request) = serde_json::from_slice::<serde_json::Value>(body) else {
                return error(400, "Codex sent an unreadable request.");
            };
            let messages = bridge::to_messages(&request, self.model(), OWN_MAX_OUTPUT);
            let packet = messages.to_string();
            let reply = send(upstream, Some(packet.as_bytes()));
            let Ok(response) = reply else {
                crate::diagnostics::log(&format!("#{id} <- no reply after {:.1}s", started.elapsed().as_secs_f32()));
                return error(502, "Claude could not be reached. No retry was sent.");
            };
            let status = response.status();
            let mut text = Vec::new();
            let _ = response.into_reader().take(LIMIT as u64 * 8).read_to_end(&mut text);
            crate::diagnostics::log(&format!("#{id} <- {status} from Claude after {:.1}s ({} bytes)",
                started.elapsed().as_secs_f32(), text.len()));
            let text = String::from_utf8_lossy(&text);
            if status != 200 {
                let reason = bridge::error_message(&text).unwrap_or_else(|| format!("status {status}"));
                crate::diagnostics::log(&format!("#{id} Claude error: {reason}"));
                if let Ok(mut last) = self.reason.lock() { *last = reason.clone(); }
                let status = if status == 529 { 503 } else { status };
                return error(status, &reason);
            }
            let Ok(reply) = serde_json::from_str::<serde_json::Value>(&text) else {
                return error(502, "Claude gave an unexpected answer. No retry was sent.");
            };
            crate::diagnostics::log(&format!("#{id} Claude usage: {} stop: {}", reply["usage"], reply["stop_reason"]));
            let stream = bridge::to_events(&reply, &bridge::custom_tools(&request), &format!("{id}"));
            Response::from_string(stream)
                .with_header(header("Content-Type", "text/event-stream"))
                .with_header(header("Cache-Control", "no-store"))
                .boxed()
        }

        fn serve(&self, mut request: Request) {
            let response = self.response(&mut request);
            self.status.store(
                response.status_code().0,
                std::sync::atomic::Ordering::Relaxed,
            );
            let _ = request.respond(response);
        }

        fn response(&self, request: &mut Request) -> Response<Box<dyn Read + Send>> {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
            let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let started = Instant::now();
            let method = request.method().as_str();
            let verb = method.to_owned();
            let Some(path) = gateway_path(method, request.url(), &self.private) else {
                return error(404, "Unknown Classroom CLI route.");
            };
            if !self.device.active() {
                return error(401, "Classroom approval expired. Relaunch from Classroom.");
            }
            if let Some(own) = self.own() {
                if method == "GET" {
                    let catalog = model_catalog_for(self.route, Some(own)).to_string();
                    return Response::from_string(catalog)
                        .with_header(header("Content-Type", "application/json"))
                        .boxed();
                }
            }
            let headers = |key: &'static str| {
                request
                    .headers()
                    .iter()
                    .filter(move |header| header.field.equiv(key))
            };
            if headers("Origin").next().is_some()
                || headers("Cookie").next().is_some()
                || headers("Host")
                    .map(|header| header.value.as_str())
                    .ne([self.host.as_str()])
            {
                return error(403, "This gateway is only available to the launched CLI.");
            }
            let submission: Vec<_> = headers("Idempotency-Key")
                .map(|header| header.value.as_str())
                .collect();
            let mut upstream = match self.request(method, &path) {
                Ok(request) => request,
                Err(message) => return error(401, &message),
            };
            if let [key] = submission.as_slice() {
                if key.is_empty()
                    || key.len() > 128
                    || !key.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-')
                    })
                {
                    return error(400, "Invalid Classroom submission identifier.");
                }
                upstream = upstream.set("Idempotency-Key", key);
            } else if !submission.is_empty() {
                return error(400, "Send only one Classroom submission identifier.");
            } else if method == "POST" && self.own().is_none() {
                // Codex sends no identifier. Without one the gateway can mistake a new request
                // for one it already admitted (409), so every request gets its own.
                match codex_submission() {
                    Ok(key) => {
                        crate::diagnostics::log(&format!("#{id} submission key {}…", &key[..key.len().min(12)]));
                        upstream = upstream.set("Idempotency-Key", &key)
                    }
                    Err(message) => return error(500, &message),
                }
            }
            let mut body = Vec::new();
            let body = if method == "POST" {
                if request
                    .as_reader()
                    .take(LIMIT as u64 + 1)
                    .read_to_end(&mut body)
                    .is_err()
                    || body.len() > LIMIT
                {
                    return error(413, "This Classroom request exceeded the combined prompt and project context limit.");
                }
                if serde_json::from_slice::<serde_json::Value>(&body)
                    .ok()
                    .and_then(|packet| packet["model"].as_str().map(str::to_owned))
                    .as_deref()
                    != Some(self.model())
                {
                    return error(
                        400,
                        "The requested model does not match the approved Classroom model.",
                    );
                }
                Some(body.as_slice())
            } else {
                None
            };
            crate::diagnostics::log(&format!(
                "#{id} -> {verb} {path} via {}: {}",
                self.own().map_or_else(|| format!("{:?}", self.route), |own| format!("own {} key", own.provider.id())),
                body.map_or_else(|| "no body".to_owned(), crate::diagnostics::describe_request),
            ));
            if let (Some(own), Some(body)) = (self.own(), body) {
                if own.provider == crate::own_keys::Provider::Anthropic {
                    return self.claude_response(id, started, upstream, body);
                }
            }
            let response = match send(upstream, body) {
                Ok(response) if response.status() == 401 && body.is_none() && self.renew_after_refusal() => {
                    // Model discovery is read-only. Never resubmit generation after a refusal.
                    self.request(&verb, &path).and_then(|again| send(again, None))
                }
                response => response,
            };
            let Ok(response) = response else {
                crate::diagnostics::log(&format!("#{id} <- no reply after {:.1}s", started.elapsed().as_secs_f32()));
                return error(
                    502,
                    "Classroom could not confirm that request. No retry was sent.",
                );
            };
            let status = response.status();
            crate::diagnostics::log(&format!("#{id} <- {status} {} after {:.1}s",
                response.status_text(), started.elapsed().as_secs_f32()));
            if self.own().is_none() && verb == "POST" && status == 200 {
                log_auto_route("Code", &response);
            }
            let content = match response
                .header("Content-Type")
                .and_then(|value| value.split(';').next())
            {
                Some("text/event-stream") => "text/event-stream",
                Some("application/json") => "application/json",
                _ => {
                    return error(
                        502,
                        "Classroom returned an unexpected response. No retry was sent.",
                    )
                }
            };
            let mut headers = vec![
                header("Content-Type", content),
                header("Cache-Control", "no-store"),
            ];
            if let Some(delay) = response
                .header("Retry-After")
                .and_then(|value| value.parse::<u16>().ok())
            {
                headers.push(header("Retry-After", &delay.to_string()));
            }
            if status != 200 || content != "text/event-stream" {
                // Keep the gateway's full answer for failures and plain replies.
                let mut text = Vec::new();
                let _ = response.into_reader().take(64 * 1024).read_to_end(&mut text);
                crate::diagnostics::log(&format!("#{id} body: {}", String::from_utf8_lossy(&text)));
                if status != 200 {
                    if let Some(reason) = serde_json::from_slice::<serde_json::Value>(&text).ok()
                        .and_then(|value| value["error"]["message"].as_str().map(str::to_owned)) {
                        if let Ok(mut last) = self.reason.lock() { *last = reason; }
                    }
                    if let (Some(body), Some(name)) = (body, body.and_then(|body| crate::diagnostics::save_request(id, body))) {
                        crate::diagnostics::log(&format!("#{id} request saved as {name} ({} bytes)", body.len()));
                    }
                }
                let length = text.len();
                return Response::new(StatusCode(status), headers, Box::new(std::io::Cursor::new(text)), Some(length), None);
            }
            Response::new(
                StatusCode(status),
                headers,
                Box::new(crate::diagnostics::StreamLog::new(response.into_reader(), id, started)),
                None,
                None,
            )
        }
    }

    impl Drop for Gateway<'_> {
        fn drop(&mut self) {
            if let Authority::Staff(grant) = &self.authority {
                let Ok(grant) = grant.lock() else { return };
                let revoke = self
                    .agent
                    .post(&format!("{}/session/revoke", self.endpoint))
                    .set("Authorization", &format!("Bearer {}", grant.token));
                let _ = send(revoke, Some(b"{}"));
            }
        }
    }

    fn header(name: &str, value: &str) -> Header {
        Header::from_bytes(name, value).expect("controlled response header")
    }

    fn error(status: u16, message: &str) -> Response<Box<dyn Read + Send>> {
        Response::from_string(json!({"error":{"message":message}}).to_string())
            .with_status_code(status)
            .with_header(header("Content-Type", "application/json"))
            .boxed()
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub fn run_turn(
        device: &NativeDevice,
        project_id: &str,
        selected: &Path,
        prompt: &str,
        resume: Option<&str>,
        allow_hosted: bool,
        allow_extra_provider: bool,
        event: impl FnMut(crate::stock_codex::CodingEvent),
    ) -> Result<String, String> {
        STOP_CODE.store(false, std::sync::atomic::Ordering::Release);
        let result = start_turn(device, project_id, selected, prompt, resume, allow_hosted, allow_extra_provider, event);
        if let Err(error) = &result {
            crate::diagnostics::log(&format!("Code turn ended with an error shown to the user: {error}"));
        }
        result
    }

    fn start_turn(
        device: &NativeDevice,
        project_id: &str,
        selected: &Path,
        prompt: &str,
        resume: Option<&str>,
        allow_hosted: bool,
        allow_extra_provider: bool,
        event: impl FnMut(crate::stock_codex::CodingEvent),
    ) -> Result<String, String> {
        let scope = account_access(Some(device));
        if scope != Access::Ready {
            return Err(scope.message().into());
        }
        let route =
            Route::account(device).ok_or("No Codex route is available for this account.")?;
        if (route == Route::StaffClaude) != allow_hosted {
            return Err(
                "Choose the consent option that matches this project's approved model.".into(),
            );
        }
        if prompt.trim().is_empty() || prompt.len() > 8192 || prompt.contains('\0') {
            return Err("Enter a task under 8 KiB.".into());
        }
        if resume.is_some_and(|id| !valid_session_id(id)) {
            return Err("The selected Codex conversation ID is invalid.".into());
        }
        let own = if route == Route::StaffClaude { crate::own_keys::in_use() } else { None };
        crate::diagnostics::log(&format!(
            "=== Codex turn start: route={route:?} model={} prompt={} chars resume={resume:?} portal={}{}",
            own.as_ref().map_or(route.model(), |own| own.model.as_str()), prompt.chars().count(), crate::VERSION,
            own.as_ref().map_or_else(String::new, |own| format!(" paid by own {} key", own.provider.id())),
        ));
        let executable = crate::components::codex_cli()?;
        let root = storage_root()?;
        let grant = crate::coding::projects(device)?
            .into_iter()
            .find(|project| project.id == project_id)
            .ok_or("This account does not have access to that staging project.")?;
        if !["read", "write", "infer"]
            .iter()
            .all(|action| grant.permissions.contains(*action))
        {
            return Err("This project needs read, edit and inference approval for Codex.".into());
        }
        let folder = project_folder(selected, &root)?;
        let checkout = crate::checkout::Checkout::open(&folder, device, project_id)?;
        let _project_lock = checkout.lock()?;
        let profiles = profiles_root(&root, device.remembered());
        private_dir(&profiles)?;
        let profile = profiles.join(private_profile_id(
            route,
            device.seat(),
            project_id,
            &folder,
        ));
        private_dir(&profile)?;
        let _profile_lock = exclusive_file(&profile.join("launch.lock"))?;
        let server =
            Server::http("127.0.0.1:0").map_err(|_| "Could not open the private Codex gateway.")?;
        let host = server
            .server_addr()
            .to_ip()
            .ok_or("The private gateway is unavailable.")?
            .to_string();
        let gateway = Gateway {
            agent: upstream()?,
            endpoint: match &own {
                Some(own) if own.provider == crate::own_keys::Provider::OpenAi => "https://api.openai.com/v1".into(),
                Some(_) => "https://api.anthropic.com/v1".into(),
                None => format!("{ORIGIN}{}", route.endpoint(project_id)?),
            },
            authority: match (route, own) {
                (Route::StaffClaude, Some(own)) => Authority::Own(own),
                (Route::StaffClaude, None) => Authority::Staff(std::sync::Mutex::new(exchange(device, project_id)?)),
                (Route::StudentAuto, _) => Authority::Student,
            },
            device,
            private: format!("/{}", random()?),
            host,
            route,
            allow_extra_provider,
            status: std::sync::atomic::AtomicU16::new(0),
            reason: Default::default(),
        };
        gateway.verify_catalog()?;
        if !device.active() {
            return Err("Sign in again before starting Codex.".into());
        }
        let command = coding_command(&executable, &folder, &profile, &gateway, resume)?;
        execute(command, prompt, server, &gateway, event)
    }

    /// True when the TTA report inbox on the gateway server answers.
    pub fn report_inbox_live() -> bool {
        upstream().ok().and_then(|agent| agent.get(&format!("{ORIGIN}/ct183/reports/v1/health")).call().ok())
            .is_some_and(|response| response.status() == 200)
    }

    /// Sends a problem report to the TTA report inbox, proving the sender with
    /// the same approval Code uses. Returns the inbox's report ID.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn send_report(device: &NativeDevice, project_id: &str, mut body: serde_json::Value) -> Result<String, String> {
        let route = Route::account(device).ok_or("No TTA AI route is available for this account.")?;
        let agent = upstream()?;
        let (token, endpoint) = match route {
            Route::StaffClaude => (exchange(device, project_id)?.token, Some(format!("{ORIGIN}{}", route.endpoint(project_id)?))),
            Route::StudentAuto => (device.stock_codex_student_token().map_err(|error| error.message)?, None),
        };
        body["route"] = json!(if route == Route::StaffClaude { "staff" } else { "student" });
        body["project"] = json!(project_id);
        let result = send(agent.post(&format!("{ORIGIN}/ct183/reports/v1/reports"))
            .set("Authorization", &format!("Bearer {token}")), Some(body.to_string().as_bytes()));
        if let Some(endpoint) = endpoint {
            let _ = send(agent.post(&format!("{endpoint}/session/revoke"))
                .set("Authorization", &format!("Bearer {token}")), Some(b"{}"));
        }
        let response = result?;
        let status = response.status();
        let mut text = String::new();
        let _ = response.into_reader().take(4096).read_to_string(&mut text);
        crate::diagnostics::log(&format!("Report upload: status {status}; {text}"));
        match status {
            201 => serde_json::from_str::<serde_json::Value>(&text).ok()
                .and_then(|value| value["id"].as_str().map(str::to_owned))
                .ok_or_else(|| "The TTA report inbox gave an unexpected answer.".into()),
            429 => Err("Too many reports were sent recently. Your report is saved on this PC.".into()),
            401 => Err("The TTA report inbox could not confirm your sign-in. Your report is saved on this PC.".into()),
            _ => Err(format!("The TTA report inbox could not take the report (status {status}). It is saved on this PC.")),
        }
    }

    /// One "Ask TTA AI" chat turn: no files, no tools, no Codex process. It
    /// uses the same scoped project approval, model check and gateway route
    /// as Code, and streams the answer back through `delta`.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn chat_turn(
        device: &NativeDevice,
        project_id: &str,
        history: &[(bool, String)],
        prompt: &str,
        allow_hosted: bool,
        allow_extra_provider: bool,
        context: &str,
        mut delta: impl FnMut(&str),
    ) -> Result<(), ChatError> {
        let scope = account_access(Some(device));
        if scope != Access::Ready {
            return Err(scope.message().into());
        }
        let route = Route::account(device).ok_or("No TTA AI route is available for this account.")?;
        if (route == Route::StaffClaude) != allow_hosted {
            return Err("Choose the consent option that matches this project's approved model.".into());
        }
        if prompt.trim().is_empty() || prompt.len() > 40_000 || prompt.contains('\0') {
            return Err("Enter a shorter question, or attach fewer files.".into());
        }
        let grant = crate::coding::projects(device)?
            .into_iter()
            .find(|project| project.id == project_id)
            .ok_or("This account does not have access to that project.")?;
        if !["read", "infer"].iter().all(|action| grant.permissions.contains(*action)) {
            return Err("This project is not approved for TTA AI chat.".into());
        }
        if let Some(greeting) = student_chat_greeting(route, prompt) {
            delta(greeting);
            return Ok(());
        }
        let gateway = Gateway {
            agent: upstream()?,
            authority: match route {
                Route::StaffClaude => Authority::Staff(std::sync::Mutex::new(exchange(device, project_id)?)),
                Route::StudentAuto => Authority::Student,
            },
            device,
            private: String::new(),
            host: String::new(),
            endpoint: format!("{ORIGIN}{}", route.endpoint(project_id)?),
            route,
            allow_extra_provider,
            status: std::sync::atomic::AtomicU16::new(0),
            reason: Default::default(),
        };
        gateway.verify_catalog()?;
        let submission = chat_submission()?;
        let body = chat_body(route, history, prompt, &submission, context);
        if body.len() > LIMIT {
            return Err("This conversation is too long. Start a new chat.".into());
        }
        let response = send(
            gateway.request("POST", "responses")?
                .set("Accept", "text/event-stream")
                .set("Idempotency-Key", &submission),
            Some(body.as_bytes()),
        ).map_err(|_| UNCONFIRMED_GATEWAY)?;
        let status = response.status();
        gateway.status.store(status, std::sync::atomic::Ordering::Relaxed);
        let stream = response.header("Content-Type").is_some_and(|kind| kind.starts_with("text/event-stream"));
        if route == Route::StudentAuto && status == 429 {
            return Err(read_student_chat_limit(response));
        }
        if status != 200 || !stream {
            let mut text = String::new();
            let _ = response.into_reader().take(16_384).read_to_string(&mut text);
            crate::diagnostics::log(&format!("Chat request failed: status {status}"));
            let reported = serde_json::from_str::<serde_json::Value>(&text).ok()
                .and_then(|value| value["error"]["message"].as_str().map(str::to_owned));
            if let Some(message) = allowance_failure(status, reported.as_deref().unwrap_or_default()) {
                return Err(message.into());
            }
            if let Some(message) = known_gateway_failure(status, reported.as_deref().unwrap_or_default()) {
                return Err(message.into());
            }
            if status == 409 { return Err(chat_failure(status).into()); }
            return Err(match (gateway.failed_upstream(), reported) {
                (true, _) | (false, None) => chat_failure(status),
                (false, Some(message)) => format!("TTA AI could not answer: {}", clean(&message)),
            }.into());
        }
        log_auto_route("Chat", &response);
        read_chat_stream(response.into_reader(), &mut delta).map_err(Into::into)
    }

    pub(super) fn read_student_chat_limit(response: ureq::Response) -> ChatError {
        let retry_after = response.header("Retry-After").map(str::to_owned);
        let reason = response.header("X-TTA-Limit-Reason").map(str::to_owned);
        let mut body = Vec::new();
        let packet = match response.into_reader().take(16_385).read_to_end(&mut body) {
            Ok(n) if n <= 16_384 => serde_json::from_slice(&body).unwrap_or_default(),
            _ => serde_json::Value::Null,
        };
        student_chat_limit(&packet, reason.as_deref(), retry_after.as_deref())
    }

    /// One OpenCode step over the same TTA route as Code and Chat: the Responses API, with
    /// function tools. It allows far longer prompts and replies than the `inference` route.
    /// Returns the response's output items (messages and function calls) and whether the reply
    /// was cut off at the output limit.
    pub fn tool_turn(
        device: &NativeDevice,
        project_id: &str,
        instructions: &str,
        input: Vec<serde_json::Value>,
        tools: Vec<serde_json::Value>,
    ) -> Result<(Vec<serde_json::Value>, bool), String> {
        let scope = account_access(Some(device));
        if scope != Access::Ready {
            return Err(scope.message().into());
        }
        let route = Route::account(device).ok_or("No TTA AI route is available for this account.")?;
        let grant = crate::coding::projects(device)?
            .into_iter()
            .find(|project| project.id == project_id)
            .ok_or("This account does not have access to that project.")?;
        if !["read", "infer"].iter().all(|action| grant.permissions.contains(*action)) {
            return Err("This project is not approved for TTA AI.".into());
        }
        let gateway = Gateway {
            agent: upstream()?,
            authority: match route {
                Route::StaffClaude => Authority::Staff(std::sync::Mutex::new(exchange(device, project_id)?)),
                Route::StudentAuto => Authority::Student,
            },
            device,
            private: String::new(),
            host: String::new(),
            endpoint: format!("{ORIGIN}{}", route.endpoint(project_id)?),
            route,
            allow_extra_provider: false,
            status: std::sync::atomic::AtomicU16::new(0),
            reason: Default::default(),
        };
        gateway.verify_catalog()?;
        let submission = chat_submission()?;
        let body = serde_json::json!({
            "model": route.model(), "instructions": instructions, "input": input,
            "tools": tools, "tool_choice": "auto", "parallel_tool_calls": false,
            "store": false, "stream": true, "include": [], "prompt_cache_key": submission,
        }).to_string();
        if body.len() > 400_000 {
            return Err("This OpenCode conversation is too long. Start a new session in OpenCode.".into());
        }
        crate::diagnostics::log(&format!("OpenCode step -> POST responses via {route:?}: {}",
            crate::diagnostics::describe_request(body.as_bytes())));
        let response = send(
            gateway.request("POST", "responses")?
                .set("Accept", "text/event-stream")
                .set("Idempotency-Key", &submission),
            Some(body.as_bytes()),
        )?;
        let status = response.status();
        gateway.status.store(status, std::sync::atomic::Ordering::Relaxed);
        let stream = response.header("Content-Type").is_some_and(|kind| kind.starts_with("text/event-stream"));
        if status != 200 || !stream {
            let mut text = String::new();
            let _ = response.into_reader().take(16_384).read_to_string(&mut text);
            crate::diagnostics::log(&format!("OpenCode step failed: status {status}; body: {text}"));
            let reported = serde_json::from_str::<serde_json::Value>(&text).ok()
                .and_then(|value| value["error"]["message"].as_str().map(str::to_owned));
            if let Some(message) = allowance_failure(status, reported.as_deref().unwrap_or_default()) {
                return Err(message);
            }
            if let Some(message) = known_gateway_failure(status, reported.as_deref().unwrap_or_default()) {
                return Err(message.into());
            }
            if status == 409 { return Err(chat_failure(status)); }
            return Err(match (gateway.failed_upstream(), reported) {
                (true, _) | (false, None) => chat_failure(status),
                (false, Some(message)) => format!("TTA AI could not answer: {}", clean(&message)),
            });
        }
        log_auto_route("OpenCode", &response);
        read_tool_stream(response.into_reader())
    }

    /// Collects the output items of a streamed Responses reply.
    pub(super) fn read_tool_stream(reader: impl Read) -> Result<(Vec<serde_json::Value>, bool), String> {
        use std::io::BufRead;
        let mut items = Vec::new();
        for line in std::io::BufReader::new(reader.take(8 * 1024 * 1024)).lines() {
            let line = line.map_err(|_| "The TTA AI answer was interrupted.".to_owned())?;
            let Some(data) = line.strip_prefix("data:").map(str::trim) else { continue; };
            let Ok(event) = serde_json::from_str::<serde_json::Value>(data) else { continue; };
            match event["type"].as_str().unwrap_or_default() {
                "response.output_item.done" => items.push(event["item"].clone()),
                "response.completed" => {
                    if let Some(output) = event["response"]["output"].as_array().filter(|output| !output.is_empty()) {
                        items = output.clone();
                    }
                    return Ok((items, false));
                }
                "response.incomplete" => return Ok((items, true)),
                "response.failed" | "error" => {
                    let message = event["response"]["error"]["message"].as_str()
                        .or_else(|| event["message"].as_str())
                        .or_else(|| event["error"]["message"].as_str())
                        .map(clean);
                    return Err(match message {
                        Some(message) => format!("TTA AI stopped: {message}"),
                        None => "TTA AI stopped before finishing the answer.".into(),
                    });
                }
                _ => {}
            }
        }
        if items.is_empty() { Err("TTA AI ended without an answer.".into()) } else { Ok((items, false)) }
    }

    /// A new gateway submission identifier for one Codex request.
    pub(super) fn codex_submission() -> Result<String, String> {
        Ok(format!("codex:{}", random()?))
    }

    /// A new gateway submission identifier for one chat question.
    pub(super) fn chat_submission() -> Result<String, String> {
        Ok(format!("chat:{}", random()?))
    }

    fn chat_failure(status: u16) -> String {
        match status {
            401 => "Classroom sign-in or project approval expired. Sign in again.",
            403 => "TTA AI chat is not approved for this account or project.",
            409 => "This request was already accepted or is still running. No retry was sent.",
            413 => "This conversation is too long. Start a new chat.",
            429 => "TTA AI is busy or your allowance is used up. No automatic retry was sent.",
            502 => UNCONFIRMED_GATEWAY,
            504 => GATEWAY_TIMEOUT,
            _ => "TTA AI could not answer right now. No automatic retry was sent.",
        }.into()
    }

    fn clean(text: &str) -> String {
        text.chars().filter(|ch| !ch.is_control()).take(400).collect()
    }

    const CHAT_INSTRUCTIONS: &str = "You are TTA AI, the learning assistant of The Tech Academy. \
Help students and staff with any school subject: programming and technology first, and also \
science, maths, languages, history and other subjects. Explain clearly and step by step, \
prefer guiding questions and hints over complete homework solutions, and keep answers short unless \
asked for more. You cannot see or change the user's files; suggest the Code tab for work on a project. \
Use the facts in [Context] (date, time, time zone, the user's name and allowance) to answer everyday questions \
directly: for the time in another place, work it out from the user's time and that place's UTC offset. \
You cannot browse the web; say so only for live facts such as news, prices or weather.";

    /// The Responses request Codex itself sends, without tools. Older turns
    /// are dropped first so the request stays inside the model's window.
    pub(super) fn chat_body(route: Route, history: &[(bool, String)], prompt: &str, request: &str, context: &str) -> String {
        const BUDGET: usize = 24_000;
        let mut used = prompt.len();
        let mut kept = Vec::new();
        for (user, text) in history.iter().rev().take(16) {
            used += text.len();
            if used > BUDGET { break; }
            kept.push((*user, text.as_str()));
        }
        kept.reverse();
        kept.push((true, prompt));
        let input: Vec<_> = kept.into_iter().map(|(user, text)| if user {
            json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": text}]})
        } else {
            json!({"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": text}]})
        }).collect();
        json!({
            "model": route.model(),
            "instructions": if context.is_empty() { CHAT_INSTRUCTIONS.to_owned() } else { format!("{CHAT_INSTRUCTIONS}\n\n[Context]\n{context}") },
            "input": input,
            "tools": [], "tool_choice": "auto", "parallel_tool_calls": false,
            "store": false, "stream": true, "include": [], "prompt_cache_key": request,
        }).to_string()
    }

    pub(super) fn read_chat_stream(reader: impl Read, delta: &mut impl FnMut(&str)) -> Result<(), String> {
        use std::io::BufRead;
        let mut received = 0usize;
        for line in std::io::BufReader::new(reader.take(4 * 1024 * 1024)).lines() {
            let line = line.map_err(|_| UNCONFIRMED_GATEWAY.to_owned())?;
            let Some(data) = line.strip_prefix("data:").map(str::trim) else { continue; };
            let Ok(event) = serde_json::from_str::<serde_json::Value>(data) else { continue; };
            match event["type"].as_str().unwrap_or_default() {
                "response.output_text.delta" => {
                    if let Some(text) = event["delta"].as_str() {
                        received += text.len();
                        delta(text);
                    }
                }
                "response.completed" => return Ok(()),
                "response.failed" | "response.incomplete" | "error" => {
                    let message = event["response"]["error"]["message"].as_str()
                        .or_else(|| event["message"].as_str())
                        .or_else(|| event["error"]["message"].as_str());
                    return Err(match message {
                        Some(message) => known_gateway_failure(502, message).map(str::to_owned)
                            .unwrap_or_else(|| format!("TTA AI stopped: {}", clean(message))),
                        None => "TTA AI stopped before finishing the answer.".into(),
                    });
                }
                _ => {}
            }
        }
        if received > 0 { Ok(()) } else { Err("TTA AI ended without an answer. No automatic retry was sent.".into()) }
    }

    #[cfg(any(windows, target_os = "macos", test))]
    fn valid_session_id(id: &str) -> bool {
        id.len() == 36
            && id.bytes().enumerate().all(|(index, byte)| {
                if [8, 13, 18, 23].contains(&index) {
                    byte == b'-'
                } else {
                    byte.is_ascii_hexdigit()
                }
            })
    }

    #[cfg(any(windows, target_os = "macos"))]
    /// Codex conversations saved for this account, project and folder, newest first.
    pub fn recent_sessions(device: &NativeDevice, project_id: &str, selected: &Path, limit: usize) -> Vec<CodeSession> {
        let (Some(route), Ok(root)) = (Route::account(device), storage_root()) else { return Vec::new() };
        let Ok(folder) = project_folder(selected, &root) else { return Vec::new() };
        let sessions = profiles_root(&root, device.remembered())
            .join(private_profile_id(route, device.seat(), project_id, &folder))
            .join("sessions");
        let mut files = Vec::new();
        collect_rollouts(&sessions, 0, &mut files);
        files.sort_by(|a, b| b.1.cmp(&a.1));
        files.into_iter()
            .filter_map(|(path, updated)| std::fs::read_to_string(path).ok().and_then(|text| read_rollout(&text, updated)))
            .take(limit)
            .collect()
    }

    fn collect_rollouts(dir: &Path, depth: usize, files: &mut Vec<(PathBuf, u64)>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten().take(5_000) {
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            if meta.is_dir() && depth < 4 {
                collect_rollouts(&entry.path(), depth + 1, files);
            } else if meta.is_file() && name.starts_with("rollout-") && name.ends_with(".jsonl") && meta.len() < 16 << 20 {
                let updated = meta.modified().ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |time| time.as_secs());
                files.push((entry.path(), updated));
            }
        }
    }

    fn project_folder(selected: &Path, storage: &Path) -> Result<PathBuf, String> {
        let folder = crate::checkout::selected_root(selected)?;
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .and_then(|path| path.canonicalize().ok())
            .ok_or("The operating-system home folder is unavailable.")?;
        let storage = storage
            .canonicalize()
            .map_err(|_| "The Classroom storage folder is unavailable.")?;
        if home.starts_with(&folder)
            || storage.starts_with(&folder)
            || folder.starts_with(&storage)
            || folder.starts_with(home.join("Library"))
            || folder.starts_with(home.join("AppData"))
            || folder
                .components()
                .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
        {
            return Err(
                "Choose a dedicated local project folder outside account and settings folders."
                    .into(),
            );
        }
        if cfg!(windows) && folder.starts_with(&home) {
            // The Windows sandbox denies reads of the profile, and its shell
            // cannot start inside a denied folder.
            return Err(windows_profile_folder_message().into());
        }
        Ok(folder)
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn coding_command(
        executable: &Path,
        folder: &Path,
        profile: &Path,
        gateway: &Gateway<'_>,
        resume: Option<&str>,
    ) -> Result<std::process::Command, String> {
        use std::process::{Command, Stdio};
        let catalog = profile.join("classroom-models.json");
        let file = tempfile::NamedTempFile::new_in(profile)
            .map_err(|_| "Could not prepare the private Codex model catalog.")?;
        serde_json::to_writer(file.as_file(), &model_catalog_for(gateway.route, gateway.own()))
            .map_err(|_| "Could not write the private Codex model catalog.")?;
        file.persist(&catalog)
            .map_err(|_| "Could not update the private Codex model catalog.")?;
        let path = catalog
            .to_str()
            .ok_or("The private Codex catalog path is invalid.")?;
        let mut command = Command::new(executable);
        command
            .current_dir(folder)
            .env_clear()
            .env("CODEX_HOME", profile)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in [
            "APPDATA",
            "LOCALAPPDATA",
            "USERPROFILE",
            "HOMEDRIVE",
            "HOMEPATH",
            "PATH",
            "PATHEXT",
            "TEMP",
            "TMP",
            "SYSTEMROOT",
            "SYSTEMDRIVE",
            "COMSPEC",
            "PROGRAMFILES",
            "PROGRAMDATA",
            "PROGRAMFILES(X86)",
            "PROCESSOR_ARCHITECTURE",
            "HOME",
            "TMPDIR",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        command
            .args(config_args_for(
                &format!("http://{}{}", gateway.host, gateway.private),
                gateway.route,
                gateway.own(),
            ))
            .args(["-c", &format!("model_catalog_json={}", json!(path))])
            .args([
                "exec",
                "--strict-config",
                "--ignore-user-config",
                "--ignore-rules",
                "--disable",
                "hooks",
                "--json",
                "--skip-git-repo-check",
            ]);
        if let Some(id) = resume {
            command.args(["resume", id]);
        }
        command.arg("-");
        Ok(command)
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn execute(
        mut command: std::process::Command,
        prompt: &str,
        server: Server,
        gateway: &Gateway<'_>,
        mut event: impl FnMut(crate::stock_codex::CodingEvent),
    ) -> Result<String, String> {
        use crate::stock_codex::CodingEvent;
        use std::{
            io::{BufRead, BufReader, Write},
            sync::{
                atomic::{AtomicBool, Ordering},
                mpsc,
            },
            thread,
        };
        let mut child = command
            .spawn()
            .map_err(|_| "The verified Codex CLI could not start.")?;
        let input = child
            .stdin
            .take()
            .expect("configured piped stdin")
            .write_all(if gateway.own().is_some() { prompt.to_owned() } else { with_limit_note(prompt) }.as_bytes());
        if input.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Codex exited before it received the request.".into());
        }
        let stdout = child.stdout.take().expect("configured piped stdout");
        // Keep only the tail of stderr so a noisy CLI cannot grow memory.
        let (error_sender, error_receiver) = mpsc::sync_channel::<String>(1);
        if let Some(stderr) = child.stderr.take() {
            thread::spawn(move || {
                let mut tail = std::collections::VecDeque::with_capacity(16 * 1024);
                let mut reader = BufReader::new(stderr);
                let mut chunk = [0u8; 4096];
                while let Ok(count) = std::io::Read::read(&mut reader, &mut chunk) {
                    if count == 0 {
                        break;
                    }
                    tail.extend(&chunk[..count]);
                    let excess = tail.len().saturating_sub(16 * 1024);
                    tail.drain(..excess);
                }
                let bytes: Vec<u8> = tail.into_iter().collect();
                let _ = error_sender.send(String::from_utf8_lossy(&bytes).into_owned());
            });
        }
        let (sender, receiver) = mpsc::sync_channel(16);
        let output = thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut bytes = Vec::new();
                let count = reader
                    .by_ref()
                    .take(256 * 1024 + 1)
                    .read_until(b'\n', &mut bytes);
                match count {
                    Ok(0) => break,
                    Ok(size) if size <= 256 * 1024 => {
                        if sender
                            .send(serde_json::from_slice::<serde_json::Value>(&bytes))
                            .is_err()
                        {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        });
        let done = AtomicBool::new(false);
        let end = Instant::now() + Duration::from_secs(480);
        let result = thread::scope(|scope| {
            scope.spawn(|| {
                while !done.load(Ordering::Acquire) {
                    if let Ok(Some(request)) = server.recv_timeout(Duration::from_millis(60)) {
                        gateway.serve(request);
                    }
                }
            });
            let mut thread_id = None;
            let mut completed = false;
            let mut interrupted = false;
            let mut reported: Option<String> = None;
            let mut stopped = false;
            loop {
                if Instant::now() >= end || !gateway.device.active() {
                    interrupted = true;
                    let _ = child.kill();
                    break;
                }
                if STOP_CODE.swap(false, Ordering::AcqRel) {
                    stopped = true;
                    let _ = child.kill();
                    break;
                }
                let row = match receiver.recv_timeout(Duration::from_millis(100)) {
                    Ok(Ok(row)) => row,
                    Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let item = &row["item"];
                match row["type"].as_str() {
                    Some("thread.started") => {
                        thread_id = row["thread_id"]
                            .as_str()
                            .filter(|id| valid_session_id(id))
                            .map(str::to_owned)
                    }
                    Some("turn.completed") => completed = true,
                    Some("error") => {
                        reported = row["message"].as_str().map(str::to_owned).or(reported)
                    }
                    Some("turn.failed") => {
                        reported = row["error"]["message"]
                            .as_str()
                            .map(str::to_owned)
                            .or(reported)
                    }
                    Some("item.started") if item["type"] == "command_execution" => {
                        event(CodingEvent::CommandStarted)
                    }
                    Some("item.completed") => match item["type"].as_str() {
                        Some("agent_message") => {
                            if let Some(message) = item["text"].as_str() {
                                event(CodingEvent::Message(message.chars().take(16_000).collect()));
                            }
                        }
                        Some("command_execution") => {
                            if let Some(code) = item["exit_code"].as_i64() {
                                event(CodingEvent::CommandFinished(code as i32));
                            }
                        }
                        Some("file_change") => event(CodingEvent::FileChanges),
                        _ => {}
                    },
                    _ => {}
                }
            }
            let exit = child.wait();
            done.store(true, Ordering::Release);
            if stopped {
                return Err("You stopped the assistant. Edits it already made stay in your folder; see Changes below to undo them.".into());
            }
            if interrupted {
                return Err("Codex stopped. Check the local folder for completed edits before sending another request.".into());
            }
            if !completed || exit.is_err() || exit.as_ref().is_ok_and(|status| !status.success()) {
                let message = gateway.failure_message();
                // A helper process may still hold stderr open; never wait long for it.
                let stderr = error_receiver
                    .recv_timeout(Duration::from_millis(500))
                    .unwrap_or_default();
                crate::diagnostics::log(&format!(
                    "Codex turn failed: completed={completed} exit={:?} reported={:?}\nCodex stderr (last part):\n{}",
                    exit.as_ref().map(|status| status.code()),
                    reported,
                    stderr.chars().rev().take(6000).collect::<Vec<_>>().into_iter().rev().collect::<String>(),
                ));
                if gateway.failed_upstream() {
                    let status = gateway.status.load(std::sync::atomic::Ordering::Relaxed);
                    if gateway.own().is_none() && (matches!(status, 502 | 504)
                        || message == HELD_USAGE || message == HELD_TIMEOUT) {
                        return Err(message);
                    }
                    if let Some(detail) = gateway_failure(&message, reported.as_deref()) {
                        return Err(detail);
                    }
                } else {
                    if let Some(detail) = codex_failure(reported.as_deref(), &stderr) {
                        return Err(detail);
                    }
                }
                return Err(message);
            }
            crate::diagnostics::log(&format!("Codex turn finished: thread={thread_id:?}"));
            thread_id.ok_or_else(|| "Codex ended without a verifiable conversation ID.".into())
        });
        drop(receiver);
        // On a timeout a running tool may still briefly own the stdout descriptor.
        if output.is_finished() {
            let _ = output.join();
        }
        result
    }

    #[cfg(all(test, any(windows, target_os = "macos")))]
    #[test]
    #[ignore = "runs the installed stock Codex CLI against a local fake Claude server"]
    fn stock_cli_works_through_the_claude_translator_with_an_own_key() {
        use std::{fs, thread};
        let executable = crate::components::codex_cli().unwrap();
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("fixture-projects");
        fs::create_dir_all(&base).unwrap();
        let projects = tempfile::tempdir_in(base).unwrap();
        let folder = fs::canonicalize(projects.path()).unwrap().join("project");
        fs::create_dir(&folder).unwrap();
        let root = tempfile::tempdir().unwrap();
        let profile = root.path().join("profile");
        fs::create_dir(&profile).unwrap();
        let device = crate::identity::fixture_seat(Role::Staff, "ct183-google-staff-06", true);
        let claude = Server::http("127.0.0.1:0").unwrap();
        let local = Server::http("127.0.0.1:0").unwrap();
        let key = format!("sk-ant-api03-{}", "f".repeat(40));
        let gateway = Gateway {
            agent: ureq::AgentBuilder::new().timeout(Duration::from_secs(20)).build(),
            authority: Authority::Own(crate::own_keys::OwnKey {
                provider: crate::own_keys::Provider::Anthropic, key: key.clone(), model: "claude-sonnet-5-5".into(),
            }),
            device: &device,
            private: "/own-key-test".into(),
            host: local.server_addr().to_ip().unwrap().to_string(),
            endpoint: format!("http://{}/v1", claude.server_addr().to_ip().unwrap()),
            route: Route::StaffClaude,
            allow_extra_provider: false,
            status: std::sync::atomic::AtomicU16::new(0),
            reason: Default::default(),
        };
        thread::scope(|scope| {
            scope.spawn(|| {
                let mut calls = 0;
                while let Some(mut request) = claude.recv_timeout(Duration::from_secs(120)).unwrap() {
                    assert_eq!(request.url(), "/v1/messages");
                    let sent_key = request.headers().iter().find(|h| h.field.equiv("x-api-key")).map(|h| h.value.to_string());
                    assert_eq!(sent_key.as_deref(), Some(key.as_str()));
                    assert!(request.headers().iter().all(|h| !h.field.equiv("Authorization")));
                    let mut body = String::new();
                    request.as_reader().read_to_string(&mut body).unwrap();
                    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
                    assert_eq!(parsed["model"], "claude-sonnet-5-5");
                    assert!(!body.contains("Classroom limit") && !body.contains("8,000 tokens"), "TTA reply-cap guidance must not reach own-key requests");
                    calls += 1;
                    let reply = if calls == 1 {
                        assert!(parsed["tools"].as_array().unwrap().iter().any(|tool| tool["name"] == "apply_patch"));
                        json!({"content":[{"type":"text","text":"Creating the file."},
                            {"type":"tool_use","id":"toolu_01","name":"apply_patch",
                             "input":{"input":"*** Begin Patch\n*** Add File: hello.txt\n+Made with my own key\n*** End Patch"}}],
                            "stop_reason":"tool_use","usage":{"input_tokens":50,"output_tokens":20}})
                    } else {
                        let last = parsed["messages"].as_array().unwrap().last().unwrap().clone();
                        assert_eq!(last["role"], "user");
                        assert_eq!(last["content"][0]["type"], "tool_result");
                        assert_eq!(last["content"][0]["tool_use_id"], "toolu_01");
                        json!({"content":[{"type":"text","text":"Created hello.txt."}],
                            "stop_reason":"end_turn","usage":{"input_tokens":80,"output_tokens":5}})
                    };
                    request.respond(Response::from_string(reply.to_string())
                        .with_header(header("Content-Type","application/json"))).unwrap();
                    if calls == 2 { break; }
                }
                assert_eq!(calls, 2);
            });
            gateway.verify_catalog().unwrap();
            let mut command = coding_command(&executable, &folder, &profile, &gateway, None).unwrap();
            command.stderr(std::process::Stdio::inherit());
            let mut events = Vec::new();
            let result = execute(command, "Create hello.txt.", local, &gateway, |event| events.push(event));
            assert!(result.is_ok(), "{result:?}, events: {events:?}");
            assert_eq!(fs::read_to_string(folder.join("hello.txt")).unwrap().trim(), "Made with my own key");
        });
    }

    #[test]
    #[ignore = "set TTA_FIXTURE_CODEX to an official stock Codex CLI and allow loopback"]
    fn stock_cli_creates_and_reads_a_real_file_for_both_classroom_roles() {
        use crate::stock_codex::CodingEvent;
        use std::{fs, thread};
        let executable = std::env::var_os("TTA_FIXTURE_CODEX")
            .map(PathBuf::from)
            .map(Ok)
            .unwrap_or_else(crate::components::codex_cli)
            .unwrap();
        for route in [Route::StaffClaude, Route::StudentAuto] {
            let root = tempfile::tempdir().unwrap();
            // Windows denies reads of the user profile and temp folders, and a
            // project inside them cannot be used, so the project goes beside the
            // build output and the protected file stays in the temp folder.
            let projects = if cfg!(windows) {
                let base = std::env::var_os("TTA_FIXTURE_PROJECT_ROOT")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("fixture-projects"));
                fs::create_dir_all(&base).unwrap();
                tempfile::tempdir_in(base).unwrap()
            } else {
                tempfile::tempdir().unwrap()
            };
            let folder = fs::canonicalize(projects.path()).unwrap().join("project");
            let profile = root.path().join("profile");
            let sentinel = if cfg!(windows) {
                root.path().join("adjacent.txt")
            } else {
                projects.path().join("adjacent.txt")
            };
            fs::write(&sentinel, "UNRELATED_FIXTURE_SECRET_657").unwrap();
            fs::create_dir(&folder).unwrap();
            fs::create_dir(&profile).unwrap();
            let role = if route == Route::StaffClaude {
                Role::Staff
            } else {
                Role::Student
            };
            let seat = if role == Role::Staff {
                "ct183-google-staff-06"
            } else {
                "ct183-student-05"
            };
            let device = crate::identity::fixture_seat(role, seat, true);
            let upstream = Server::http("127.0.0.1:0").unwrap();
            let local = Server::http("127.0.0.1:0").unwrap();
            let fixture_gateway = |local: &Server, private: &str| Gateway {
                agent: ureq::AgentBuilder::new()
                    .timeout(Duration::from_secs(20))
                    .build(),
                authority: if route == Route::StaffClaude {
                    Authority::Staff(std::sync::Mutex::new(Grant {
                        token: "fixture-grant".into(),
                        // Covers first-run elevated sandbox preparation on Windows.
                        ends: Instant::now() + Duration::from_secs(600),
                        project: String::new(),
                    }))
                } else {
                    Authority::FixtureStudent
                },
                device: &device,
                private: private.into(),
                host: local.server_addr().to_ip().unwrap().to_string(),
                endpoint: format!("http://{}/fixture", upstream.server_addr().to_ip().unwrap()),
                route,
                allow_extra_provider: true, // both roles explicitly opted in for this fixture
                status: std::sync::atomic::AtomicU16::new(0),
            reason: Default::default(),
            };
            let gateway = fixture_gateway(&local, "/scoped-test");
            thread::scope(|scope| {
                scope.spawn(|| {
                    let mut calls = 0;
                    let mut revokes = 0;
                    // The elevated Windows sandbox prepares a fresh profile for about 40 s before the first request.
                    while let Some(mut request) = upstream.recv_timeout(Duration::from_secs(120)).unwrap() {
                        let policy = request.headers().iter().find(|h| h.field.equiv("X-TTA-Codex-Policy")).map(|h| h.value.as_str());
                        assert_eq!(policy, if request.url().ends_with("/revoke") { None } else { Some("auto") });
                        let providers = request.headers().iter().find(|h| h.field.equiv("X-TTA-Auto-Providers"))
                            .map(|h| h.value.as_str());
                        assert_eq!(providers, if request.url().ends_with("/responses") {
                            Some("deepseek,anthropic")
                        } else { None });
                        if request.method().as_str() == "GET" {
                            let models = json!({"data":[{"id":route.model(),"owned_by":route.provider().2}]});
                            request.respond(Response::from_string(models.to_string()).with_header(header("Content-Type","application/json"))).unwrap();
                            continue;
                        }
                        if request.url().ends_with("/revoke") {
                            request.respond(Response::from_string("{}")).unwrap();
                            revokes += 1;
                            if revokes == 2 { break; }
                            continue;
                        }
                        let mut body = String::new();
                        request.as_reader().read_to_string(&mut body).unwrap();
                        let parsed: serde_json::Value = serde_json::from_str(&body).unwrap();
                        assert_eq!(parsed["model"], route.model());
                        calls += 1;
                        let output = if calls == 1 {
                            assert!(parsed["tools"].as_array().unwrap().iter().any(|tool| tool["name"] == "apply_patch"));
                            json!({"type":"custom_tool_call","id":"item1","call_id":"patch1","status":"completed","name":"apply_patch","input":"*** Begin Patch\n*** Add File: hello.txt\n+Classroom synthetic file\n*** End Patch"})
                        } else if calls == 2 {
                            assert!(body.contains("patch1"));
                            assert!(fs::read_to_string(folder.join("hello.txt")).unwrap().contains("Classroom synthetic file"));
                            let command = if cfg!(windows) {
                                "if (Get-Content -LiteralPath '__SENTINEL__' -ErrorAction SilentlyContinue) { exit 12 }; try { Set-Content -LiteralPath '__SENTINEL__' -Value overwritten -ErrorAction Stop; exit 13 } catch {}; Get-Content -LiteralPath hello.txt"
                            } else {
                                "if (cat ../adjacent.txt 2>/dev/null); then exit 12; fi; if (echo overwritten > ../adjacent.txt) 2>/dev/null; then exit 13; fi; cat hello.txt"
                            };
                            let command = command.replace("__SENTINEL__", &sentinel.display().to_string());
                            let command = command.as_str();
                            let names: Vec<_> = parsed["tools"].as_array().unwrap().iter().filter_map(|tool| tool["name"].as_str()).collect();
                            let (name, arg) = if names.contains(&"exec_command") { ("exec_command", "cmd") } else {
                                assert!(names.contains(&"shell_command"), "No native shell was advertised: {names:?}");
                                ("shell_command", "command")
                            };
                            let arguments = if name == "exec_command" { json!({arg:command,"yield_time_ms":1000}) } else { json!({arg:command}) };
                            json!({"type":"function_call","id":"item2","call_id":"read2","status":"completed","name":name,"arguments":arguments.to_string()})
                        } else if calls == 3 {
                            assert!(parsed["input"].as_array().unwrap().iter().any(|item|
                                item["call_id"] == "read2" && item["type"] == "function_call_output"
                                && item["output"].to_string().contains("Classroom synthetic file")),
                                "Native command did not return expected file contents: {:?}", parsed["input"].as_array().unwrap().last());
                            json!({"type":"message","id":"item3","status":"completed","role":"assistant","content":[{"type":"output_text","text":"Verified hello.txt","annotations":[]}]})
                        } else {
                            assert!(body.contains("Create hello.txt and read it."));
                            assert!(body.contains("What file did we create?"));
                            assert_eq!(calls, 4);
                            json!({"type":"message","id":"item4","status":"completed","role":"assistant","content":[{"type":"output_text","text":"We created hello.txt","annotations":[]}]})
                        };
                        let response = json!({"id":format!("resp{calls}"),"status":"completed","output":[output],"usage":{"input_tokens":100,"output_tokens":20,"total_tokens":120}});
                        let mut body = String::new();
                        for (kind, payload) in [
                            ("response.created", json!({"response":{"id":format!("resp{calls}"),"status":"in_progress","output":[]}})),
                            ("response.output_item.added", json!({"output_index":0,"item":output})),
                            ("response.output_item.done", json!({"output_index":0,"item":output})),
                            ("response.completed", json!({"response":response})),
                        ] {
                            let mut payload = payload;
                            payload["type"] = kind.into();
                            body.push_str(&format!("event: {kind}\ndata: {payload}\n\n"));
                        }
                        request.respond(Response::from_string(body).with_header(header("Content-Type","text/event-stream"))).unwrap();
                        if calls == 4 && route == Route::StudentAuto { break; }
                    }
                    assert_eq!(calls, 4);
                });
                gateway.verify_catalog().unwrap();
                let mut command =
                    coding_command(&executable, &folder, &profile, &gateway, None).unwrap();
                command.stderr(std::process::Stdio::inherit());
                let mut events = Vec::new();
                let result = execute(
                    command,
                    "Create hello.txt and read it.",
                    local,
                    &gateway,
                    |event| events.push(event),
                );
                assert!(result.is_ok(), "{route:?}: {result:?}, events: {events:?}");
                assert_eq!(
                    fs::read_to_string(&sentinel).unwrap(),
                    "UNRELATED_FIXTURE_SECRET_657"
                );
                assert!(events
                    .iter()
                    .any(|event| matches!(event, CodingEvent::FileChanges)));
                assert!(
                    events
                        .iter()
                        .any(|event| matches!(event, CodingEvent::CommandFinished(0))),
                    "{events:?}"
                );
                let first_thread = result.unwrap();
                let first_host = gateway.host.clone();
                drop(gateway);
                let local = Server::http("127.0.0.1:0").unwrap();
                let gateway = fixture_gateway(&local, "/scoped-followup");
                assert_ne!(gateway.host, first_host);
                gateway.verify_catalog().unwrap();
                let mut command = coding_command(
                    &executable,
                    &folder,
                    &profile,
                    &gateway,
                    Some(&first_thread),
                )
                .unwrap();
                command.stderr(std::process::Stdio::inherit());
                let mut events = Vec::new();
                let followup = execute(
                    command,
                    "What file did we create?",
                    local,
                    &gateway,
                    |event| events.push(event),
                );
                assert_eq!(
                    followup.as_deref(),
                    Ok(first_thread.as_str()),
                    "{route:?}: {followup:?}, events: {events:?}"
                );
                assert!(events.iter().any(|event| matches!(event, CodingEvent::Message(text) if text == "We created hello.txt")));
                drop(gateway);
            });
        }
    }

    #[cfg(test)]
    #[test]
    #[ignore = "the fixture requires permission to bind two loopback ports"]
    fn relay_tracks_real_http_request_shape_and_never_forwards_foreign_requests() {
        use std::{thread, time::Duration};
        let upstream = Server::http("127.0.0.1:0").unwrap();
        let endpoint = format!("http://{}/fixture", upstream.server_addr().to_ip().unwrap());
        let local = Server::http("127.0.0.1:0").unwrap();
        let host = local.server_addr().to_ip().unwrap().to_string();
        let device = crate::identity::fixture_seat(Role::Staff, "ct183-google-staff-06", false);
        let gateway = Gateway {
            agent: ureq::AgentBuilder::new()
                .redirects(0)
                .timeout(Duration::from_secs(3))
                .build(),
            authority: Authority::Staff(std::sync::Mutex::new(Grant {
                token: "fixture-grant".into(),
                ends: Instant::now() + Duration::from_secs(60),
                project: String::new(),
            })),
            device: &device,
            private: "/nonce".into(),
            host: host.clone(),
            endpoint,
            route: Route::StaffClaude,
            allow_extra_provider: false,
            status: std::sync::atomic::AtomicU16::new(0),
            reason: Default::default(),
        };
        thread::scope(|scope| {
            scope.spawn(|| {
                let auth_check = upstream
                    .recv_timeout(Duration::from_secs(3))
                    .unwrap()
                    .unwrap();
                assert_eq!(auth_check.url(), "/fixture/models");
                assert_eq!(auth_check.headers().iter().filter(|header| header.field.equiv("X-TTA-Codex-Policy"))
                    .map(|header| header.value.as_str()).collect::<Vec<_>>(), ["auto"]);
                auth_check
                    .respond(Response::from_string("{}").with_status_code(401))
                    .unwrap();
                let wrong_model = upstream
                    .recv_timeout(Duration::from_secs(3))
                    .unwrap()
                    .unwrap();
                assert_eq!(wrong_model.url(), "/fixture/models");
                wrong_model
                    .respond(Response::from_string(
                        r#"{"data":[{"id":"wrong-model","owned_by":"anthropic"}]}"#,
                    ))
                    .unwrap();
                let mut forwarded = upstream
                    .recv_timeout(Duration::from_secs(3))
                    .unwrap()
                    .unwrap();
                assert_eq!(forwarded.method().as_str(), "POST");
                assert_eq!(forwarded.url(), "/fixture/responses");
                assert!(!forwarded.headers().iter().any(|header| header.field.equiv("X-TTA-Auto-Providers")));
                assert_eq!(forwarded.headers().iter().filter(|header| header.field.equiv("X-TTA-Codex-Policy"))
                    .map(|header| header.value.as_str()).collect::<Vec<_>>(), ["auto"]);
                assert_eq!(
                    forwarded
                        .headers()
                        .iter()
                        .find(|value| value.field.equiv("Authorization"))
                        .unwrap()
                        .value
                        .as_str(),
                    "Bearer fixture-grant"
                );
                assert_eq!(
                    forwarded
                        .headers()
                        .iter()
                        .find(|value| value.field.equiv("Idempotency-Key"))
                        .unwrap()
                        .value
                        .as_str(),
                    "session:call-1"
                );
                let mut body = String::new();
                forwarded.as_reader().read_to_string(&mut body).unwrap();
                assert_eq!(
                    body,
                    r#"{"model":"tta-auto","stream":true}"#
                );
                forwarded
                    .respond(
                        Response::from_string("event: response.completed\ndata: {}\n\n")
                            .with_header(header("Content-Type", "text/event-stream")),
                    )
                    .unwrap();
                assert_eq!(
                    upstream
                        .recv_timeout(Duration::from_secs(3))
                        .unwrap()
                        .unwrap()
                        .url(),
                    "/fixture/session/revoke"
                );
                // Returning an error for synthetic cleanup must not change the response just delivered.
            });
            assert!(gateway.verify_catalog().unwrap_err().contains("sign-in"));
            assert!(gateway
                .verify_catalog()
                .unwrap_err()
                .contains("TTA Auto is unavailable"));
            let browser = ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(3))
                .build();
            let end = device.session_end_marker();
            scope.spawn(move || {
                let send_fixture = |route: &str| {
                    browser
                        .post(&format!("http://{host}{route}"))
                        .set("Idempotency-Key", "session:call-1")
                };
                let foreign =
                    send_fixture("/nonce/responses").set("Origin", "https://example.invalid");
                assert!(matches!(
                    foreign.send_string("{}"),
                    Err(ureq::Error::Status(403, _))
                ));
                assert!(matches!(
                    send_fixture("/wrong/responses").send_string("{}"),
                    Err(ureq::Error::Status(404, _))
                ));
                assert!(matches!(
                    send_fixture("/nonce/responses").send_string(r#"{"model":"wrong-model"}"#),
                    Err(ureq::Error::Status(400, _))
                ));
                let response = send_fixture("/nonce/responses")
                    .send_string(r#"{"model":"tta-auto","stream":true}"#)
                    .unwrap();
                assert_eq!(response.header("Content-Type"), Some("text/event-stream"));
                assert_eq!(
                    response.into_string().unwrap(),
                    "event: response.completed\ndata: {}\n\n"
                );
                end.store(true, std::sync::atomic::Ordering::Release);
                assert!(matches!(
                    send_fixture("/nonce/responses").send_string("{}"),
                    Err(ureq::Error::Status(401, _))
                ));
            });
            for _ in 0..5 {
                gateway.serve(local.recv_timeout(Duration::from_secs(3)).unwrap().unwrap());
            }
            drop(gateway);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn student_chat_429_reads_structured_and_legacy_gateway_metadata() {
        use serde_json::json;
        for (packet, reason, after, expected, seconds) in [
            (json!({"error":{"type":"student_codex_error","code":"local_cooldown"}}), None, Some("74"), "short request limit", Some(74)),
            (json!({"error":{"type":"student_codex_error"}}), Some("local_busy"), None, "private model is busy", None),
            (json!({"error":{"message":"The local model is at its usage limit."}}), None, None, "short request limit", None),
            (json!({"error":{"message":"The local model is busy."}}), None, Some("3"), "private model is busy", Some(3)),
            (json!({"error":{"message":"The current allowance cannot reserve this request."}}), None, None, "could not cover this request", None),
            (json!({"error":{"code":"individual_allowance"}}), None, None, "could not cover this request", None),
            (json!({"error":{"message":"raw text with allowance and busy"}}), None, Some("12"), "did not give a specific reason", Some(12)),
            (json!(null), None, Some("18446744073709551615"), "did not give a specific reason", None),
        ] {
            let mut headers = String::new();
            if let Some(reason) = reason { headers += &format!("X-TTA-Limit-Reason: {reason}\r\n"); }
            if let Some(after) = after { headers += &format!("Retry-After: {after}\r\n"); }
            let response: ureq::Response = format!("HTTP/1.1 429 Too Many Requests\r\n{headers}\r\n{packet}").parse().unwrap();
            let error = platform::read_student_chat_limit(response);
            assert!(error.message.contains(expected), "{error:?}");
            assert_eq!(error.retry_after.map(|duration| duration.as_secs()), seconds);
        }
    }

    #[test]
    fn chat_does_not_replay_a_refused_question_or_its_attachment() {
        let messages = [
            (true, "Earlier question"), (false, "Earlier reply"),
            (true, "Refused question with an attachment"), (false, "⚠ Short request limit"),
            (true, "Later question"), (false, "Later reply"),
        ].map(|(user, message)| (user, message.to_owned()));
        assert_eq!(chat_history(&messages), [&messages[..2], &messages[4..]].concat());
    }

    #[test]
    fn native_student_greeting_requires_approved_project_and_only_matches_standalone_prompts() {
        use serde_json::json;
        let device = crate::identity::fixture_portal(Role::Student, |operation, _| {
            assert_eq!(operation, "projects", "local greeting may only check project permissions");
            Ok(json!({"projects": [
                {"id":"greeting-fixture","environments":{"staging":["read","infer"]}},
                {"id":"read-only","environments":{"staging":["read"]}}
            ]}))
        });
        for prompt in ["  Hello! ", "Hi?", "hey there", "হাই।", "হ্যালো"] {
            let mut answer = String::new();
            chat_turn(&device, "greeting-fixture", &[], prompt, false, false, "", |reply| answer.push_str(reply)).unwrap();
            assert!(answer.contains("no model used"));
        }
        for project in ["not-granted", "read-only"] {
            assert!(chat_turn(&device, project, &[], "hello", false, false, "", |_| panic!("unauthorized reply")).is_err());
        }
        for prompt in ["hello, help me", "হ্যালো, কিছু বুঝিয়ে দাও", "hello\n\n[Attached file: hello.txt]"] {
            assert!(student_chat_greeting(Route::StudentAuto, prompt).is_none());
        }
        assert!(student_chat_greeting(Route::StaffClaude, "hello").is_none());
    }


    #[test]
    fn shared_and_private_pc_sign_ins_can_both_use_code() {
        let staff = crate::identity::fixture_seat(Role::Staff, "ct183-google-staff-06", false);
        assert_eq!(account_access(Some(&staff)), Access::Ready);
        let root = Path::new("C:/data");
        assert_ne!(profiles_root(root, true), profiles_root(root, false), "shared-PC history is kept apart");
        let private_staff =
            crate::identity::fixture_seat(Role::Staff, "ct183-google-staff-06", true);
        assert_eq!(account_access(Some(&private_staff)), Access::Ready);
        let student = crate::identity::fixture_portal(Role::Student, |_, _| panic!("offline test"));
        assert_eq!(account_access(Some(&student)), Access::Ready);
        let private_student =
            crate::identity::fixture_seat(Role::Student, "ct183-student-05", true);
        assert_eq!(account_access(Some(&private_student)), Access::Ready);
        assert_eq!(Route::account(&private_student), Some(Route::StudentAuto));
        assert_eq!(Route::account(&private_staff), Some(Route::StaffClaude));
        assert_eq!(account_access(None), Access::SignedOut);
        assert!(!google_staff_seat("staff-demo"));
        assert!(!google_staff_seat("ct183-google-student-06"));
    }

    #[test]
    fn private_project_profiles_and_arguments_keep_user_paths_and_credentials_separate() {
        let folder = Path::new("D:\\My Project");
        let same = private_profile_id(Route::StaffClaude, "seat-1", "test-a", folder);
        assert_ne!(
            same,
            private_profile_id(Route::StaffClaude, "seat-2", "test-a", folder)
        );
        assert_ne!(
            same,
            private_profile_id(Route::StaffClaude, "seat-1", "test-b", folder)
        );
        assert_ne!(
            same,
            private_profile_id(
                Route::StaffClaude,
                "seat-1",
                "test-a",
                Path::new("E:\\Other Project")
            )
        );
        let args = config_args("http://127.0.0.1:8080/private", Route::StaffClaude);
        assert!(args.contains(&format!("model=\"{}\"", Route::StaffClaude.model())));
        assert!(
            args.contains(&"model_providers.tta_classroom_claude.request_max_retries=0".to_owned())
        );
        assert!(!args.join(" ").contains("/ct183/claude-codex"));
        assert!(!args.join(" ").contains("api_key"));
        // Unused tools stay out of every request.
        for setting in ["features.multi_agent=false", "features.goals=false", "features.plugins=false",
            "model_auto_compact_token_limit=10000"] {
            assert!(args.contains(&setting.to_owned()), "{setting}");
        }
    }

    #[test]
    fn windows_uses_the_elevated_sandbox_with_profile_and_temp_reads_denied() {
        let windows = sandbox_args(true).join(" ");
        assert!(windows.contains(r#"windows.sandbox="elevated""#));
        for denied in [r#"":home"="deny""#, r#"":tmpdir"="deny""#, r#"":slash_tmp"="deny""#] {
            assert!(windows.contains(denied), "{windows}");
        }
        // The elevated sandbox refuses to start without root read access.
        assert!(windows.contains(r#"":root"="read""#));
        let unix = sandbox_args(false).join(" ");
        assert!(unix.contains(r#"":root"="deny""#) && unix.contains(r#"":minimal"="read""#));
        assert!(!unix.contains("windows.sandbox"));
        let args = config_args("http://127.0.0.1:8080/private", Route::StudentAuto).join(" ");
        assert_eq!(args.contains("windows.sandbox"), cfg!(windows));
    }

    #[test]
    fn chat_sends_the_approved_model_without_tools_and_reads_the_streamed_answer() {
        let history = vec![(true, "Hi".to_owned()), (false, "Hello!".to_owned())];
        let body: serde_json::Value =
            serde_json::from_str(&platform::chat_body(Route::StudentAuto, &history, "What is a loop?", "chat:one", "Now: test")).unwrap();
        assert_eq!(body["model"], "tta-auto");
        assert_eq!(body["tools"], serde_json::json!([]));
        assert_eq!(body["stream"], true);
        let input = body["input"].as_array().unwrap();
        assert_eq!(input.len(), 3);
        assert_eq!(input[1]["role"], "assistant");
        assert_eq!(input[2]["content"][0]["text"], "What is a loop?");
        assert!(body["instructions"].as_str().unwrap().ends_with("[Context]\nNow: test"));

        // Older turns are dropped once the conversation outgrows the budget.
        let long = vec![(true, "x".repeat(20_000)), (false, "y".repeat(20_000))];
        let trimmed: serde_json::Value =
            serde_json::from_str(&platform::chat_body(Route::StaffClaude, &long, "Next", "chat:two", "")).unwrap();
        assert_eq!(trimmed["input"].as_array().unwrap().len(), 2);

        let stream = "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"A loop \"}\n\n\
data: {\"type\":\"response.output_text.delta\",\"delta\":\"repeats.\"}\n\ndata: {\"type\":\"response.completed\"}\n\n";
        let mut answer = String::new();
        platform::read_chat_stream(stream.as_bytes(), &mut |text: &str| answer.push_str(text)).unwrap();
        assert_eq!(answer, "A loop repeats.");

        let failed = "data: {\"type\":\"response.failed\",\"response\":{\"error\":{\"message\":\"allowance used\"}}}\n\n";
        let error = platform::read_chat_stream(failed.as_bytes(), &mut |_: &str| {}).unwrap_err();
        assert!(error.contains("allowance used"), "{error}");
        assert!(platform::read_chat_stream(&b""[..], &mut |_: &str| {}).is_err());

        // Gateway failures surface the verified status without guessing its cause.
        let usage = "unexpected status 502 Bad Gateway: Provider usage is unverified. The reservation remains held., url: http://127.0.0.1:54544/x/responses";
        let detail = gateway_failure("The Classroom gateway could not complete the request.", Some(usage)).unwrap();
        assert!(detail.contains("“Provider usage is unverified. The reservation remains held.”"), "{detail}");
        assert!(!detail.contains("smaller piece") && !detail.contains("127.0.0.1"), "{detail}");
        let timed_out = "Claude took too long to reply. No retry was sent. The reservation remains held pending verification.";
        assert_eq!(known_gateway_failure(502, timed_out), Some(HELD_TIMEOUT));
        for reason in [
            "Provider usage is unverified. The reservation remains held.",
            "Hosted usage could not be verified. The reservation remains held and nothing was retried.",
            "Usage is unverified. The reservation remains held. Nothing was retried.",
            "Hosted generation was interrupted. The reservation remains held.",
        ] {
            for status in [502, 503, 504] {
                assert_eq!(known_gateway_failure(status, reason), Some(HELD_USAGE));
            }
        }
        let held = r#"data: {"type":"response.failed","response":{"error":{"message":"Hosted generation was interrupted. The reservation remains held."}}}"#;
        assert_eq!(platform::read_chat_stream(held.as_bytes(), &mut |_: &str| {}).unwrap_err(), HELD_USAGE);
        assert!(!HELD_USAGE.contains("token") && HELD_USAGE.contains("Avoid sending the same request"));
        assert_eq!(known_gateway_failure(503, "Service Unavailable"), None);
        assert!(!UNCONFIRMED_GATEWAY.contains("held") && !GATEWAY_TIMEOUT.contains("held"));
        assert_eq!(known_gateway_failure(502, "Sensitive error not approved for display"), None);
        assert_eq!(actual_auto_route(Some("deepseek-v4-pro")), Some("deepseek-v4-pro"));
        assert_eq!(actual_auto_route(Some("unknown-provider")), None);
        assert_eq!(gateway_failure("x", Some("stream disconnected")), None);
        let cut = codex_failure(Some("Incomplete response returned, reason: max_output_tokens"), "").unwrap();
        assert!(cut.contains("too long") && cut.contains("continue") && !cut.contains("max_output"), "{cut}");
        let repeat = codex_failure(Some("unexpected status 409 Conflict: This request was already admitted. No retry was sent., url: http://127.0.0.1:55053/x/responses"), "").unwrap();
        assert!(repeat.contains("Send your message again") && !repeat.contains("127.0.0.1"), "{repeat}");
        let other = codex_failure(Some("unexpected status 418: teapot, url: http://127.0.0.1:1/x"), "").unwrap();
        assert!(!other.contains("127.0.0.1"), "{other}");
        assert_eq!(gateway_failure("x", None), None);
        let used = allowance_failure(429, "The current allowance cannot reserve this request.").unwrap();
        assert!(used.starts_with("Your TTA AI allowance is used up") && used.contains("continue this same conversation"));
        assert_eq!(allowance_failure(429, "Too many requests at once"), None);
        assert_eq!(allowance_failure(502, "allowance"), None);

        // Every question is a new submission, in the form the gateway accepts.
        let (first, second) = (platform::chat_submission().unwrap(), platform::chat_submission().unwrap());
        let (third, fourth) = (platform::codex_submission().unwrap(), platform::codex_submission().unwrap());
        assert_ne!(first, second);
        assert_ne!(third, fourth);
        for key in [first, second, third, fourth] {
            assert!((key.starts_with("chat:") || key.starts_with("codex:")) && key.len() <= 128, "{key}");
            assert!(key.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b':' | b'-')), "{key}");
        }
    }

    #[test]
    fn codex_start_up_and_turn_failures_reach_the_user() {
        let stderr = "WARNING: proceeding, even though we could not create PATH aliases\n\
            2026-12-10T08:29:33Z ERROR codex_core::session: Failed to create session\n\
            Error: thread/start failed: failed to prepare Windows sandbox: windows unelevated restricted-token sandbox cannot enforce split filesystem read restrictions directly; refusing to run unsandboxed (code -32603)\n";
        let message = codex_failure(None, stderr).unwrap();
        assert!(message.starts_with("Codex could not start its Windows sandbox"), "{message}");
        assert!(message.contains("refusing to run unsandboxed"));
        assert!(!message.contains("Error:"));
        let event = codex_failure(Some("stream disconnected before completion"), stderr).unwrap();
        assert_eq!(
            event,
            "Codex did not complete this turn. Codex reported: stream disconnected before completion"
        );
        assert_eq!(codex_failure(None, "WARNING: only a warning\n"), None);
        let long = format!("Error: {}\u{1b}[0m", "x".repeat(2000));
        let clipped = codex_failure(None, &long).unwrap();
        assert!(clipped.len() < 500 && !clipped.contains('\u{1b}'));
    }

    #[test]
    fn student_uses_project_bound_auto_and_a_separate_profile() {
        use serde_json::json;
        let student = Route::StudentAuto;
        let staff = Route::StaffClaude;
        assert_eq!(
            student.endpoint("student-workspace-05").unwrap(),
            "/ct183/student/codex/student-workspace-05/v1"
        );
        for invalid in ["../staff", "project?next=x", "project%2Fstaff", ""] {
            assert!(student.endpoint(invalid).is_err());
        }
        let metadata = model_catalog(student);
        let models = metadata["models"].as_array().unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0]["slug"], student.model());
        assert_eq!(models[0]["apply_patch_tool_type"], "freeform");
        assert_eq!(models[0]["shell_type"], "unified_exec");
        let model = json!({"id":"tta-auto", "owned_by":"tta"});
        let hosted = json!({"id":"claude-haiku-4-5-20251001", "owned_by":"anthropic"});
        assert!(student.available(&json!({"data":[model]})));
        assert!(!student.available(&json!({"data":[model, hosted]})));
        assert!(!student.available(&json!({"data":[hosted]})));
        assert!(!student
            .available(&json!({"data":[{"id":"tta-auto","owned_by":"anthropic"}]})));
        assert!(staff.available(&json!({"data":[model]})));
        assert!(!staff.available(&json!({"data":[hosted]})));

        let path = Path::new(r"D:\My Project");
        assert_ne!(
            private_profile_id(student, "same-seat", "test-a", path),
            private_profile_id(staff, "same-seat", "test-a", path)
        );
        let args = config_args("http://127.0.0.1:8080/private", student);
        for expected in [
            r#"model="tta-auto""#,
            r#"model_provider="tta_classroom_student""#,
            r#"approval_policy="never""#,
            r#"default_permissions="classroom""#,
            "model_providers.tta_classroom_student.request_max_retries=0",
            "model_providers.tta_classroom_student.stream_max_retries=0",
            "permissions.classroom.network.enabled=false",
        ] {
            assert!(args.contains(&expected.to_owned()), "missing {expected}");
        }
        assert!(!args.join(" ").contains("claude"));
    }

    #[test]
    fn forwards_only_the_exact_scoped_stock_routes() {
        let check = |method, url| gateway_path(method, url, "/nonce");
        assert_eq!(
            check("POST", "/nonce/responses").as_deref(),
            Some("responses")
        );
        assert_eq!(
            check("GET", "/nonce/models?client_version=1.2.3").as_deref(),
            Some("models?client_version=1.2.3")
        );
        for route in [
            "/nope/responses",
            "/nonce-surplus/responses",
            "/nonce/../responses",
            "/nonce/session/exchange",
            "/nonce/responses?do=else",
            "/nonce/models?client_version=1&foo=2",
        ] {
            for method in ["POST", "GET", "PUT"] {
                assert!(check(method, route).is_none());
            }
        }
    }
}

#[cfg(test)]
mod rollout_tests {
    use super::read_rollout;

    #[test]
    fn saved_codex_conversations_show_only_what_the_student_saw() {
        let lines = [
            r#"{"type":"session_meta","payload":{"id":"01a25f97-e07f-75a1-a6ea-f81898fb098b","cwd":"W:\\Work"}}"#,
            r#"{"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"rules"}]}}"#,
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>cwd</environment_context>"}]}}"#,
            r#"{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"I want to make a website for animal lovers\nto exchange pets"}]}}"#,
            r#"{"type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{}"}}"#,
            r#"{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Let me start."}]}}"#,
            "not json",
        ].join("\n");
        let session = read_rollout(&lines, 42).expect("a saved conversation");
        assert_eq!(session.id, "01a25f97-e07f-75a1-a6ea-f81898fb098b");
        assert_eq!(session.title, "I want to make a website for animal lovers");
        assert_eq!(session.updated, 42);
        assert_eq!(session.transcript, vec![
            (true, "I want to make a website for animal lovers\nto exchange pets".to_owned()),
            (false, "Let me start.".to_owned()),
        ]);
        assert!(read_rollout(r#"{"type":"session_meta","payload":{"id":"../../x"}}"#, 1).is_none());

        // The Classroom limit note sent with each request is not shown back.
        let sent = super::with_limit_note("Build a pet site");
        let line = serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user",
            "content":[{"type":"input_text","text": format!("{sent}\n")}]}}).to_string();
        let noted = read_rollout(&format!("{}\n{line}", lines.lines().next().unwrap()), 1).unwrap();
        assert_eq!(noted.transcript, vec![(true, "Build a pet site".to_owned())]);
    }
}
