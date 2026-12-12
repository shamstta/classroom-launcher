//! Self-test: runs Chat and Code end to end against the real TTA gateway, checks
//! the files Codex writes, and saves a report with the matching diagnostics log.
//!
//! Started either from the portal (More options → Run self-test, using the open
//! sign-in) or as `TTA AI Portal.exe --self-test` while the portal is closed.
//! Files are written only inside `portal-selftest` in the project folder.

use crate::identity::{NativeDevice, Role};
use std::path::{Path, PathBuf};
use std::time::Instant;

const TEST_DIR: &str = "portal-selftest";
const MARKER: &str = ".portal-selftest";

pub(crate) struct Check {
    pub name: &'static str,
    pub passed: bool,
    pub seconds: f32,
    pub detail: String,
}

pub(crate) struct Report {
    pub checks: Vec<Check>,
    pub path: Option<PathBuf>,
}

impl Report {
    pub(crate) fn passed(&self) -> usize {
        self.checks.iter().filter(|check| check.passed).count()
    }
    pub(crate) fn summary(&self) -> String {
        format!("Self-test: {} of {} checks passed.", self.passed(), self.checks.len())
    }
}

fn log_len() -> u64 {
    crate::diagnostics::folder()
        .and_then(|dir| std::fs::metadata(dir.join("portal-diagnostics.log")).ok())
        .map_or(0, |meta| meta.len())
}

fn log_since(offset: u64) -> String {
    let Some(dir) = crate::diagnostics::folder() else { return String::new() };
    let Ok(bytes) = std::fs::read(dir.join("portal-diagnostics.log")) else { return String::new() };
    let start = usize::try_from(offset).unwrap_or(0).min(bytes.len());
    String::from_utf8_lossy(&bytes[start..]).into_owned()
}

/// Prepares an empty `portal-selftest` folder. An existing folder is only
/// cleared if this self-test created it (it carries the marker file).
fn prepare(folder: &Path) -> Result<PathBuf, String> {
    let dir = folder.join(TEST_DIR);
    if dir.exists() {
        if !dir.join(MARKER).is_file() {
            return Err(format!("{} exists but was not made by the self-test; rename it and try again.", dir.display()));
        }
        std::fs::remove_dir_all(&dir).map_err(|error| format!("Could not clear {}: {error}", dir.display()))?;
    }
    std::fs::create_dir_all(&dir).map_err(|error| format!("Could not create {}: {error}", dir.display()))?;
    std::fs::write(dir.join(MARKER), "Made by the TTA AI Portal self-test. Safe to delete.\n")
        .map_err(|error| error.to_string())?;
    Ok(dir)
}

fn read(dir: &Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap_or_default()
}

/// Runs one Codex turn the same way the Code tab does and records what happened.
#[cfg(any(windows, target_os = "macos"))]
fn code_turn(device: &NativeDevice, project: &str, folder: &Path, prompt: &str, resume: Option<&str>)
    -> (Result<String, String>, String) {
    let mut events = Vec::new();
    let result = crate::stock_codex::run_turn(
        device, project, folder, prompt, resume, device.role() == Role::Staff, false,
        |event| events.push(match event {
            crate::stock_codex::CodingEvent::Message(text) => format!("assistant: {}", text.chars().take(300).collect::<String>()),
            crate::stock_codex::CodingEvent::CommandStarted => "command started".into(),
            crate::stock_codex::CodingEvent::CommandFinished(code) => format!("command finished ({code})"),
            crate::stock_codex::CodingEvent::FileChanges => "files changed".into(),
        }),
    );
    (result, events.join("\n"))
}

/// Picks the project and folder the Code tab would use.
fn project_and_folder(device: &NativeDevice) -> Result<(String, PathBuf), String> {
    let projects = crate::coding::projects(device)?;
    for project in &projects {
        if let Ok(Some(folder)) = crate::coding::remembered_folder(device, &project.id) {
            if folder.is_dir() {
                return Ok((project.id.clone(), folder));
            }
        }
    }
    Err(format!("No project has a remembered coding folder ({} projects). Open Code once and choose a folder.", projects.len()))
}

