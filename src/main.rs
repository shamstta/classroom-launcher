#![recursion_limit = "256"]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app_icons;
mod browser_check;
mod checkout;
mod coding;
mod components;
mod device;
mod history;
mod diagnostics;
mod feedback;
#[cfg(any(target_os = "windows", target_os = "macos"))]
mod self_test;
mod web_pages;
mod identity;
mod library;
mod next_build;
mod personal_library;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod onboarding_ui;
mod own_keys;
mod projects;
mod chat_context;
mod changes;
mod update_check;
#[cfg(target_os = "windows")]
mod self_install;
mod stock_codex;
#[cfg(target_os = "macos")]
mod mac_ui;
#[cfg(target_os = "macos")]
mod mac_keychain;
#[cfg(target_os = "windows")]
mod windows_ui;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const CHANGELOG: &str = "Staff and students can install the Codex CLI and code from Classroom in an approved local project folder. Existing workspace permissions and model limits apply.";

fn main() {
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    if std::env::args_os().any(|arg| arg == "--fetch-reports") {
        let code = match feedback::fetch_reports() {
            Ok(_) => 0,
            Err(error) => { diagnostics::log(&format!("fetch-reports: {error}")); 1 }
        };
        std::process::exit(code);
    }
    // The checks below sign in with this PC's saved sign-in, and renewing it ends the copy an
    // open portal is using. So they never run while the portal is open.
    #[cfg(windows)]
    if std::env::args_os().any(|arg| ["--list-models", "--try-model", "--check-reply-limit", "--self-test", "--self-test-full"].iter().any(|flag| arg == *flag))
        && portal_is_open() {
        diagnostics::log("Command-line check skipped: the portal is open and uses the same sign-in. Close it first.");
        eprintln!("Close the TTA AI Portal first: this check uses the same sign-in.");
        std::process::exit(3);
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    if std::env::args_os().any(|arg| arg == "--list-models") {
        std::process::exit(self_test::list_models());
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    if let Some(alias) = std::env::args().skip_while(|arg| arg != "--try-model").nth(1) {
        std::process::exit(self_test::try_model(&alias));
    }
    if std::env::args_os().any(|arg| arg == "--check-reply-limit") {
        std::process::exit(self_test::check_reply_limit());
    }
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    if let Some(arg) = std::env::args_os().find(|arg| arg == "--self-test" || arg == "--self-test-full") {
        std::process::exit(self_test::run_from_command_line(arg == "--self-test-full"));
    }
    #[cfg(target_os = "windows")]
    if std::env::args_os().any(|arg| arg == "--uninstall") {
        self_install::uninstall();
        return;
    }
    #[cfg(target_os = "windows")]
    if self_install::offer_install() {
        return;
    }
    #[cfg(target_os = "windows")]
    let result = windows_ui::run();
    #[cfg(target_os = "macos")]
    let result = mac_ui::run();
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let result: Result<(), String> = Err("Use a supported native Windows or macOS build.".into());

    if let Err(message) = result {
        #[cfg(not(target_os = "windows"))]
        eprintln!("{message}");
        #[cfg(target_os = "windows")]
        let _ = message;
        std::process::exit(1);
    }
}

/// True when another copy of the portal (installed or a test build) is running.
#[cfg(windows)]
fn portal_is_open() -> bool {
    use std::os::windows::process::CommandExt;
    let me = std::process::id();
    ["TTA AI Portal.exe", "tta-classroom.exe"].iter().any(|name| {
        std::process::Command::new("tasklist")
            .args(["/FI", &format!("IMAGENAME eq {name}"), "/FO", "CSV", "/NH"])
            .creation_flags(0x0800_0000)
            .output()
            .map(|out| String::from_utf8_lossy(&out.stdout).lines()
                .filter_map(|line| line.split(',').nth(1))
                .filter_map(|pid| pid.trim_matches('"').parse::<u32>().ok())
                .any(|pid| pid != me))
            .unwrap_or(false)
    })
}