/// Runs the checks and writes the report. `progress` gets one line per step.
/// The quick run (Setup, Chat, one small Code file) uses about 3 gateway requests;
/// `full` adds the longer Code checks, about 20 requests in all.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn run(device: &NativeDevice, full: bool, mut progress: impl FnMut(&str)) -> Report {
    let started_log = log_len();
    let mut checks = Vec::new();
    let check = |name: &'static str, started: Instant, passed: bool, detail: String, checks: &mut Vec<Check>| {
        checks.push(Check { name, passed, seconds: started.elapsed().as_secs_f32(), detail });
    };
    crate::diagnostics::log(&format!("##### Self-test start ({}), portal {}", if full { "full" } else { "quick" }, crate::VERSION));

    // 1. Setup: account, project, folder, Codex.
    let at = Instant::now();
    progress("Checking sign-in, project and Codex…");
    let setup = project_and_folder(device);
    let codex = crate::components::codex_cli_available();
    let role = if device.role() == Role::Staff { "Staff" } else { "Student" };
    let (project, folder) = match &setup {
        Ok((project, folder)) => (project.clone(), folder.clone()),
        Err(_) => (String::new(), PathBuf::new()),
    };
    check("Setup", at, setup.is_ok() && codex && device.active(), format!(
        "role={role}, remembered={}, active={}, project={}, folder={}, codex installed={codex}{}",
        device.remembered(), device.active(), project, folder.display(),
        setup.as_ref().err().map(|error| format!("\nproblem: {error}")).unwrap_or_default()), &mut checks);

    // 2. Chat.
    let at_chat = Instant::now();
    progress("Testing Chat…");
    let mut answer = String::new();
    let chat = if project.is_empty() { Err("skipped: no project".into()) } else {
        crate::stock_codex::chat_turn(device, &project, &[], "Reply with exactly the word OK and nothing else.",
            device.role() == Role::Staff, false, &crate::chat_context::build(None, device.role() == Role::Staff, None), |text| answer.push_str(text))
    };
    check("Chat answers", at_chat, chat.is_ok() && answer.to_ascii_uppercase().contains("OK"),
        format!("result={:?}\nanswer={:?}", chat.as_ref().err(), answer.chars().take(200).collect::<String>()), &mut checks);

    let chat_allowance = chat.as_ref().err().is_some_and(|error| error.message.contains("allowance is used up"));
    if setup.is_ok() && codex && !chat_allowance {
        match prepare(&folder) {
            Err(error) => check("Prepare test folder", Instant::now(), false, error, &mut checks),
            Ok(dir) => {
                // 3. Small file.
                let at_small = Instant::now();
                progress("Testing Code: a small page…");
                let (small, events) = code_turn(device, &project, &folder,
                    "Create the file portal-selftest/hello.html: a valid HTML page whose title and heading are \
                     'Portal self test', with one short paragraph. Keep it under 15 lines. Do nothing else.", None);
                let hello = read(&dir, "hello.html");
                check("Code writes a small file", at_small, small.is_ok() && hello.contains("Portal self test"), format!(
                    "result={:?}\nhello.html: {} bytes\nevents:\n{events}", small.as_ref().err(), hello.len()), &mut checks);

                // A used-up allowance fails every later check too, so stop here.
                let allowance = small.as_ref().err().is_some_and(|error| error.contains("allowance is used up"));
                if full && !allowance {
                // 4. Continue the same conversation.
                let at_resume = Instant::now();
                progress("Testing Code: continuing the conversation…");
                let thread = small.as_ref().ok().cloned();
                let (resumed, events) = code_turn(device, &project, &folder,
                    "Add a footer containing the text 'Self test footer' to portal-selftest/hello.html. Do nothing else.",
                    thread.as_deref());
                let hello = read(&dir, "hello.html");
                check("Code continues a conversation", at_resume, thread.is_some() && resumed.is_ok() && hello.contains("Self test footer"),
                    format!("resumed thread={thread:?}\nresult={:?}\nevents:\n{events}", resumed.as_ref().err()), &mut checks);

                // 5. A file too big for one reply.
                let at_big = Instant::now();
                progress("Testing Code: a larger page…");
                let (big, events) = code_turn(device, &project, &folder,
                    "Create the file portal-selftest/pets.html: an HTML page with a <ul> listing 40 different pets, \
                     one <li> per pet with a name and the animal type (dog, cat or bird). Do nothing else.", None);
                let pets = read(&dir, "pets.html");
                let items = pets.matches("<li").count();
                // This checks multi-step writing under the gateway's reply limit; the model sometimes
                // miscounts a long list (35 for 40), which is a model slip, not a portal fault.
                check("Code writes a larger file", at_big, big.is_ok() && items >= 30, format!(
                    "result={:?}\npets.html: {} bytes, {items} list items\nevents:\n{events}",
                    big.as_ref().err(), pets.len()), &mut checks);

                // 6. The kind of request that failed for users: a small multi-file website.
                let at_site = Instant::now();
                progress("Testing Code: building a small website (a few minutes)…");
                let (site, events) = code_turn(device, &project, &folder,
                    "Build an animal exchange community website in the folder portal-selftest/site: \
                     index.html with a header, a section listing at least 6 pets available for exchange \
                     (dogs, cats and birds, each with a name and a short description), and a form to offer a pet \
                     (name, type, description, contact email); plus style.css that styles the page and is linked \
                     from index.html. Use only HTML and CSS.", None);
                let index = read(&dir, "site/index.html");
                let css = read(&dir, "site/style.css");
                let ok = site.is_ok() && index.contains("<form") && index.contains("style.css") && css.len() > 200
                    && index.len() > 1500;
                check("Code builds a small website", at_site, ok, format!(
                    "result={:?}\nsite/index.html: {} bytes, form={}, links css={}\nsite/style.css: {} bytes\nevents:\n{events}",
                    site.as_ref().err(), index.len(), index.contains("<form"), index.contains("style.css"), css.len()), &mut checks);
                }
            }
        }
    }

    crate::diagnostics::log(&format!("##### Self-test end: {} of {} passed", checks.iter().filter(|c| c.passed).count(), checks.len()));
    let mut report = Report { checks, path: None };
    report.path = write_report(&report, &log_since(started_log));
    progress(&report.summary());
    report
}

fn write_report(report: &Report, log: &str) -> Option<PathBuf> {
    let dir = crate::diagnostics::folder()?.join("self-test");
    std::fs::create_dir_all(&dir).ok()?;
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_secs());
    let mut text = format!("# TTA AI Portal self-test\n\nPortal {} · {}\n\n**{}**\n\n| Check | Result | Seconds |\n|---|---|---|\n",
        crate::VERSION, stamp, report.summary());
    for check in &report.checks {
        text.push_str(&format!("| {} | {} | {:.1} |\n", check.name, if check.passed { "PASS" } else { "FAIL" }, check.seconds));
    }
    for check in &report.checks {
        text.push_str(&format!("\n## {} — {}\n\n```\n{}\n```\n", check.name, if check.passed { "PASS" } else { "FAIL" }, check.detail));
    }
    text.push_str(&format!("\n## Diagnostics log during this run\n\n```\n{}\n```\n", crate::diagnostics::scrub(log)));
    let path = dir.join(format!("report-{stamp}.md"));
    std::fs::write(&path, &text).ok()?;
    let _ = std::fs::write(dir.join("latest.md"), &text);
    Some(path)
}

/// `--self-test`: restore the remembered sign-in, run, and exit with 0 only if all passed.
#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn run_from_command_line(full: bool) -> i32 {
    let status = |text: &str| crate::diagnostics::log(&format!("self-test: {text}"));
    let device = match crate::identity::restore() {
        Ok(Some(device)) => device,
        Ok(None) => { status("no remembered sign-in on this PC"); return 3; }
        Err(error) => { status(&format!("sign-in could not be restored: {error}")); return 3; }
    };
    let report = run(&device, full, status);
    if report.passed() == report.checks.len() { 0 } else { 1 }
}

/// Lists the OpenCode models the TTA server offers this account for each project
/// (read-only; no AI request). Writes diagnostics/models.txt.
pub(crate) fn list_models() -> i32 {
    let Ok(Some(device)) = crate::identity::restore() else { return 3; };
    let mut out = String::new();
    match crate::coding::projects(&device) {
        Err(error) => out.push_str(&format!("projects: {error}\n")),
        Ok(projects) => for project in projects {
            out.push_str(&format!("{}: {:?}\n", project.id, crate::coding::hosted_models(&device, &project.id)));
        },
    }
    match device.request("usage", None, None) {
        Ok(value) => out.push_str(&format!("usage: {value}\n")),
        Err(error) => out.push_str(&format!("usage: error {:?} {}\n", error.status, error.message)),
    }
    if let Some(folder) = crate::diagnostics::folder() { let _ = std::fs::write(folder.join("models.txt"), &out); }
    0
}

/// "--try-model <alias>": one tiny request through the TTA "inference" route that OpenCode
/// uses, to see whether a model (such as astra-6.2) answers on this account's allowance.
/// Writes diagnostics/try-model.txt with the reply, the provider, model and cost the server reports.
pub(crate) fn try_model(alias: &str) -> i32 {
    let Ok(Some(device)) = crate::identity::restore() else { return 3; };
    let Ok((project, _)) = project_and_folder(&device) else { return 3; };
    let started = Instant::now();
    let payload = serde_json::json!({"project": project, "environment": "staging", "model": alias,
        "prompt": std::env::var("TTA_TRY_PROMPT").ok().filter(|text| !text.is_empty())
            .unwrap_or_else(|| "Return one JSON object only: {\"text\":\"OK\"}".into())});
    let submission = format!("project-build-check-{}", std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
    let out = match device.request("inference", Some(payload), Some(&submission)) {
        Ok(value) => format!("model {alias}: ANSWERED in {:.1}s\nprovider: {}\nmodel: {}\ncost_upper_usd: {}\nreply: {}\n",
            started.elapsed().as_secs_f32(), value["provider"], value["model"], value["cost_upper_usd"],
            value["content"].as_str().map(|t| t.chars().take(300).collect::<String>()).unwrap_or_else(|| "(none)".into())),
        Err(error) => format!("model {alias}: REFUSED in {:.1}s\nstatus: {:?}\nmessage: {}\n",
            started.elapsed().as_secs_f32(), error.status, error.message),
    };
    crate::diagnostics::log(&format!("try-model: {}", out.lines().next().unwrap_or_default()));
    if let Some(folder) = crate::diagnostics::folder() {
        let path = folder.join("try-model.txt");
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let _ = std::fs::write(path, old + &out + "\n");
    }
    0
}

/// One Chat request whose answer needs about 2,000 tokens, to show the gateway's
/// per-reply limit. Writes the result to diagnostics/reply-limit.txt.
pub(crate) fn check_reply_limit() -> i32 {
    let log = |text: &str| crate::diagnostics::log(&format!("reply-limit check: {text}"));
    let device = match crate::identity::restore() {
        Ok(Some(device)) => device,
        _ => { log("no remembered sign-in on this PC"); return 3; }
    };
    let project = match project_and_folder(&device) {
        Ok((project, _)) => project,
        Err(error) => { log(&error); return 3; }
    };
    let started = Instant::now();
    let mut answer = String::new();
    let result = crate::stock_codex::chat_turn(&device, &project, &[],
        "Write every whole number from 1 to 900 in order, separated by single spaces, on one line. Output nothing else.",
        device.role() == Role::Staff, false, "", |text| answer.push_str(text));
    let numbers: Vec<u32> = answer.split_whitespace().filter_map(|word| word.trim_matches(|c: char| !c.is_ascii_digit()).parse().ok()).collect();
    let highest = numbers.iter().copied().max().unwrap_or(0);
    let verdict = match (&result, highest) {
        (Ok(()), 900) => "RAISED: the full reply of about 2,000 tokens came through.".to_owned(),
        (_, n) if n >= 600 => format!("PARTLY RAISED: the reply reached {n} of 900 (more than the old ~1,000-token limit allows)."),
        (_, n) => format!("NOT RAISED: the reply stopped at {n} of 900, which matches the old ~1,000-token limit."),
    };
    let report = format!("{verdict}\nresult: {:?}\nnumbers received: {}\ntime: {:.1}s\n", result.err(), numbers.len(), started.elapsed().as_secs_f32());
    log(&report.replace('\n', " | "));
    if let Some(folder) = crate::diagnostics::folder() {
        let _ = std::fs::write(folder.join("reply-limit.txt"), &report);
    }
    if highest == 900 { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_clears_a_test_folder_it_made() {
        let root = std::env::temp_dir().join(format!("tta-selftest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(TEST_DIR)).unwrap();
        std::fs::write(root.join(TEST_DIR).join("mine.txt"), "keep").unwrap();
        assert!(prepare(&root).is_err());
        assert!(root.join(TEST_DIR).join("mine.txt").is_file());
        std::fs::remove_dir_all(root.join(TEST_DIR)).unwrap();
        let dir = prepare(&root).unwrap();
        std::fs::write(dir.join("old.html"), "old").unwrap();
        let dir = prepare(&root).unwrap();
        assert!(!dir.join("old.html").exists() && dir.join(MARKER).is_file());
        let _ = std::fs::remove_dir_all(&root);
    }
}
